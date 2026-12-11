//! 학습 탭 command (설계 11.3, 설계서 14·15쪽 IVS-TR-01)
//!
//! - 학습 데이터: 고른 개소의 배치 중 용도를 켠 배치. "저장됨" 이미지만 쓴다(설계서 14쪽).
//!   학습·검증 켜진 배치는 하나로 합쳐 학습 측(빌더)이 8:2로 나누고, 테스트 켜진 배치는 학습 뒤 평가에만 쓴다.
//! - job을 만들기 직전에 배치 라벨을 동기화한다(8.6).
//! - 결과는 최근 학습 1회만 둔다: 시작할 때 `runs\current`를 비운다. DB에는 기록을 남긴다.

use crate::db::{now_str, repo_batches, repo_images, repo_training};
use crate::dataset::sync::sync_batch;
use crate::error::{AppError, AppResult};
use crate::profile::{ModelDef, Profile};
use crate::state::AppState;
use crate::training::{SpawnSpec, TrainingState};
use repo_batches::BatchRow;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

pub const EV_TRAINING_STATE: &str = "training-state";

pub fn emit_state(app: &AppHandle, st: &TrainingState) {
    let _ = app.emit(EV_TRAINING_STATE, st);
}

/// 학습 화면 ③ 학습 데이터
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainingSummary {
    pub trainval_batches: usize,
    pub trainval_images: i64,
    pub test_batches: usize,
    pub test_images: i64,
}

/// 고른 개소의 배치 중 용도를 켠 배치 수와 "저장됨" 장수. 두 용도가 다 켜진 배치는 양쪽에 센다.
pub fn summarize(batches: &[BatchRow], sites: &[String]) -> TrainingSummary {
    let mut s = TrainingSummary { trainval_batches: 0, trainval_images: 0, test_batches: 0, test_images: 0 };
    for b in batches.iter().filter(|b| sites.contains(&b.site_name)) {
        if b.use_trainval {
            s.trainval_batches += 1;
            s.trainval_images += b.saved_count;
        }
        if b.use_test {
            s.test_batches += 1;
            s.test_images += b.saved_count;
        }
    }
    s
}

/// 프로파일의 학습할 수 있는 모델 (train 설정이 있는 것)
fn trainable<'a>(profile: &'a Profile, key: &str) -> AppResult<(&'a ModelDef, &'a Value)> {
    profile
        .models
        .iter()
        .find(|m| m.key == key)
        .and_then(|m| m.train.as_ref().map(|t| (m, t)))
        .ok_or_else(|| AppError::new("INVALID_MODEL", "학습할 수 없는 모델입니다."))
}

/// 전체 에포크 = 모델 epochs × sweep 조합 수 (worker가 같은 방식으로 보고한다)
pub fn total_epochs(train: &Value, training: Option<&Value>) -> u32 {
    let epochs = train["epochs"].as_u64().unwrap_or(0) as u32;
    let n = |k: &str| {
        training
            .and_then(|t| t["sweep"][k].as_array())
            .map_or(1, |a| a.len().max(1)) as u32
    };
    epochs * n("batch") * n("weight_decay")
}

#[tauri::command]
pub fn get_training_state(state: State<'_, AppState>) -> TrainingState {
    state.training.state()
}

#[tauri::command]
pub async fn get_training_summary(state: State<'_, AppState>, sites: Vec<String>) -> AppResult<TrainingSummary> {
    state
        .blocking(move |conn, _, _| Ok(summarize(&repo_batches::list(conn)?, &sites)))
        .await
}

#[tauri::command]
pub fn stop_training(state: State<'_, AppState>) -> AppResult<()> {
    state.training.stop()
}

/// job에 넣을 배치: 저장된(오류 없는) 이미지 목록과 크기
fn batch_json(conn: &rusqlite::Connection, dir: &Path, b: &BatchRow) -> AppResult<(Value, usize)> {
    let images: Vec<Value> = repo_images::list(conn, b.id)?
        .into_iter()
        .filter(|i| i.label_saved && i.label_error.is_none())
        .map(|i| json!({"file": i.file_name, "width": i.width, "height": i.height}))
        .collect();
    let n = images.len();
    Ok((
        json!({
            "name": b.name,
            "site": b.site_name,
            // 모델 정보 보기에 남긴다 (배치가 나중에 지워져도 어떤 데이터로 학습했는지 보이게)
            "source_folder": b.source_folder_name,
            "images_dir": dir.join("images"),
            "labels_dir": dir.join("labels"),
            "warp_mode": b.warp_mode,
            "images": images,
        }),
        n,
    ))
}

/// 빌더·베이스 가중치 폴더: 배포 worker 폴더 안 (개발 실행이면 레포 .tools)
fn tool_dirs(frozen_dir: Option<&Path>) -> (PathBuf, PathBuf) {
    match frozen_dir {
        Some(d) => (d.join("builder"), d.join("weights")),
        None => {
            let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
            (repo.join(".tools").join("ivs_dataset_builder"), repo.join(".tools").join("weights"))
        }
    }
}

#[tauri::command]
pub async fn start_training(app: AppHandle, model_key: String, sites: Vec<String>) -> AppResult<TrainingState> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if state.training.is_running() {
            return Err(AppError::new("BUSY", "이미 학습하고 있습니다."));
        }
        let profile = &state.profile;
        let (model, train) = trainable(profile, &model_key)?;
        if sites.is_empty() {
            return Err(AppError::new("INVALID_PARAMS", "학습에 쓸 개소를 고르세요."));
        }
        let launch = state.worker.training_launch()?;
        let out_dir = state.paths.runs().join("current");

        let (job_batches, run_id) = {
            let mut conn = state.conn()?;
            let n = profile.num_classes();
            let picked: Vec<BatchRow> = repo_batches::list(&conn)?
                .into_iter()
                .filter(|b| sites.contains(&b.site_name) && (b.use_trainval || b.use_test))
                .collect();
            let mut trainval = Vec::new();
            let mut test = Vec::new();
            let (mut n_tv, mut n_te) = (0usize, 0usize);
            for b in &picked {
                sync_batch(&mut conn, &state.paths, b.id, &b.name, n, None)?;
                let (j, cnt) = batch_json(&conn, &state.paths.batch_dir(&b.name), b)?;
                if b.use_trainval {
                    trainval.push(j.clone());
                    n_tv += cnt;
                }
                if b.use_test {
                    test.push(j);
                    n_te += cnt;
                }
            }
            if n_tv == 0 || n_te == 0 {
                return Err(AppError::new(
                    "NO_DATA",
                    "학습·검증과 테스트에 쓸 저장된 이미지가 있어야 학습할 수 있습니다.",
                ));
            }
            // 결과는 최근 1회만: 비우고 시작
            if out_dir.exists() {
                std::fs::remove_dir_all(&out_dir).map_err(|e| {
                    log::error!("이전 학습 결과를 지우지 못했습니다 {}: {e}", out_dir.display());
                    AppError::new("IO", "이전 학습 결과를 지우지 못했습니다. 결과 폴더를 연 프로그램을 닫고 다시 시작하세요.")
                })?;
            }
            std::fs::create_dir_all(&out_dir)?;
            let names = |v: &[Value]| v.iter().filter_map(|b| b["name"].as_str().map(str::to_string)).collect::<Vec<_>>();
            let run_id = repo_training::insert(
                &conn,
                &model_key,
                &sites,
                &names(&trainval),
                &names(&test),
                &out_dir.to_string_lossy(),
            )?;
            ((trainval, test), run_id)
        };

        let (builder_dir, weights_dir) = tool_dirs(launch.is_frozen().then_some(launch.cwd.as_path()));
        let job = json!({
            "run_id": run_id,
            "tool": profile.tool,
            "model_key": model.key,
            "model_label": model.label,
            "model_site": model.site,
            "sites": sites,
            "classes": profile.class_keys(),
            "trainval_batches": job_batches.0,
            "test_batches": job_batches.1,
            "only_saved_images": true,
            "frame_rules": profile.frame_rules,
            "train": train,
            "training": profile.training,
            "output_dir": out_dir,
            "builder_dir": builder_dir,
            "weights_dir": weights_dir,
            "models_dir": state.paths.internal_models(),
        });
        if let Err(e) = std::fs::write(out_dir.join("job.json"), serde_json::to_vec_pretty(&job).unwrap_or_default()) {
            log::warn!("job.json을 남기지 못했습니다: {e}");
        }
        let initial = TrainingState {
            status: "running".into(),
            run_id: Some(run_id),
            model_key: Some(model.key.clone()),
            model_label: Some(model.label.clone()),
            started_at: Some(now_str()),
            batch_count: job["trainval_batches"].as_array().map_or(0, Vec::len),
            stage: Some("prepare".into()),
            epoch: 0,
            epochs: total_epochs(train, profile.training.as_ref()),
            ..TrainingState::default()
        };
        let mut args = launch.args.clone();
        args.push("--train".into());
        let spec = SpawnSpec { program: launch.program.clone(), args, cwd: launch.cwd.clone(), job, out_dir };
        if let Err(e) = state.training.start(spec, initial, state.db.clone()) {
            if let Ok(conn) = state.conn() {
                let _ = repo_training::finish(&conn, run_id, "failed");
            }
            return Err(e);
        }
        Ok(state.training.state())
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "작업이 중단되었습니다."))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(site: &str, tv: bool, te: bool, saved: i64) -> BatchRow {
        BatchRow {
            id: 1,
            name: "b".into(),
            source_folder_name: "f".into(),
            site_name: site.into(),
            memo: String::new(),
            image_count: saved + 3,
            saved_count: saved,
            use_trainval: tv,
            use_test: te,
            warp_mode: "none".into(),
            created_at: String::new(),
        }
    }

    #[test]
    fn summary_counts_picked_sites_and_usage() {
        let b = vec![
            batch("Bottom", true, false, 100),
            batch("Bottom", false, true, 30),
            batch("Bottom", true, true, 10),
            batch("Bottom", false, false, 50),
            batch("DSF", true, true, 999),
        ];
        let s = summarize(&b, &["Bottom".into()]);
        assert_eq!(s, TrainingSummary { trainval_batches: 2, trainval_images: 110, test_batches: 2, test_images: 40 });
        assert_eq!(summarize(&b, &[]).trainval_batches, 0);
    }

    #[test]
    fn epochs_times_sweep() {
        let t = json!({"epochs": 30});
        assert_eq!(total_epochs(&t, None), 30);
        assert_eq!(total_epochs(&t, Some(&json!({"sweep": {"batch": [8, 16], "weight_decay": [0.0005]}}))), 60);
    }

    #[test]
    fn cell_profile_models_are_trainable() {
        let p: Profile = serde_json::from_str(include_str!("../../../../../profiles/cell.json")).unwrap();
        for m in &p.models {
            let (_, t) = trainable(&p, &m.key).unwrap();
            assert!(t["epochs"].as_u64().unwrap() > 0);
        }
        assert!(trainable(&p, "nope").is_err());
    }
}
