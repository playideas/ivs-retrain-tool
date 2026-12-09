//! 배치 생성 실행 (설계 7.2 생성 실행)
//! - 배치마다 batches\.tmp_<name>\에 먼저 쓰고, 끝나면 폴더 이름을 바꾼 뒤 DB에 커밋한다.
//! - 실패·취소 시 임시 폴더를 지우고 DB에는 아무것도 남기지 않는다. 원자성 단위는 배치다.
//! - 4점 보정(applied)은 worker로 보정해서 쓰고, 원본은 .internal\originals\.tmp_<name>\에
//!   바이트 그대로 복사했다가 배치 폴더와 함께 이름을 바꾼다(9.1).

use super::naming::{self, BatchName};
use super::scan::{scan_folder, FolderScan};
use super::warp::{Computed, WarpSpec, Warper};
use super::{mtime_ms, mtime_str, stem_of};
use crate::db::repo_batches::{self, NewBatch};
use crate::db::repo_images::{self, LabelState, NewImage};
use crate::db::{now_str, repo_sites};
use crate::error::{AppError, AppResult};
use crate::paths::DataPaths;
use crate::paths::TMP_PREFIX;
use crate::profile::{Profile, WarpConfig};
use crate::text::{normalize_memo, normalize_name};
use crate::yolo;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use serde_json::Value;

pub const WARP_PARAMS_FILE: &str = "warp_params.json";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRow {
    pub path: String,
    pub site_name: String,
    #[serde(default)]
    pub memo: String,
    /// none | as_is | applied (4점 보정, M3)
    #[serde(default = "default_warp_mode")]
    pub warp_mode: String,
    /// warp_mode = applied일 때 DS-03에서 찍은 값
    #[serde(default)]
    pub warp: Option<WarpSpec>,
}

fn default_warp_mode() -> String {
    "none".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRequest {
    pub pressed_ts: String,
    pub rows: Vec<CreateRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProgress {
    pub done: usize,
    pub total: usize,
    pub batch_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedBatch {
    pub name: String,
    pub folder_name: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOutcome {
    pub created: Vec<String>,
    pub failed: Vec<FailedBatch>,
    pub cancelled: bool,
}

enum BatchErr {
    Cancelled,
    Failed(String),
}

impl From<std::io::Error> for BatchErr {
    fn from(e: std::io::Error) -> Self {
        BatchErr::Failed(format!("파일 쓰기 실패 ({e})"))
    }
}

/// 이름 후보가 DB나 디스크에 이미 있는지
pub fn name_taken(conn: &Connection, paths: &DataPaths, name: &str) -> bool {
    repo_batches::name_exists(conn, name).unwrap_or(true)
        || paths.batch_dir(name).exists()
        || paths.batch_tmp_dir(name).exists()
}

pub fn propose_names(
    conn: &Connection,
    paths: &DataPaths,
    pressed_ts: &str,
    count: usize,
) -> AppResult<Vec<BatchName>> {
    naming::propose(pressed_ts, count, |n| name_taken(conn, paths, n))
}

struct Prepared {
    row: CreateRow,
    site: String,
    memo: String,
    scan: FolderScan,
}

fn validate(req: &CreateRequest, profile: &Profile) -> AppResult<Vec<(CreateRow, String, String)>> {
    if req.rows.is_empty() {
        return Err(AppError::new("INVALID_PARAMS", "선택된 폴더가 없습니다."));
    }
    let mut out = vec![];
    for r in &req.rows {
        let site = if profile.features.site_column {
            normalize_name(&r.site_name)
        } else {
            profile.sites.first().cloned().unwrap_or_default()
        };
        if site.is_empty() {
            return Err(AppError::new(
                "SITE_REQUIRED",
                "모든 폴더에 개소를 지정하세요.",
            ));
        }
        let memo = normalize_memo(&r.memo)?;
        let ok = if profile.features.warp4pt {
            matches!(r.warp_mode.as_str(), "as_is" | "applied")
        } else {
            r.warp_mode == "none"
        };
        if !ok {
            return Err(AppError::new(
                "WARP_REQUIRED",
                "모든 폴더의 4점 지정을 완료하세요.",
            ));
        }
        if r.warp_mode == "applied" && (r.warp.is_none() || profile.warp.is_none()) {
            return Err(AppError::new(
                "WARP_REQUIRED",
                "모든 폴더의 4점 지정을 완료하세요.",
            ));
        }
        out.push((r.clone(), site, memo));
    }
    Ok(out)
}

pub fn create_batches(
    req: &CreateRequest,
    profile: &Profile,
    paths: &DataPaths,
    db: &Mutex<Connection>,
    warper: &dyn Warper,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&CreateProgress),
) -> AppResult<CreateOutcome> {
    let rows = validate(req, profile)?;
    let names = {
        let conn = db
            .lock()
            .map_err(|_| AppError::new("INTERNAL", "DB 잠금 실패"))?;
        propose_names(&conn, paths, &req.pressed_ts, rows.len())?
    };

    // 생성 시점에 폴더를 다시 검사한다(선택 후 내용이 바뀌었을 수 있다).
    let prepared: Vec<Prepared> = rows
        .into_iter()
        .map(|(row, site, memo)| {
            let scan = scan_folder(Path::new(&row.path), profile);
            Prepared {
                row,
                site,
                memo,
                scan,
            }
        })
        .collect();
    let total: usize = prepared
        .iter()
        .filter(|p| p.scan.excluded.is_none())
        .map(|p| p.scan.image_count)
        .sum();

    let mut outcome = CreateOutcome::default();
    let mut done = 0usize;
    for (p, name) in prepared.iter().zip(names.iter()) {
        if cancel.load(Ordering::SeqCst) {
            outcome.cancelled = true;
            break;
        }
        if let Some(ex) = &p.scan.excluded {
            outcome.failed.push(FailedBatch {
                name: name.name.clone(),
                folder_name: p.scan.folder_name.clone(),
                message: ex.message.clone(),
            });
            continue;
        }
        match create_one(
            p,
            name,
            profile,
            paths,
            db,
            warper,
            cancel,
            &mut done,
            total,
            &mut on_progress,
        ) {
            Ok(()) => {
                log::info!(
                    "배치 생성: {} ← {} ({}장)",
                    name.name,
                    p.scan.path,
                    p.scan.image_count
                );
                outcome.created.push(name.name.clone());
            }
            Err(BatchErr::Cancelled) => {
                log::info!("배치 생성 취소: {}", name.name);
                outcome.cancelled = true;
                break;
            }
            Err(BatchErr::Failed(msg)) => {
                log::error!("배치 생성 실패 {}: {msg}", name.name);
                outcome.failed.push(FailedBatch {
                    name: name.name.clone(),
                    folder_name: p.scan.folder_name.clone(),
                    message: msg,
                });
            }
        }
    }
    Ok(outcome)
}

/// 보정 배치를 만들 때 함께 쓰는 값
struct WarpOut {
    computed: Computed,
    params_json: String,
    originals_kept: bool,
}

#[allow(clippy::too_many_arguments)]
fn create_one(
    p: &Prepared,
    name: &BatchName,
    profile: &Profile,
    paths: &DataPaths,
    db: &Mutex<Connection>,
    warper: &dyn Warper,
    cancel: &AtomicBool,
    done: &mut usize,
    total: usize,
    on_progress: &mut impl FnMut(&CreateProgress),
) -> Result<(), BatchErr> {
    let tmp = paths.batch_tmp_dir(&name.name);
    let fin = paths.batch_dir(&name.name);
    let orig_tmp = paths.originals().join(format!("{TMP_PREFIX}{}", name.name));
    let orig_fin = paths.originals().join(&name.name);
    if fin.exists() || orig_fin.exists() {
        return Err(BatchErr::Failed(
            "같은 이름의 배치 폴더가 이미 있습니다.".into(),
        ));
    }
    for d in [&tmp, &orig_tmp] {
        if d.exists() {
            std::fs::remove_dir_all(d)?;
        }
    }
    let cleanup = || {
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(&orig_tmp);
    };

    let written = if p.row.warp_mode == "applied" {
        write_warped(p, name, profile, &tmp, &orig_tmp, warper, cancel, done, total, on_progress)
            .map(|(imgs, w)| (imgs, Some(w)))
    } else {
        write_files(p, name, profile, &tmp, cancel, done, total, on_progress).map(|imgs| (imgs, None))
    };
    let (images, warp) = match written {
        Ok(v) => v,
        Err(e) => {
            cleanup();
            return Err(e);
        }
    };
    if cancel.load(Ordering::SeqCst) {
        cleanup();
        return Err(BatchErr::Cancelled);
    }

    if let Err(e) = std::fs::rename(&tmp, &fin) {
        cleanup();
        return Err(BatchErr::Failed(format!("배치 폴더 이름 변경 실패 ({e})")));
    }
    let originals_kept = warp.as_ref().is_some_and(|w| w.originals_kept);
    if originals_kept {
        if let Err(e) = std::fs::rename(&orig_tmp, &orig_fin) {
            let _ = std::fs::remove_dir_all(&fin);
            cleanup();
            return Err(BatchErr::Failed(format!("원본 보관 폴더 이름 변경 실패 ({e})")));
        }
    }
    let remove_final = || {
        let _ = std::fs::remove_dir_all(&fin);
        if originals_kept {
            let _ = std::fs::remove_dir_all(&orig_fin);
        }
    };

    let originals_dir = originals_kept.then(|| format!("{}\\originals\\{}", crate::paths::INTERNAL_DIR, name.name));
    let src_points = p
        .row
        .warp
        .as_ref()
        .filter(|_| warp.is_some())
        .map(|w| serde_json::to_string(&w.points).unwrap_or_default());
    let commit = (|| -> rusqlite::Result<()> {
        let mut conn = db.lock().expect("DB 잠금 실패");
        let tx = conn.transaction()?;
        let site_id = repo_sites::get_or_create(&tx, &p.site)?;
        let created_at = now_str();
        let batch_id = repo_batches::insert(
            &tx,
            &NewBatch {
                name: &name.name,
                name_ts: &name.ts,
                name_seq: name.seq,
                source_folder_name: &p.scan.folder_name,
                source_folder_path: &p.scan.path,
                site_id,
                memo: &p.memo,
                warp_mode: &p.row.warp_mode,
                image_count: images.len() as i64,
                created_at: &created_at,
                warp_src_points: src_points.as_deref(),
                warp_matrix: warp.as_ref().map(|w| w.computed.matrix.to_string()).as_deref(),
                warp_output_w: warp.as_ref().map(|w| w.computed.output_w),
                warp_output_h: warp.as_ref().map(|w| w.computed.output_h),
                warp_params: warp.as_ref().map(|w| w.params_json.as_str()),
                originals_dir: originals_dir.as_deref(),
            },
        )?;
        for img in &images {
            repo_images::insert(&tx, batch_id, img)?;
        }
        tx.commit()
    })();
    if let Err(e) = commit {
        log::error!("배치 DB 저장 실패 {}: {e:?}", name.name);
        remove_final();
        return Err(BatchErr::Failed("데이터베이스 저장에 실패했습니다.".into()));
    }
    Ok(())
}

fn worker_err(e: AppError) -> BatchErr {
    if e.code == "CANCELLED" {
        BatchErr::Cancelled
    } else {
        BatchErr::Failed(e.message_ko)
    }
}

/// warp_params.json: warp_by_polygon.py와 같은 키 순서, 들여쓰기 2칸
pub fn warp_params_json(params: &Value) -> String {
    const ORDER: [&str; 8] = [
        "reference",
        "reference_size",
        "order",
        "src_normalized",
        "dst_normalized",
        "fit_margin",
        "fit_scale",
        "expand",
    ];
    let Some(obj) = params.as_object() else {
        return params.to_string();
    };
    let mut keys: Vec<&str> = ORDER.iter().copied().filter(|k| obj.contains_key(*k)).collect();
    keys.extend(obj.keys().map(String::as_str).filter(|k| !ORDER.contains(k)));
    let body: Vec<String> = keys
        .iter()
        .map(|k| {
            let v = serde_json::to_string_pretty(&obj[*k]).unwrap_or_default();
            format!("  {}: {}", Value::from(*k), v.replace('\n', "\n  "))
        })
        .collect();
    format!("{{\n{}\n}}", body.join(",\n"))
}

#[allow(clippy::too_many_arguments)]
fn write_warped<'a>(
    p: &'a Prepared,
    name: &BatchName,
    profile: &Profile,
    tmp: &Path,
    orig_tmp: &Path,
    warper: &dyn Warper,
    cancel: &AtomicBool,
    done: &mut usize,
    total: usize,
    on_progress: &mut impl FnMut(&CreateProgress),
) -> Result<(Vec<NewImage<'a>>, WarpOut), BatchErr> {
    let cfg: &WarpConfig = profile
        .warp
        .as_ref()
        .ok_or_else(|| BatchErr::Failed("프로파일에 4점 보정 설정이 없습니다.".into()))?;
    let spec = p
        .row
        .warp
        .as_ref()
        .ok_or_else(|| BatchErr::Failed("4점이 지정되지 않았습니다.".into()))?;
    if p.scan.label_files + p.scan.label_invalid + p.scan.label_skipped > 0 {
        return Err(BatchErr::Failed(
            "라벨 파일이 있는 폴더는 4점 보정을 적용할 수 없습니다. [그대로 사용]을 고르세요.".into(),
        ));
    }
    if !p.scan.images.iter().any(|f| f == &spec.reference) {
        return Err(BatchErr::Failed(format!(
            "대표 이미지를 찾을 수 없습니다: {}",
            spec.reference
        )));
    }
    let img_dir = tmp.join("images");
    let lbl_dir = tmp.join("labels");
    std::fs::create_dir_all(&img_dir)?;
    std::fs::create_dir_all(&lbl_dir)?;
    let src_dir = Path::new(&p.scan.path);

    // 1) 대표 이미지로 보정 값 계산
    let computed = warper
        .compute(&src_dir.join(&spec.reference), &spec.points, cfg)
        .map_err(worker_err)?;

    // 2) 보정 전 원본 보관 (바이트 그대로)
    let keep = cfg.keep_originals;
    if keep {
        std::fs::create_dir_all(orig_tmp)?;
        for file in &p.scan.images {
            if cancel.load(Ordering::SeqCst) {
                return Err(BatchErr::Cancelled);
            }
            std::fs::copy(src_dir.join(file), orig_tmp.join(file))
                .map_err(|e| BatchErr::Failed(format!("원본 보관 실패: {file} ({e})")))?;
        }
    }

    // 3) 보정 (worker)
    let items: Vec<(PathBuf, PathBuf)> = p
        .scan
        .images
        .iter()
        .map(|f| (src_dir.join(f), img_dir.join(f)))
        .collect();
    let base = *done;
    warper
        .apply(&items, &computed.params, cfg, cancel, &mut |k| {
            *done = base + k;
            on_progress(&CreateProgress {
                done: *done,
                total,
                batch_name: name.name.clone(),
            });
        })
        .map_err(worker_err)?;
    *done = base + items.len();

    // 4) 크기 기록 (출력 기준)
    let mut out = Vec::with_capacity(items.len());
    for (idx, file) in p.scan.images.iter().enumerate() {
        let size = imagesize::size(img_dir.join(file))
            .map_err(|_| BatchErr::Failed(format!("보정 이미지를 읽을 수 없습니다: {file}")))?;
        out.push(NewImage {
            file_name: file,
            source_file_name: file,
            sort_index: idx as i64,
            width: size.width as i64,
            height: size.height as i64,
            label: None,
        });
    }
    std::fs::write(
        lbl_dir.join(yolo::CLASSES_FILE),
        yolo::classes_txt(&profile.class_keys()),
    )?;
    let params_json = warp_params_json(&computed.params);
    std::fs::write(tmp.join(WARP_PARAMS_FILE), &params_json)?;
    Ok((
        out,
        WarpOut {
            computed,
            params_json,
            originals_kept: keep,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
fn write_files<'a>(
    p: &'a Prepared,
    name: &BatchName,
    profile: &Profile,
    tmp: &Path,
    cancel: &AtomicBool,
    done: &mut usize,
    total: usize,
    on_progress: &mut impl FnMut(&CreateProgress),
) -> Result<Vec<NewImage<'a>>, BatchErr> {
    let img_dir = tmp.join("images");
    let lbl_dir = tmp.join("labels");
    std::fs::create_dir_all(&img_dir)?;
    std::fs::create_dir_all(&lbl_dir)?;
    let src_dir = Path::new(&p.scan.path);

    let mut out = Vec::with_capacity(p.scan.images.len());
    for (idx, file) in p.scan.images.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return Err(BatchErr::Cancelled);
        }
        let dst = img_dir.join(file);
        std::fs::copy(src_dir.join(file), &dst)
            .map_err(|e| BatchErr::Failed(format!("이미지 복사 실패: {file} ({e})")))?;
        let size = imagesize::size(&dst)
            .map_err(|_| BatchErr::Failed(format!("이미지 크기를 읽을 수 없습니다: {file}")))?;

        let mut label = None;
        if let Some(txt) = p.scan.labels.get(file) {
            match std::fs::read_to_string(src_dir.join(txt))
                .map_err(|e| e.to_string())
                .and_then(|t| yolo::parse(&t, profile.num_classes()))
            {
                Ok(boxes) => {
                    let lp = lbl_dir.join(format!("{}.txt", stem_of(file)));
                    std::fs::write(&lp, yolo::format(&boxes))?;
                    let meta = std::fs::metadata(&lp)?;
                    label = Some(LabelState {
                        box_count: boxes.len() as i64,
                        mtime_ms: mtime_ms(&meta),
                        size: meta.len() as i64,
                        updated_at: mtime_str(&meta),
                    });
                }
                Err(e) => log::warn!("라벨을 가져오지 못함 {txt}: {e}"),
            }
        }

        out.push(NewImage {
            file_name: file,
            source_file_name: file,
            sort_index: idx as i64,
            width: size.width as i64,
            height: size.height as i64,
            label,
        });
        *done += 1;
        on_progress(&CreateProgress {
            done: *done,
            total,
            batch_name: name.name.clone(),
        });
    }
    std::fs::write(
        lbl_dir.join(yolo::CLASSES_FILE),
        yolo::classes_txt(&profile.class_keys()),
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::warp::NoWarper;
    use crate::db::{open_memory, repo_images};
    use crate::profile::test_profile;
    use std::fs;

    /// 1x1 PNG
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x08, 0x06, 0x00, 0x00, 0x00, 0x9D,
        0x74, 0x66, 0x1A, 0x00, 0x00, 0x00, 0x0B, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x60,
        0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0xE9, 0xFA, 0xDC, 0xD8, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn folder(root: &Path, name: &str, n: usize, with_label: bool) -> String {
        let d = root.join(name);
        fs::create_dir_all(&d).unwrap();
        for i in 0..n {
            fs::write(d.join(format!("img{i}.png")), PNG).unwrap();
        }
        if with_label {
            fs::write(d.join("img0.txt"), "1 0.5 0.5 0.2 0.2\n").unwrap();
        }
        d.to_string_lossy().to_string()
    }

    fn req(rows: Vec<String>) -> CreateRequest {
        CreateRequest {
            pressed_ts: "2026-11-26_181500".into(),
            rows: rows
                .into_iter()
                .map(|p| CreateRow {
                    path: p,
                    site_name: "Bottom".into(),
                    memo: "메모".into(),
                    warp_mode: "none".into(),
                    warp: None,
                })
                .collect(),
        }
    }

    #[test]
    fn creates_three_batches_with_labels() {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        paths.ensure().unwrap();
        let db = Mutex::new(open_memory());
        let rows = vec![
            folder(src.path(), "폴더 A", 3, true),
            folder(src.path(), "B", 2, false),
            folder(src.path(), "C", 1, false),
        ];
        let mut last = None;
        let out = create_batches(
            &req(rows),
            &test_profile(),
            &paths,
            &db,
            &NoWarper,
            &AtomicBool::new(false),
            |p| last = Some(p.clone()),
        )
        .unwrap();
        assert_eq!(
            out.created,
            vec![
                "2026-11-26_181500_1",
                "2026-11-26_181500_2",
                "2026-11-26_181500_3"
            ]
        );
        assert!(!out.cancelled);
        assert_eq!(last.unwrap().done, 6);

        let b1 = paths.batch_dir("2026-11-26_181500_1");
        assert!(b1.join("images").join("img0.png").exists());
        assert_eq!(
            fs::read_to_string(b1.join("labels").join("img0.txt")).unwrap(),
            "1 0.500000 0.500000 0.200000 0.200000\n"
        );
        assert_eq!(
            fs::read_to_string(b1.join("labels").join("classes.txt")).unwrap(),
            "cell\ndent\n"
        );

        let conn = db.lock().unwrap();
        let batches = repo_batches::list(&conn).unwrap();
        assert_eq!(batches[0].name, "2026-11-26_181500_3"); // 번호 큰 배치가 위
        let b = batches.iter().find(|b| b.name.ends_with("_1")).unwrap();
        assert_eq!(b.source_folder_name, "폴더 A");
        assert_eq!(b.saved_count, 1);
        let imgs = repo_images::list(&conn, b.id).unwrap();
        assert_eq!(imgs.len(), 3);
        assert_eq!((imgs[0].width, imgs[0].height), (2, 3));
        assert!(imgs[0].label_saved);
        assert_eq!(imgs[0].box_count, 1);
    }

    #[test]
    fn cancel_leaves_no_trace() {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        paths.ensure().unwrap();
        let db = Mutex::new(open_memory());
        let cancel = AtomicBool::new(false);
        let rows = vec![folder(src.path(), "A", 5, false)];
        let out = create_batches(&req(rows), &test_profile(), &paths, &db, &NoWarper, &cancel, |p| {
            if p.done == 2 {
                cancel.store(true, Ordering::SeqCst);
            }
        })
        .unwrap();
        assert!(out.cancelled);
        assert!(out.created.is_empty());
        assert_eq!(fs::read_dir(paths.batches()).unwrap().count(), 0);
        assert!(repo_batches::list(&db.lock().unwrap()).unwrap().is_empty());
    }

    #[test]
    fn site_required() {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        let db = Mutex::new(open_memory());
        let mut r = req(vec![folder(src.path(), "A", 1, false)]);
        r.rows[0].site_name = "  ".into();
        let e = create_batches(
            &r,
            &test_profile(),
            &paths,
            &db,
            &NoWarper,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(e.code, "SITE_REQUIRED");
    }

    // ------------------------------------------------------------ 4점 보정 (applied)

    use crate::dataset::warp::{Computed, WarpSpec, Warper};
    use crate::profile::WarpConfig;
    use serde_json::json;
    use std::sync::atomic::AtomicUsize;

    const WARPED_MARK: &[u8] = b"warped";

    /// worker 대신: PNG 뒤에 표시를 붙여 쓴다. 1장마다 취소 확인.
    struct FakeWarper {
        applied: AtomicUsize,
    }

    impl Warper for FakeWarper {
        fn compute(&self, image: &Path, points: &[[f64; 2]; 4], cfg: &WarpConfig) -> AppResult<Computed> {
            assert!(image.is_file());
            Ok(Computed {
                params: json!({
                    "expand": cfg.expand, "fit_scale": 1.0, "fit_margin": cfg.fit_margin,
                    "dst_normalized": [[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]],
                    "src_normalized": points, "order": "TL, TR, BR, BL",
                    "reference_size": [2, 3], "reference": image.file_name().unwrap().to_string_lossy(),
                }),
                matrix: json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
                output_w: 2,
                output_h: 3,
            })
        }
        fn apply(
            &self,
            items: &[(PathBuf, PathBuf)],
            _: &Value,
            _: &WarpConfig,
            cancel: &AtomicBool,
            on_done: &mut dyn FnMut(usize),
        ) -> AppResult<()> {
            for (i, (src, dst)) in items.iter().enumerate() {
                if cancel.load(Ordering::SeqCst) {
                    return Err(AppError::new("CANCELLED", "취소되었습니다."));
                }
                assert!(!dst.exists());
                let mut b = fs::read(src).unwrap();
                b.extend_from_slice(WARPED_MARK);
                fs::write(dst, b).unwrap();
                self.applied.fetch_add(1, Ordering::SeqCst);
                on_done(i + 1);
            }
            Ok(())
        }
    }

    fn fake() -> FakeWarper {
        FakeWarper {
            applied: AtomicUsize::new(0),
        }
    }

    fn sorting_profile(keep: bool) -> Profile {
        let mut p = test_profile();
        p.features.warp4pt = true;
        p.warp = Some(WarpConfig {
            fit_margin: 0.02,
            expand: false,
            keep_originals: keep,
            jpeg_quality: 95,
        });
        p
    }

    fn applied_req(path: String) -> CreateRequest {
        let mut r = req(vec![path]);
        r.rows[0].warp_mode = "applied".into();
        r.rows[0].warp = Some(WarpSpec {
            reference: "img0.png".into(),
            points: [[0.0, 0.0], [2.0, 0.0], [2.0, 3.0], [0.0, 3.0]],
        });
        r
    }

    fn env() -> (tempfile::TempDir, tempfile::TempDir, DataPaths, Mutex<Connection>) {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        paths.ensure().unwrap();
        (src, data, paths, Mutex::new(open_memory()))
    }

    #[test]
    fn applied_batch_writes_warped_images_originals_and_params() {
        let (src, _data, paths, db) = env();
        let dir = folder(src.path(), "camA", 3, false);
        let w = fake();
        let out = create_batches(&applied_req(dir.clone()), &sorting_profile(true), &paths, &db, &w, &AtomicBool::new(false), |_| {})
            .unwrap();
        assert_eq!(out.created, vec!["2026-11-26_181500"]);
        assert_eq!(w.applied.load(Ordering::SeqCst), 3);

        let b = paths.batch_dir("2026-11-26_181500");
        let orig = paths.originals().join("2026-11-26_181500");
        for i in 0..3 {
            let f = format!("img{i}.png");
            let source = fs::read(Path::new(&dir).join(&f)).unwrap();
            let warped = fs::read(b.join("images").join(&f)).unwrap();
            assert!(warped.ends_with(WARPED_MARK));
            assert_eq!(fs::read(orig.join(&f)).unwrap(), source, "원본 보관은 바이트 그대로");
        }
        let params = fs::read_to_string(b.join(WARP_PARAMS_FILE)).unwrap();
        let keys: Vec<usize> = ["reference", "reference_size", "order", "src_normalized", "dst_normalized", "fit_margin", "fit_scale", "expand"]
            .iter()
            .map(|k| params.find(&format!("\"{k}\"")).unwrap())
            .collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]), "키 순서가 warp_by_polygon.py와 같아야 함: {params}");
        assert_eq!(fs::read_to_string(b.join("labels").join("classes.txt")).unwrap(), "cell\ndent\n");

        let conn = db.lock().unwrap();
        let (mode, pts, mat, ow, oh, wp, od): (String, String, String, i64, i64, String, String) = conn
            .query_row(
                "SELECT warp_mode, warp_src_points, warp_matrix, warp_output_w, warp_output_h, warp_params, originals_dir FROM batches",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .unwrap();
        assert_eq!(mode, "applied");
        assert_eq!(pts, "[[0.0,0.0],[2.0,0.0],[2.0,3.0],[0.0,3.0]]");
        assert!(mat.starts_with("[[1.0"));
        assert_eq!((ow, oh), (2, 3));
        assert_eq!(wp, params);
        assert_eq!(od, ".internal\\originals\\2026-11-26_181500");
        let bid: i64 = conn.query_row("SELECT id FROM batches", [], |r| r.get(0)).unwrap();
        let imgs = repo_images::list(&conn, bid).unwrap();
        assert_eq!(imgs.len(), 3);
        assert_eq!((imgs[0].width, imgs[0].height), (2, 3));
    }

    #[test]
    fn applied_without_keep_originals() {
        let (src, _data, paths, db) = env();
        let dir = folder(src.path(), "camA", 2, false);
        let out = create_batches(&applied_req(dir), &sorting_profile(false), &paths, &db, &fake(), &AtomicBool::new(false), |_| {})
            .unwrap();
        assert_eq!(out.created.len(), 1);
        assert_eq!(fs::read_dir(paths.originals()).unwrap().count(), 0);
        let od: Option<String> = db.lock().unwrap().query_row("SELECT originals_dir FROM batches", [], |r| r.get(0)).unwrap();
        assert!(od.is_none());
    }

    #[test]
    fn applied_cancel_leaves_no_trace_including_originals() {
        let (src, _data, paths, db) = env();
        let dir = folder(src.path(), "camA", 5, false);
        let cancel = AtomicBool::new(false);
        let out = create_batches(&applied_req(dir), &sorting_profile(true), &paths, &db, &fake(), &cancel, |p| {
            if p.done == 2 {
                cancel.store(true, Ordering::SeqCst);
            }
        })
        .unwrap();
        assert!(out.cancelled);
        assert!(out.created.is_empty());
        assert_eq!(fs::read_dir(paths.batches()).unwrap().count(), 0);
        assert_eq!(fs::read_dir(paths.originals()).unwrap().count(), 0);
        assert!(repo_batches::list(&db.lock().unwrap()).unwrap().is_empty());
    }

    #[test]
    fn applied_refuses_folder_with_labels_and_missing_reference() {
        let (src, _data, paths, db) = env();
        let labeled = folder(src.path(), "labeled", 2, true);
        let out = create_batches(&applied_req(labeled), &sorting_profile(true), &paths, &db, &fake(), &AtomicBool::new(false), |_| {})
            .unwrap();
        assert_eq!(out.failed.len(), 1);
        assert!(out.failed[0].message.contains("라벨 파일이 있는 폴더"));

        let plain = folder(src.path(), "plain", 2, false);
        let mut r = applied_req(plain);
        r.rows[0].warp.as_mut().unwrap().reference = "없음.png".into();
        let out = create_batches(&r, &sorting_profile(true), &paths, &db, &fake(), &AtomicBool::new(false), |_| {}).unwrap();
        assert!(out.failed[0].message.contains("대표 이미지"));
        assert_eq!(fs::read_dir(paths.batches()).unwrap().count(), 0);
        assert_eq!(fs::read_dir(paths.originals()).unwrap().count(), 0);
    }

    #[test]
    fn applied_requires_points() {
        let (src, _data, paths, db) = env();
        let mut r = applied_req(folder(src.path(), "A", 1, false));
        r.rows[0].warp = None;
        let e = create_batches(&r, &sorting_profile(true), &paths, &db, &fake(), &AtomicBool::new(false), |_| {}).unwrap_err();
        assert_eq!(e.code, "WARP_REQUIRED");
    }

    #[test]
    fn worker_failure_fails_only_that_batch() {
        let (src, _data, paths, db) = env();
        let out = create_batches(
            &applied_req(folder(src.path(), "A", 1, false)),
            &sorting_profile(true),
            &paths,
            &db,
            &NoWarper,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(out.failed.len(), 1);
        assert_eq!(fs::read_dir(paths.batches()).unwrap().count(), 0);
        assert_eq!(fs::read_dir(paths.originals()).unwrap().count(), 0);
    }

    #[test]
    fn no_site_column_uses_first_site() {
        let (src, _data, paths, db) = env();
        let mut prof = test_profile();
        prof.features.site_column = false;
        let mut r = req(vec![folder(src.path(), "A", 1, false)]);
        r.rows[0].site_name = "".into();
        let out = create_batches(&r, &prof, &paths, &db, &NoWarper, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(out.created.len(), 1);
        let b = repo_batches::list(&db.lock().unwrap()).unwrap().remove(0);
        assert_eq!(b.site_name, "Bottom");
    }
}
