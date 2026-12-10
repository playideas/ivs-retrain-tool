//! 데이터셋 탭 command (DS-01 ~ DS-04)

use crate::dataset::create::{self, CreateOutcome, CreateRequest};
use crate::dataset::label_import::LabelFormat;
use crate::dataset::scan::{scan_folder, scan_folder_as, FolderScan};
use crate::dataset::sync::sync_batch;
use crate::dataset::warp::{self, WorkerWarper};
use crate::db::repo_batches::{self, BatchRow};
use crate::db::repo_images::{self, ImageRow};
use crate::db::repo_sites::{self, Site};
use crate::error::{AppError, AppResult};
use crate::profile::Profile;
use crate::state::AppState;
use crate::text::normalize_memo;
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub profile: Profile,
    pub data_root: String,
    pub version: String,
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        profile: state.profile.clone(),
        data_root: state.paths.root.to_string_lossy().to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[tauri::command]
pub fn list_sites(state: State<'_, AppState>) -> AppResult<Vec<Site>> {
    Ok(repo_sites::list(&*state.conn()?, &state.profile.sites)?)
}

#[tauri::command]
pub fn list_batches(state: State<'_, AppState>) -> AppResult<Vec<BatchRow>> {
    Ok(repo_batches::list(&*state.conn()?)?)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDetail {
    #[serde(flatten)]
    pub row: BatchRow,
    pub images_dir: String,
}

impl BatchDetail {
    pub fn new(paths: &crate::paths::DataPaths, row: BatchRow) -> Self {
        let images_dir = paths
            .batch_dir(&row.name)
            .join("images")
            .to_string_lossy()
            .to_string();
        BatchDetail { row, images_dir }
    }
}

#[tauri::command]
pub fn get_batch(state: State<'_, AppState>, batch_id: i64) -> AppResult<BatchDetail> {
    let row = repo_batches::get(&*state.conn()?, batch_id)?;
    Ok(BatchDetail::new(&state.paths, row))
}

#[tauri::command]
pub fn set_batch_usage(
    state: State<'_, AppState>,
    batch_id: i64,
    field: String,
    value: bool,
) -> AppResult<()> {
    repo_batches::set_usage(&*state.conn()?, batch_id, &field, value)
}

#[tauri::command]
pub fn update_batch_memo(
    state: State<'_, AppState>,
    batch_id: i64,
    memo: String,
) -> AppResult<String> {
    let memo = normalize_memo(&memo)?;
    repo_batches::set_memo(&*state.conn()?, batch_id, &memo)?;
    Ok(memo)
}

/// 배치 라벨 동기화 (8.6). image_id가 있으면 그 이미지 1개만.
#[tauri::command]
pub async fn sync_batch_labels(
    state: State<'_, AppState>,
    batch_id: i64,
    image_id: Option<i64>,
) -> AppResult<usize> {
    let db = state.db.clone();
    let paths = state.paths.clone();
    let n = state.profile.num_classes();
    tauri::async_runtime::spawn_blocking(move || {
        let mut conn = db
            .lock()
            .map_err(|_| AppError::new("INTERNAL", "DB 잠금에 실패했습니다."))?;
        let b = repo_batches::get(&conn, batch_id)?;
        sync_batch(&mut conn, &paths, batch_id, &b.name, n, image_id)
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "동기화 작업이 중단되었습니다."))?
}

#[tauri::command]
pub fn list_batch_images(state: State<'_, AppState>, batch_id: i64) -> AppResult<Vec<ImageRow>> {
    Ok(repo_images::list(&*state.conn()?, batch_id)?)
}

/// DS-02 폴더 검사. 쓸 수 있는 원본 폴더는 앱 종료까지 asset scope에 추가한다(8.1).
#[tauri::command]
pub async fn scan_folders(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
    label_format: Option<LabelFormat>,
) -> AppResult<Vec<FolderScan>> {
    let profile = state.profile.clone();
    let format = label_format.unwrap_or_default();
    let scans = tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .map(|p| scan_folder_as(Path::new(p), &profile, format))
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "폴더 검사가 중단되었습니다."))?;
    let scope = app.asset_protocol_scope();
    for s in scans.iter().filter(|s| s.excluded.is_none()) {
        let p = Path::new(&s.path);
        if !state.paths.contains(p) {
            if let Err(e) = scope.allow_directory(p, false) {
                log::warn!("asset scope 추가 실패 {}: {e}", p.display());
            }
        }
    }
    Ok(scans)
}

#[tauri::command]
pub fn propose_batch_names(
    state: State<'_, AppState>,
    pressed_ts: String,
    count: usize,
) -> AppResult<Vec<String>> {
    let conn = state.conn()?;
    Ok(
        create::propose_names(&conn, &state.paths, &pressed_ts, count.max(1))?
            .into_iter()
            .map(|n| n.name)
            .collect(),
    )
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    job_id: u64,
    done: usize,
    total: usize,
    batch_name: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FinishedEvent {
    job_id: u64,
    outcome: Option<CreateOutcome>,
    error: Option<AppError>,
}

pub const EV_CREATE_PROGRESS: &str = "batch-create-progress";
pub const EV_CREATE_FINISHED: &str = "batch-create-finished";

/// 배치 생성을 백그라운드로 시작하고 job id를 돌려준다.
/// 진행: batch-create-progress, 끝: batch-create-finished
#[tauri::command]
pub fn start_create_batches(
    app: AppHandle,
    state: State<'_, AppState>,
    req: CreateRequest,
) -> AppResult<u64> {
    if state.creating.swap(true, Ordering::SeqCst) {
        return Err(AppError::new("BUSY", "이미 배치를 생성하고 있습니다."));
    }
    let job_id = state.next_job_id.fetch_add(1, Ordering::SeqCst) + 1;
    let cancel = Arc::new(AtomicBool::new(false));
    state.jobs.lock().unwrap().insert(job_id, cancel.clone());

    let profile = state.profile.clone();
    let paths = state.paths.clone();
    let db = state.db.clone();
    let jobs = state.jobs.clone();
    let creating = state.creating.clone();
    let warper = WorkerWarper(state.worker.clone());
    std::thread::spawn(move || {
        let mut last = Instant::now() - Duration::from_secs(1);
        let result = create::create_batches(&req, &profile, &paths, &db, &warper, &cancel, |p| {
            // 진행 이벤트는 50ms에 한 번, 마지막은 항상 보낸다
            if last.elapsed() >= Duration::from_millis(50) || p.done == p.total {
                last = Instant::now();
                let _ = app.emit(
                    EV_CREATE_PROGRESS,
                    ProgressEvent {
                        job_id,
                        done: p.done,
                        total: p.total,
                        batch_name: p.batch_name.clone(),
                    },
                );
            }
        });
        let ev = match result {
            Ok(o) => FinishedEvent {
                job_id,
                outcome: Some(o),
                error: None,
            },
            Err(e) => FinishedEvent {
                job_id,
                outcome: None,
                error: Some(e),
            },
        };
        jobs.lock().unwrap().remove(&job_id);
        creating.store(false, Ordering::SeqCst);
        let _ = app.emit(EV_CREATE_FINISHED, ev);
    });
    Ok(job_id)
}

#[tauri::command]
pub fn cancel_create_batches(state: State<'_, AppState>, job_id: u64) -> bool {
    match state.jobs.lock().unwrap().get(&job_id) {
        Some(c) => {
            c.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpPreview {
    /// 보정 결과(dst 사각형 표시) JPEG base64. 긴 변 1280px 이하
    pub jpeg_base64: Option<String>,
    pub output_w: i64,
    pub output_h: i64,
}

/// DS-03 미리보기 (worker `warp.preview`). 볼록 사각형이 아니면 INVALID_PARAMS.
#[tauri::command]
pub async fn preview_warp(
    state: State<'_, AppState>,
    image_path: String,
    points: [[f64; 2]; 4],
) -> AppResult<WarpPreview> {
    let cfg = state
        .profile
        .warp
        .clone()
        .ok_or_else(|| AppError::new("INVALID_PARAMS", "이 도구는 4점 보정을 쓰지 않습니다."))?;
    let path = Path::new(&image_path);
    if state.paths.contains(path) || !path.is_file() {
        return Err(AppError::new("FILE_NOT_FOUND", "이미지 파일이 없습니다."));
    }
    let worker = state.worker.clone();
    let params = warp::preview_params(path, &points, &cfg, true);
    let v = tauri::async_runtime::spawn_blocking(move || {
        worker.request("warp.preview", params, crate::worker::TIMEOUT_PREVIEW)
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "미리보기 작업이 중단되었습니다."))??;
    let c = warp::parse_computed(&v)?;
    Ok(WarpPreview {
        jpeg_base64: v.get("jpeg_base64").and_then(|x| x.as_str()).map(String::from),
        output_w: c.output_w,
        output_h: c.output_h,
    })
}

/// DS-03 대표 이미지 고르기용: 폴더의 이미지 전체 경로 (탐색기 이름순)
#[tauri::command]
pub async fn list_folder_images(state: State<'_, AppState>, path: String) -> AppResult<Vec<String>> {
    let profile = state.profile.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let scan = scan_folder(Path::new(&path), &profile);
        scan.images
            .iter()
            .map(|f| Path::new(&scan.path).join(f).to_string_lossy().to_string())
            .collect()
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "폴더 검사가 중단되었습니다."))
}
