//! 모델 선택·초도 라벨링 추론 (설계 7.5 ⑤, 11.2)
//!
//! - 목록은 Rust가 만들고 UI는 모델 id만 받는다. worker가 없어도 목록은 보인다.
//! - 고르면 Rust가 경로를 찾아 worker `model.load`로 넘긴다. 마지막으로 고른 모델은 `app_meta.last_model_id`.
//! - 추론을 못 하는 경우(worker 미기동, 로드 오류, can_infer=false)에는 추론만 막고 사유를 알려준다.

use crate::db::{repo_batches, repo_images, repo_meta};
use crate::error::{AppError, AppResult};
use crate::labels::PixelBox;
use crate::models::{ModelEntry, ModelStore};
use crate::profile::Profile;
use crate::state::AppState;
use crate::worker::{WorkerManager, WorkerStatus, TIMEOUT_INFER, TIMEOUT_LOAD};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

pub const META_LAST_MODEL: &str = "last_model_id";
pub const EV_MODEL_STATE: &str = "model-state";
/// 추론 결과에서 이보다 작은 박스는 버린다 (편집기의 최소 크기와 같음, 7.5 ②)
const MIN_BOX_PX: f64 = 2.0;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLoad {
    pub selected: Option<ModelEntry>,
    /// none | loading | ready | error
    pub load: &'static str,
    pub can_infer: bool,
    pub reason: Option<String>,
    pub device: Option<String>,
}

impl Default for ModelLoad {
    fn default() -> Self {
        ModelLoad {
            selected: None,
            load: "none",
            can_infer: false,
            reason: None,
            device: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStateDto {
    #[serde(flatten)]
    pub model: ModelLoad,
    pub worker: WorkerStatus,
}

pub struct ModelService {
    pub store: ModelStore,
    state: Mutex<ModelLoad>,
    seq: AtomicU64,
}

impl ModelService {
    pub fn new(store: ModelStore) -> Self {
        ModelService {
            store,
            state: Mutex::new(ModelLoad::default()),
            seq: AtomicU64::new(0),
        }
    }

    pub fn snapshot(&self, worker: &WorkerManager) -> ModelStateDto {
        let mut model = self.state.lock().unwrap().clone();
        // worker를 쓸 수 없으면 추론만 막는다
        let w = worker.status();
        if model.load == "ready" && w.state == "failed" {
            model.can_infer = false;
            model.reason = w
                .reason
                .clone()
                .or(Some("worker를 사용할 수 없습니다.".into()));
        }
        ModelStateDto { model, worker: w }
    }

    /// 모델을 고르고 worker에 로드한다(블로킹). id가 None이면 선택 해제.
    pub fn select(
        &self,
        app: &AppHandle,
        worker: &WorkerManager,
        profile: &Profile,
        db: &Mutex<Connection>,
        id: Option<String>,
    ) -> AppResult<()> {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(conn) = db.lock() {
            repo_meta::set(&conn, META_LAST_MODEL, id.as_deref().unwrap_or(""))?;
        }
        let Some(id) = id else {
            *self.state.lock().unwrap() = ModelLoad::default();
            emit_state(app);
            if worker.status().state == "ready" {
                let _ = worker.request("model.unload", json!({}), TIMEOUT_INFER);
            }
            return Ok(());
        };
        let Some(loc) = self.store.find(&id) else {
            *self.state.lock().unwrap() = ModelLoad {
                reason: Some("모델을 찾을 수 없습니다.".into()),
                load: "error",
                ..Default::default()
            };
            emit_state(app);
            return Err(AppError::new("MODEL_NOT_FOUND", "모델을 찾을 수 없습니다."));
        };
        *self.state.lock().unwrap() = ModelLoad {
            selected: Some(loc.entry.clone()),
            load: "loading",
            reason: Some("모델을 불러오는 중입니다.".into()),
            ..Default::default()
        };
        emit_state(app);

        let res = worker.request(
            "model.load",
            json!({ "model_dir": loc.dir.to_string_lossy() }),
            TIMEOUT_LOAD,
        );
        if self.seq.load(Ordering::SeqCst) != seq {
            return Ok(()); // 그 사이 다른 모델을 골랐다
        }
        let next = match res {
            Ok(v) => judge_load(&v, profile, loc.entry.clone()),
            Err(e) => ModelLoad {
                selected: Some(loc.entry.clone()),
                load: "error",
                can_infer: false,
                reason: Some(e.message_ko.clone()),
                device: None,
            },
        };
        log::info!("모델 선택 {} → {} {:?}", id, next.load, next.reason);
        *self.state.lock().unwrap() = next;
        emit_state(app);
        Ok(())
    }

    pub fn selected_id(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .selected
            .as_ref()
            .map(|s| s.id.clone())
    }

    /// 고른 모델이 이 개소의 배치에 맞는지 (개소 전용 모델만 검사)
    pub fn check_site(&self, site: &str) -> Result<(), String> {
        let s = self.state.lock().unwrap();
        match &s.selected {
            Some(e) if !e.fits_site(site) => Err(format!(
                "이 배치의 개소({site})용 모델이 아닙니다. 모델을 다시 고르세요."
            )),
            _ => Ok(()),
        }
    }

    pub fn can_infer(&self) -> Result<(), String> {
        let s = self.state.lock().unwrap();
        match (s.selected.is_some(), s.load, s.can_infer) {
            (false, _, _) => Err("모델을 선택하세요.".into()),
            (_, "ready", true) => Ok(()),
            _ => Err(s
                .reason
                .clone()
                .unwrap_or_else(|| "모델 추론을 쓸 수 없습니다.".into())),
        }
    }
}

/// `model.load` 응답 판정 (11.2 로드 시 판정)
fn judge_load(v: &Value, profile: &Profile, entry: ModelEntry) -> ModelLoad {
    let keys = profile.class_keys();
    let outputs: Vec<String> = v
        .get("output_classes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let device = v.get("device").and_then(Value::as_str).map(String::from);
    let worker_ok = v.get("can_infer").and_then(Value::as_bool).unwrap_or(false);
    let worker_reason = v.get("reason").and_then(Value::as_str).map(String::from);
    let (can, reason) = if !worker_ok {
        (
            false,
            worker_reason.or(Some("이 모델은 초도 라벨링에 쓸 수 없습니다.".into())),
        )
    } else if !outputs.iter().any(|o| keys.contains(o)) {
        (
            false,
            Some("이 도구의 클래스와 맞지 않는 모델입니다.".into()),
        )
    } else {
        (true, None)
    };
    ModelLoad {
        selected: Some(entry),
        load: "ready",
        can_infer: can,
        reason,
        device,
    }
}

pub fn emit_state(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _ = app.emit(EV_MODEL_STATE, state.models.snapshot(&state.worker));
}

/// 앱 시작: worker를 띄우고, 마지막으로 고른 모델을 다시 로드한다.
pub fn start_background(app: AppHandle) {
    std::thread::Builder::new()
        .name("worker-start".into())
        .spawn(move || {
            let state = app.state::<AppState>();
            state.worker.start();
            let last = state
                .conn()
                .ok()
                .and_then(|c| repo_meta::get(&c, META_LAST_MODEL).ok().flatten())
                .filter(|s| !s.is_empty());
            if let Some(id) = last {
                if state.models.selected_id().is_none() {
                    let _ = state.models.select(
                        &app,
                        &state.worker,
                        &state.profile,
                        &state.db,
                        Some(id),
                    );
                }
            }
            emit_state(&app);
        })
        .ok();
}

// ---------------------------------------------------------------- commands

#[tauri::command]
pub async fn list_models(
    state: State<'_, AppState>,
    site: Option<String>,
) -> AppResult<Vec<ModelEntry>> {
    let models = state.models.clone();
    tauri::async_runtime::spawn_blocking(move || models.store.list(site.as_deref()))
        .await
        .map_err(|_| AppError::new("INTERNAL", "작업이 중단되었습니다."))
}

#[tauri::command]
pub fn get_model_state(state: State<'_, AppState>) -> ModelStateDto {
    state.models.snapshot(&state.worker)
}

#[tauri::command]
pub async fn select_model(app: AppHandle, id: Option<String>) -> AppResult<ModelStateDto> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state
            .models
            .select(&app, &state.worker, &state.profile, &state.db, id)?;
        Ok(state.models.snapshot(&state.worker))
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "작업이 중단되었습니다."))?
}

#[derive(Debug, Deserialize)]
pub(crate) struct WorkerBox {
    class_key: String,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    #[serde(default)]
    score: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InferBox {
    pub class_id: usize,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub score: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InferResult {
    pub boxes: Vec<InferBox>,
    pub elapsed_ms: u64,
}

/// 현재 이미지 추론 → 추가할 박스 (좌표는 배치 이미지 픽셀)
#[tauri::command]
pub async fn infer_image(
    app: AppHandle,
    batch_id: i64,
    image_id: i64,
    boxes: Vec<PixelBox>,
) -> AppResult<InferResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        // DB는 잠깐만 잡는다(추론 중에는 놓는다)
        let (path, w, h, site) = {
            let conn = state.conn()?;
            let batch = repo_batches::get(&conn, batch_id)?;
            let img = repo_images::get(&conn, batch_id, image_id)?;
            (
                state
                    .paths
                    .batch_dir(&batch.name)
                    .join("images")
                    .join(&img.file_name),
                img.width as f64,
                img.height as f64,
                batch.site_name,
            )
        };
        ready_for(&state, &site)?;
        let keys = state.profile.class_keys();
        let v = infer_raw(&app, &path, context_json(&boxes, &keys))?;
        Ok(InferResult {
            boxes: to_boxes(parse_worker_boxes(&v)?, &keys, w, h),
            elapsed_ms: v.get("elapsed_ms").and_then(Value::as_u64).unwrap_or(0),
        })
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "작업이 중단되었습니다."))?
}

/// 추론할 수 있는 상태인가: 모델 로드 완료 + 이 배치 개소에 맞는 모델
pub(crate) fn ready_for(state: &AppState, site: &str) -> AppResult<()> {
    state
        .models
        .can_infer()
        .and_then(|_| state.models.check_site(site))
        .map_err(|r| AppError::new("MODEL_NOT_READY", r))
}

/// 편집 중인 박스 → worker context (설계 11.2: 크롭·블러 기준 박스)
pub(crate) fn context_json(boxes: &[PixelBox], keys: &[String]) -> Vec<Value> {
    boxes
        .iter()
        .filter_map(|b| {
            keys.get(b.class_id).map(
                |k| json!({ "class_key": k, "x1": b.x1, "y1": b.y1, "x2": b.x2, "y2": b.y2 }),
            )
        })
        .collect()
}

/// worker `model.infer` 1회. worker가 재시작돼 모델이 내려갔으면 다시 로드하고 1회 재시도한다.
pub(crate) fn infer_raw(
    app: &AppHandle,
    image: &std::path::Path,
    context: Vec<Value>,
) -> AppResult<Value> {
    let state = app.state::<AppState>();
    let params = json!({ "image_path": image.to_string_lossy(), "context": { "boxes": context } });
    let res = state
        .worker
        .request("model.infer", params.clone(), TIMEOUT_INFER);
    if !matches!(&res, Err(e) if e.code == "MODEL_NOT_LOADED") {
        return res;
    }
    let id = state.models.selected_id();
    state
        .models
        .select(app, &state.worker, &state.profile, &state.db, id)?;
    state
        .models
        .can_infer()
        .map_err(|r| AppError::new("MODEL_NOT_READY", r))?;
    state.worker.request("model.infer", params, TIMEOUT_INFER)
}

pub(crate) fn parse_worker_boxes(v: &Value) -> AppResult<Vec<WorkerBox>> {
    serde_json::from_value(v.get("boxes").cloned().unwrap_or(Value::Array(vec![]))).map_err(|e| {
        log::error!("추론 결과 해석 실패: {e}");
        AppError::new("INFER_FAILED", "추론 결과를 해석할 수 없습니다.")
    })
}

/// 프로파일에 없는 class_key는 버리고(로그), 이미지 경계로 자르고, 너무 작은 박스는 버린다.
pub(crate) fn to_boxes(raw: Vec<WorkerBox>, keys: &[String], w: f64, h: f64) -> Vec<InferBox> {
    raw.into_iter()
        .filter_map(|b| {
            let Some(class_id) = keys.iter().position(|k| *k == b.class_key) else {
                log::warn!("프로파일에 없는 클래스 '{}' 추론 박스는 버림", b.class_key);
                return None;
            };
            let (x1, x2) = (b.x1.min(b.x2).clamp(0.0, w), b.x1.max(b.x2).clamp(0.0, w));
            let (y1, y2) = (b.y1.min(b.y2).clamp(0.0, h), b.y1.max(b.y2).clamp(0.0, h));
            (x2 - x1 >= MIN_BOX_PX && y2 - y1 >= MIN_BOX_PX).then_some(InferBox {
                class_id,
                x1,
                y1,
                x2,
                y2,
                score: b.score,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::test_profile;

    fn entry() -> ModelEntry {
        ModelEntry {
            id: "m".into(),
            label: "m".into(),
            trained_at: "".into(),
            source: "bundled",
            description: None,
            site: None,
        }
    }

    #[test]
    fn judge_checks_profile_classes() {
        let p = test_profile();
        let keys = p.class_keys();
        let ok = judge_load(
            &json!({"output_classes": [keys[0]], "can_infer": true, "device": "cuda"}),
            &p,
            entry(),
        );
        assert!(ok.can_infer && ok.reason.is_none());
        assert_eq!(ok.device.as_deref(), Some("cuda"));
        let bad = judge_load(
            &json!({"output_classes": ["zzz"], "can_infer": true}),
            &p,
            entry(),
        );
        assert!(!bad.can_infer);
        assert_eq!(
            bad.reason.as_deref(),
            Some("이 도구의 클래스와 맞지 않는 모델입니다.")
        );
        let ad = judge_load(
            &json!({"output_classes": [keys[0]], "can_infer": false, "reason": "판정 전용"}),
            &p,
            entry(),
        );
        assert!(!ad.can_infer);
        assert_eq!(ad.reason.as_deref(), Some("판정 전용"));
    }

    #[test]
    fn to_boxes_maps_clips_and_drops() {
        let keys = vec!["cell".to_string(), "dent".to_string()];
        let raw = vec![
            WorkerBox {
                class_key: "cell".into(),
                x1: -5.0,
                y1: 10.0,
                x2: 50.0,
                y2: 120.0,
                score: 0.9,
            },
            WorkerBox {
                class_key: "zzz".into(),
                x1: 0.0,
                y1: 0.0,
                x2: 10.0,
                y2: 10.0,
                score: 0.9,
            },
            WorkerBox {
                class_key: "dent".into(),
                x1: 10.0,
                y1: 10.0,
                x2: 11.0,
                y2: 20.0,
                score: 0.9,
            },
        ];
        let b = to_boxes(raw, &keys, 100.0, 100.0);
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].class_id, b[0].x1, b[0].y2), (0, 0.0, 100.0));
    }
}
