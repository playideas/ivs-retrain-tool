//! 전체 추론 (설계 7.5 ⑤, 2026-12-09 사용자 결정)
//!
//! - 고른 모델 하나로 배치의 **미저장 이미지**(라벨 파일 오류 제외)를 차례로 추론한다.
//! - 결과는 바로 저장하지 않고 **검토 대기**("추론됨")로 DB `images.proposal`에 둔다.
//!   작업자가 이미지를 열면 점선 박스로 보이고, 보고 넘기면(자동 저장) 그때 "저장됨"이 된다.
//! - 기준 박스가 필요한 모델(셀찍힘 Fault = 셀 박스, 소팅 셀 OD = 팔레트 박스)은 그 이미지의
//!   기존 박스(검토 대기 박스)를 기준으로 쓴다. 기준 박스가 없거나 여러 개면 그 이미지는 건너뛴다.
//! - 지금 연 이미지는 화면의 박스를 기준으로 추론하고, 결과는 저장하지 않고 화면에 점선으로 더한다.
//! - 여러 번 실행하면 박스가 계속 더해진다(한 장 추론과 같음, 중복 제거 없음).

use crate::commands::models::{context_json, infer_raw, parse_worker_boxes, ready_for, to_boxes, InferBox};
use crate::commands::labeling::parse_proposal;
use crate::db::{repo_batches, repo_images};
use crate::error::{AppError, AppResult};
use crate::labels::PixelBox;
use crate::paths::DataPaths;
use crate::profile::Profile;
use crate::state::AppState;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

pub const EV_INFER_PROGRESS: &str = "infer-batch-progress";
pub const EV_INFER_FINISHED: &str = "infer-batch-finished";

/// 이 오류는 그 이미지만 건너뛴다(기준 박스 없음, 파일 없음·깨짐 등). 나머지는 전체를 멈춘다.
const SKIP_CODES: &[&str] = &["INVALID_PARAMS", "FILE_NOT_FOUND", "DECODE_FAILED", "INFER_FAILED"];

/// 이미지 1장 추론 (테스트에서는 가짜로 바꾼다). 반환은 worker `model.infer` 응답 그대로.
pub trait Inferer: Sync {
    fn infer(&self, image: &Path, context: Vec<Value>) -> AppResult<Value>;
}

struct WorkerInferer(AppHandle);

impl Inferer for WorkerInferer {
    fn infer(&self, image: &Path, context: Vec<Value>) -> AppResult<Value> {
        infer_raw(&self.0, image, context)
    }
}

/// 지금 연 이미지와 화면의 박스
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentImage {
    pub image_id: i64,
    pub boxes: Vec<PixelBox>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub file_name: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentResult {
    pub image_id: i64,
    pub boxes: Vec<InferBox>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchInferOutcome {
    /// 대상(미저장) 이미지 수
    pub total: usize,
    /// 추론을 마친 이미지 수 (건너뜀 포함)
    pub done: usize,
    /// 박스가 1개 이상 나온 이미지 수 / 더한 박스 수
    pub with_boxes: usize,
    pub box_count: usize,
    /// 검출이 없던 이미지 수 (그래도 "추론됨"으로 남아 검토 대상이 된다)
    pub empty: usize,
    pub skipped: Vec<Skipped>,
    pub cancelled: bool,
    /// 지금 연 이미지의 결과 (화면에 점선으로 더한다)
    pub current: Option<CurrentResult>,
}

pub fn infer_batch(
    db: &Mutex<Connection>,
    paths: &DataPaths,
    profile: &Profile,
    batch_id: i64,
    current: Option<CurrentImage>,
    inferer: &dyn Inferer,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> AppResult<BatchInferOutcome> {
    let lock = || db.lock().map_err(|_| AppError::new("INTERNAL", "DB 잠금에 실패했습니다."));
    let (batch, targets) = {
        let conn = lock()?;
        let batch = repo_batches::get(&conn, batch_id)?;
        let targets = repo_images::list_infer_targets(&conn, batch_id)?;
        (batch, targets)
    };
    let images_dir = paths.batch_dir(&batch.name).join("images");
    let keys = profile.class_keys();
    let mut out = BatchInferOutcome {
        total: targets.len(),
        ..Default::default()
    };
    on_progress(0, out.total);
    for t in &targets {
        if cancel.load(Ordering::SeqCst) {
            out.cancelled = true;
            break;
        }
        let is_current = current.as_ref().is_some_and(|c| c.image_id == t.id);
        let existing: Vec<PixelBox> = match (&current, is_current) {
            (Some(c), true) => c.boxes.clone(),
            _ => t.proposal.as_deref().map(parse_proposal).unwrap_or_default(),
        };
        let res = inferer
            .infer(&images_dir.join(&t.file_name), context_json(&existing, &keys))
            .and_then(|v| parse_worker_boxes(&v));
        match res {
            Ok(raw) => {
                let found = to_boxes(raw, &keys, t.width as f64, t.height as f64);
                if found.is_empty() {
                    out.empty += 1;
                } else {
                    out.with_boxes += 1;
                    out.box_count += found.len();
                }
                if is_current {
                    out.current = Some(CurrentResult {
                        image_id: t.id,
                        boxes: found,
                    });
                } else {
                    let mut all = existing;
                    all.extend(found.iter().map(|b| PixelBox {
                        class_id: b.class_id,
                        x1: b.x1,
                        y1: b.y1,
                        x2: b.x2,
                        y2: b.y2,
                    }));
                    let json = serde_json::to_string(&all)
                        .map_err(|_| AppError::new("INTERNAL", "추론 결과를 기록하지 못했습니다."))?;
                    repo_images::set_proposal(&*lock()?, t.id, &json)?;
                }
            }
            Err(e) if SKIP_CODES.contains(&e.code.as_str()) => out.skipped.push(Skipped {
                file_name: t.file_name.clone(),
                message: e.message_ko,
            }),
            Err(e) => return Err(e),
        }
        out.done += 1;
        on_progress(out.done, out.total);
    }
    log::info!(
        "전체 추론 {}: {}/{} 장, 박스 {} (검출 없음 {}, 건너뜀 {}, 중지 {})",
        batch.name,
        out.done,
        out.total,
        out.box_count,
        out.empty,
        out.skipped.len(),
        out.cancelled
    );
    Ok(out)
}

// ---------------------------------------------------------------- commands

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    job_id: u64,
    done: usize,
    total: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FinishedEvent {
    job_id: u64,
    outcome: Option<BatchInferOutcome>,
    error: Option<AppError>,
}

#[tauri::command]
pub fn start_infer_batch(
    app: AppHandle,
    state: State<'_, AppState>,
    batch_id: i64,
    current: Option<CurrentImage>,
) -> AppResult<u64> {
    let site = repo_batches::get(&*state.conn()?, batch_id)?.site_name;
    ready_for(&state, &site)?;
    if state.inferring.swap(true, Ordering::SeqCst) {
        return Err(AppError::new("BUSY", "이미 전체 추론을 하고 있습니다."));
    }
    let job_id = state.next_job_id.fetch_add(1, Ordering::SeqCst) + 1;
    let cancel = Arc::new(AtomicBool::new(false));
    state.jobs.lock().unwrap().insert(job_id, cancel.clone());
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let inferer = WorkerInferer(app.clone());
        let mut last = Instant::now() - Duration::from_secs(1);
        let result = infer_batch(
            &state.db,
            &state.paths,
            &state.profile,
            batch_id,
            current,
            &inferer,
            &cancel,
            |done, total| {
                // 진행 이벤트는 50ms에 한 번, 처음·마지막은 항상
                if done == 0 || done == total || last.elapsed() >= Duration::from_millis(50) {
                    last = Instant::now();
                    let _ = app.emit(EV_INFER_PROGRESS, ProgressEvent { job_id, done, total });
                }
            },
        );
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
        state.jobs.lock().unwrap().remove(&job_id);
        state.inferring.store(false, Ordering::SeqCst);
        let _ = app.emit(EV_INFER_FINISHED, ev);
    });
    Ok(job_id)
}

#[tauri::command]
pub fn cancel_infer_batch(state: State<'_, AppState>, job_id: u64) -> bool {
    match state.jobs.lock().unwrap().get(&job_id) {
        Some(c) => {
            c.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::labeling::tests_support::{bmp_batch, load_for_test, save_for_test};
    use crate::profile::test_profile;
    use serde_json::json;
    use std::sync::atomic::AtomicUsize;

    /// 이미지 이름별로 정해진 응답을 주는 가짜. context 박스 수를 기록한다.
    struct Fake {
        calls: AtomicUsize,
        contexts: Mutex<Vec<(String, usize)>>,
        cancel_after: Option<(usize, Arc<AtomicBool>)>,
    }

    impl Fake {
        fn new() -> Self {
            Fake {
                calls: AtomicUsize::new(0),
                contexts: Mutex::new(vec![]),
                cancel_after: None,
            }
        }
    }

    impl Inferer for Fake {
        fn infer(&self, image: &Path, context: Vec<Value>) -> AppResult<Value> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some((k, c)) = &self.cancel_after {
                if n >= *k {
                    c.store(true, Ordering::SeqCst);
                }
            }
            let name = image.file_name().unwrap().to_string_lossy().to_string();
            self.contexts.lock().unwrap().push((name.clone(), context.len()));
            match name.as_str() {
                "skip.bmp" => Err(AppError::new("INVALID_PARAMS", "셀 박스가 없습니다.")),
                "dead.bmp" => Err(AppError::new("WORKER_DIED", "worker가 종료되었습니다.")),
                "none.bmp" => Ok(json!({ "boxes": [] })),
                _ => Ok(json!({ "boxes": [
                    { "class_key": "cell", "x1": 10.0, "y1": 5.0, "x2": 60.0, "y2": 30.0, "score": 0.9 },
                    { "class_key": "zzz", "x1": 0.0, "y1": 0.0, "x2": 9.0, "y2": 9.0, "score": 0.9 }
                ] })),
            }
        }
    }

    fn run(
        env: &crate::commands::labeling::tests_support::Env,
        current: Option<CurrentImage>,
        fake: &Fake,
        cancel: &AtomicBool,
    ) -> AppResult<BatchInferOutcome> {
        infer_batch(&env.db, &env.paths, &test_profile(), env.bid, current, fake, cancel, |_, _| {})
    }

    #[test]
    fn proposals_for_unsaved_only_and_reviewed_on_save() {
        // a: 미저장, b: 저장됨, none: 미저장(검출 없음), skip: 기준 박스 없음, broken: 라벨 오류
        let env = bmp_batch(&["a", "b", "none", "skip", "broken"]);
        let p = test_profile();
        save_for_test(&env, "b", &[]);
        env.break_label("broken");
        let fake = Fake::new();
        let o = run(&env, None, &fake, &AtomicBool::new(false)).unwrap();
        assert_eq!((o.total, o.done, o.with_boxes, o.box_count, o.empty), (3, 3, 1, 1, 1));
        assert_eq!(o.skipped.len(), 1);
        assert_eq!(o.skipped[0].file_name, "skip.bmp");
        assert!(!o.cancelled && o.current.is_none());
        // 저장된 b, 오류 broken은 건드리지 않았다
        let called: Vec<String> = fake.contexts.lock().unwrap().iter().map(|c| c.0.clone()).collect();
        assert_eq!(called, vec!["a.bmp", "none.bmp", "skip.bmp"]);

        // a는 추론됨: 열면 점선(미저장) 박스, 목록에도 표시
        let la = load_for_test(&env, "a");
        assert!(la.proposed && !la.saved && la.boxes.len() == 1);
        assert_eq!(la.boxes[0].class_id, 0);
        let rows = env.images();
        let flag = |n: &str| rows.iter().find(|r| r.file_name == format!("{n}.bmp")).unwrap().proposed;
        assert!(flag("a") && flag("none") && !flag("skip") && !flag("b"));
        // 검출 없음도 추론됨(빈 박스)으로 남는다
        let ln = load_for_test(&env, "none");
        assert!(ln.proposed && ln.boxes.is_empty());

        // 두 번째 실행: 기존 검토 대기 박스를 기준으로 쓰고, 결과를 더한다
        let fake2 = Fake::new();
        run(&env, None, &fake2, &AtomicBool::new(false)).unwrap();
        assert!(fake2.contexts.lock().unwrap().contains(&("a.bmp".into(), 1)));
        assert_eq!(load_for_test(&env, "a").boxes.len(), 2);

        // 작업자가 열어 보고 저장하면 저장됨, 검토 대기는 사라진다
        save_for_test(&env, "a", &la.boxes);
        let la2 = load_for_test(&env, "a");
        assert!(la2.saved && !la2.proposed && la2.boxes.len() == 1);
        assert!(!env.images().iter().find(|r| r.file_name == "a.bmp").unwrap().proposed);
        let _ = p;
    }

    #[test]
    fn current_image_uses_screen_boxes_and_is_not_stored() {
        let env = bmp_batch(&["a", "c"]);
        let cid = env.image_id("c");
        let screen = vec![PixelBox { class_id: 0, x1: 1.0, y1: 1.0, x2: 20.0, y2: 20.0 }];
        let fake = Fake::new();
        let o = run(
            &env,
            Some(CurrentImage { image_id: cid, boxes: screen.clone() }),
            &fake,
            &AtomicBool::new(false),
        )
        .unwrap();
        let cur = o.current.unwrap();
        assert_eq!((cur.image_id, cur.boxes.len()), (cid, 1));
        assert!(fake.contexts.lock().unwrap().contains(&("c.bmp".into(), 1)));
        // 화면 이미지는 DB에 쓰지 않는다
        let lc = load_for_test(&env, "c");
        assert!(!lc.proposed && lc.boxes.is_empty());
        assert!(load_for_test(&env, "a").proposed);
    }

    #[test]
    fn fatal_error_stops_and_cancel_keeps_done_work() {
        let env = bmp_batch(&["a", "dead", "z"]);
        let e = run(&env, None, &Fake::new(), &AtomicBool::new(false)).unwrap_err();
        assert_eq!(e.code, "WORKER_DIED");
        assert!(load_for_test(&env, "a").proposed, "멈추기 전 결과는 남는다");
        assert!(!load_for_test(&env, "z").proposed);

        let env = bmp_batch(&["a", "b", "c"]);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut fake = Fake::new();
        fake.cancel_after = Some((1, cancel.clone()));
        let o = run(&env, None, &fake, &cancel).unwrap();
        assert!(o.cancelled);
        assert_eq!((o.total, o.done), (3, 1));
        assert!(load_for_test(&env, "a").proposed && !load_for_test(&env, "b").proposed);
    }
}
