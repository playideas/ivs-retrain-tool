//! 학습 실행 관리 (설계 11.3, 설계서 15쪽 IVS-TR-01)
//!
//! - worker 실행 파일을 학습 모드(`--train`)로 **별도 프로세스**로 띄운다. job JSON은 stdin 첫 줄로 넘긴다.
//! - stdout JSON lines로 진행을 받아 상태를 바꾸고 `training-state` 이벤트로 알린다.
//!   받은 줄은 `runs\current\progress.jsonl`, stderr는 `runs\current\train.log`에 남긴다.
//! - 중지: `runs\current\STOP` 파일을 만든다. 60초 안에 끝나지 않으면 프로세스 트리를 강제 종료한다.
//! - 한 번에 하나만 돈다. 최근 학습 1회의 상태는 DB와 progress.jsonl로 앱을 다시 켜도 보인다.

use crate::db::repo_training;
use crate::error::{AppError, AppResult};
use crate::worker::for_each_line_lossy;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const STOP_FILE: &str = "STOP";
pub const PROGRESS_FILE: &str = "progress.jsonl";
pub const RESULT_FILE: &str = "result.json";
const STOP_GRACE: Duration = Duration::from_secs(60);

/// 학습 화면 ⑤ 학습 진행에 보이는 최근 학습 1회의 상태
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainingState {
    /// idle | running | done | failed | stopped
    pub status: String,
    pub run_id: Option<i64>,
    pub model_key: Option<String>,
    pub model_label: Option<String>,
    /// `YYYY-MM-DD HH:MM:SS`
    pub started_at: Option<String>,
    /// 학습·검증 배치 수
    pub batch_count: usize,
    /// prepare | train | evaluate (화면에는 아직 쓰지 않는다)
    pub stage: Option<String>,
    pub epoch: u32,
    pub epochs: u32,
    /// [중지]를 눌러 끝나기를 기다리는 중
    pub stopping: bool,
    /// 실패 사유 (로그용. 화면 표시는 설계서 확인 후)
    pub message: Option<String>,
    /// result.json이 있어 [결과 보기]를 쓸 수 있음
    pub has_result: bool,
}

impl Default for TrainingState {
    fn default() -> Self {
        TrainingState {
            status: "idle".into(),
            run_id: None,
            model_key: None,
            model_label: None,
            started_at: None,
            batch_count: 0,
            stage: None,
            epoch: 0,
            epochs: 0,
            stopping: false,
            message: None,
            has_result: false,
        }
    }
}

/// 진행 한 줄을 상태에 반영한다. 끝을 알리는 줄이면 그 상태(done | failed | stopped)를 돌려준다.
pub fn apply_line(st: &mut TrainingState, v: &Value) -> Option<&'static str> {
    let status = v.get("status").and_then(Value::as_str)?;
    match status {
        "running" => {
            if let Some(stage) = v.get("stage").and_then(Value::as_str) {
                st.stage = Some(stage.to_string());
            }
            if let (Some(e), Some(n)) = (
                v.get("epoch").and_then(Value::as_u64),
                v.get("epochs").and_then(Value::as_u64),
            ) {
                st.epochs = n as u32;
                st.epoch = (e as u32).min(st.epochs);
            }
            if st.stage.as_deref() == Some("evaluate") {
                st.epoch = st.epochs; // 학습은 끝났다
            }
            None
        }
        "done" => Some("done"),
        "stopped" => Some("stopped"),
        "failed" => {
            st.message = v
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string);
            Some("failed")
        }
        _ => None,
    }
}

/// 띄울 프로세스
pub struct SpawnSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub job: Value,
    pub out_dir: PathBuf,
}

struct Inner {
    state: TrainingState,
    pid: Option<u32>,
    out_dir: Option<PathBuf>,
}

pub struct TrainingManager {
    inner: Mutex<Inner>,
    on_change: Mutex<Option<Box<dyn Fn(&TrainingState) + Send + Sync>>>,
}

impl TrainingManager {
    pub fn new() -> Self {
        TrainingManager {
            inner: Mutex::new(Inner {
                state: TrainingState::default(),
                pid: None,
                out_dir: None,
            }),
            on_change: Mutex::new(None),
        }
    }

    pub fn set_on_change(&self, f: impl Fn(&TrainingState) + Send + Sync + 'static) {
        *self.on_change.lock().unwrap() = Some(Box::new(f));
    }

    pub fn state(&self) -> TrainingState {
        self.inner.lock().unwrap().state.clone()
    }

    pub fn is_running(&self) -> bool {
        self.inner.lock().unwrap().state.status == "running"
    }

    fn update(&self, f: impl FnOnce(&mut Inner)) {
        let st = {
            let mut g = self.inner.lock().unwrap();
            f(&mut g);
            g.state.clone()
        };
        if let Some(cb) = self.on_change.lock().unwrap().as_ref() {
            cb(&st);
        }
    }

    /// 앱 시작: 앱이 꺼지며 끝나지 못한 기록을 실패로 닫고, 최근 학습 1회를 불러온다.
    pub fn restore(&self, conn: &Connection, current_dir: &Path, label_of: impl Fn(&str) -> String) {
        if let Ok(n) = repo_training::close_orphans(conn) {
            if n > 0 {
                log::warn!("끝나지 못한 학습 기록 {n}건을 실패로 닫았습니다");
            }
        }
        let Ok(Some(row)) = repo_training::last(conn) else {
            return;
        };
        let mut st = TrainingState {
            status: row.status.clone(),
            run_id: Some(row.id),
            model_label: Some(label_of(&row.model_key)),
            model_key: Some(row.model_key.clone()),
            started_at: row.started_at.clone(),
            batch_count: row.trainval_batches.len(),
            ..TrainingState::default()
        };
        // 마지막 진행 줄들로 에포크를 되살린다
        if let Ok(text) = std::fs::read_to_string(current_dir.join(PROGRESS_FILE)) {
            for line in text.lines() {
                if let Ok(v) = serde_json::from_str::<Value>(line) {
                    apply_line(&mut st, &v);
                }
            }
        }
        st.status = row.status;
        st.has_result = st.status == "done" && current_dir.join(RESULT_FILE).is_file();
        self.inner.lock().unwrap().state = st;
    }

    /// 학습 프로세스를 띄운다. 호출 전에 DB 기록(run_id)과 결과 폴더 비우기를 마친다.
    pub fn start(
        self: &Arc<Self>,
        spec: SpawnSpec,
        initial: TrainingState,
        db: Arc<Mutex<Connection>>,
    ) -> AppResult<()> {
        let run_id = initial.run_id.unwrap_or(0);
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .current_dir(&spec.cwd)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUNBUFFERED", "1")
            .env("YOLO_OFFLINE", "1")
            // 원본(IVS.DATASET.BUILDER worklog #25)처럼 Ultralytics의 패키지 자동 설치를 끈다
            .env("YOLO_AUTOINSTALL", "false")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| {
            log::error!("학습 프로세스 실행 실패 {}: {e}", spec.program.display());
            AppError::new("TRAIN_START_FAILED", "학습을 시작하지 못했습니다.")
        })?;
        let pid = child.id();
        log::info!("학습 시작 (run {run_id}, pid {pid})");
        if let Some(mut stdin) = child.stdin.take() {
            let line = serde_json::to_string(&spec.job).unwrap_or_default();
            if let Err(e) = stdin.write_all(line.as_bytes()).and_then(|_| stdin.write_all(b"\n")) {
                log::error!("학습 작업 정보를 넘기지 못했습니다: {e}");
            }
        }
        self.update(|g| {
            g.state = initial;
            g.pid = Some(pid);
            g.out_dir = Some(spec.out_dir.clone());
        });

        let stderr = child.stderr.take();
        let log_path = spec.out_dir.join("train.log");
        std::thread::Builder::new()
            .name("train-stderr".into())
            .spawn(move || {
                let Some(stderr) = stderr else { return };
                let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).ok();
                for_each_line_lossy(stderr, |line| {
                    if let Some(f) = f.as_mut() {
                        let _ = writeln!(f, "{line}");
                    }
                });
            })
            .ok();

        let stdout = child.stdout.take();
        let me = self.clone();
        let progress_path = spec.out_dir.join(PROGRESS_FILE);
        let result_path = spec.out_dir.join(RESULT_FILE);
        std::thread::Builder::new()
            .name("train-stdout".into())
            .spawn(move || {
                let mut terminal: Option<&'static str> = None;
                let mut pf = std::fs::OpenOptions::new().create(true).append(true).open(&progress_path).ok();
                if let Some(stdout) = stdout {
                    for_each_line_lossy(stdout, |line| {
                        let Ok(v) = serde_json::from_str::<Value>(line) else {
                            log::warn!("학습 출력 해석 실패: {}", line.chars().take(200).collect::<String>());
                            return;
                        };
                        if let Some(f) = pf.as_mut() {
                            let _ = writeln!(f, "{line}");
                        }
                        me.update(|g| {
                            if let Some(t) = apply_line(&mut g.state, &v) {
                                terminal = Some(t);
                            }
                        });
                    });
                }
                let code = child.wait().ok().and_then(|s| s.code());
                me.finish(run_id, terminal, code, result_path.is_file(), &db);
            })
            .ok();
        Ok(())
    }

    fn finish(&self, run_id: i64, terminal: Option<&'static str>, code: Option<i32>, has_result: bool, db: &Mutex<Connection>) {
        let mut status = "failed";
        self.update(|g| {
            status = match terminal {
                Some(t) => t,
                None if g.state.stopping => "stopped",
                None => {
                    g.state.message = Some(format!("학습 프로세스가 예기치 않게 끝났습니다 (종료 코드 {code:?})."));
                    "failed"
                }
            };
            g.state.status = status.to_string();
            g.state.stopping = false;
            g.state.has_result = status == "done" && has_result;
            g.pid = None;
        });
        log::info!("학습 끝 (run {run_id}): {status}, 종료 코드 {code:?}");
        if let Some(m) = self.state().message.filter(|_| status == "failed") {
            log::error!("학습 실패 사유: {m}");
        }
        match db.lock() {
            Ok(conn) => {
                if let Err(e) = repo_training::finish(&conn, run_id, status) {
                    log::error!("학습 기록 저장 실패: {e}");
                }
            }
            Err(_) => log::error!("학습 기록 저장 실패: DB 잠금"),
        }
    }

    /// [중지]: STOP 파일을 만들고, 정해진 시간 안에 끝나지 않으면 강제 종료한다.
    pub fn stop(self: &Arc<Self>) -> AppResult<()> {
        let (pid, out_dir) = {
            let g = self.inner.lock().unwrap();
            if g.state.status != "running" {
                return Ok(());
            }
            (g.pid, g.out_dir.clone())
        };
        self.update(|g| g.state.stopping = true);
        if let Some(d) = &out_dir {
            if let Err(e) = std::fs::write(d.join(STOP_FILE), b"") {
                log::error!("STOP 파일을 만들지 못했습니다: {e}");
            }
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            while t0.elapsed() < STOP_GRACE {
                if !me.is_running() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            if me.is_running() {
                log::warn!("학습이 {}초 안에 멈추지 않아 강제 종료합니다", STOP_GRACE.as_secs());
                if let Some(pid) = pid {
                    kill_tree(pid);
                }
            }
        });
        Ok(())
    }

    /// 앱 종료: 아직 돌고 있으면 바로 끝낸다 (화면에서 종료를 막지만 혹시 모를 경우)
    pub fn kill_now(&self) {
        let pid = {
            let g = self.inner.lock().unwrap();
            if g.state.status != "running" {
                return;
            }
            g.pid
        };
        if let Some(pid) = pid {
            log::warn!("앱 종료로 학습을 강제 종료합니다 (pid {pid})");
            kill_tree(pid);
        }
    }
}

/// 학습 프로세스와 데이터 로더 하위 프로세스까지 끝낸다
fn kill_tree(pid: u32) {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    if let Err(e) = cmd.status() {
        log::error!("학습 프로세스 강제 종료 실패: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn applies_progress_lines() {
        let mut st = TrainingState { status: "running".into(), epochs: 30, ..Default::default() };
        assert_eq!(apply_line(&mut st, &json!({"status": "running", "stage": "prepare"})), None);
        assert_eq!((st.stage.as_deref(), st.epoch, st.epochs), (Some("prepare"), 0, 30));
        apply_line(&mut st, &json!({"status": "running", "stage": "train", "epoch": 12, "epochs": 60}));
        assert_eq!((st.epoch, st.epochs), (12, 60));
        apply_line(&mut st, &json!({"status": "running", "stage": "train", "epoch": 99, "epochs": 60}));
        assert_eq!(st.epoch, 60);
        apply_line(&mut st, &json!({"status": "running", "stage": "evaluate", "done": 1, "total": 5}));
        assert_eq!(st.epoch, 60);
        assert_eq!(apply_line(&mut st, &json!({"status": "failed", "message": "라벨 규칙"})), Some("failed"));
        assert_eq!(st.message.as_deref(), Some("라벨 규칙"));
        assert_eq!(apply_line(&mut st, &json!({"status": "done", "model_id": "x"})), Some("done"));
        assert_eq!(apply_line(&mut st, &json!({"status": "stopped"})), Some("stopped"));
        assert_eq!(apply_line(&mut st, &json!({"hello": 1})), None);
    }

    #[test]
    fn restores_last_run() {
        let conn = crate::db::open_memory();
        let d = tempfile::tempdir().unwrap();
        let id = repo_training::insert(&conn, "CellKFD", &["Bottom".into()], &["b1".into(), "b2".into()], &[], "x").unwrap();
        repo_training::finish(&conn, id, "done").unwrap();
        std::fs::write(
            d.path().join(PROGRESS_FILE),
            "{\"status\":\"running\",\"stage\":\"train\",\"epoch\":30,\"epochs\":30}\n{\"status\":\"done\"}\n",
        )
        .unwrap();
        std::fs::write(d.path().join(RESULT_FILE), "{}").unwrap();
        let m = TrainingManager::new();
        m.restore(&conn, d.path(), |k| format!("{k} 이름"));
        let st = m.state();
        assert_eq!(st.status, "done");
        assert_eq!((st.epoch, st.epochs, st.batch_count), (30, 30, 2));
        assert_eq!(st.model_label.as_deref(), Some("CellKFD 이름"));
        assert!(st.has_result);
    }

    /// 실제 학습 프로세스(개발 .venv)로 시작 → 진행 → 완료, 시작 → 중지를 확인한다. 가짜 데이터셋과 .tools가 필요하다.
    /// cargo test real_training_process -- --ignored --nocapture
    /// 묶인 exe로: IVS_TRAIN_FROZEN=1 (먼저 scripts\build_worker.ps1)
    #[test]
    #[ignore]
    fn real_training_process() {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap();
        let data = repo.join("fake_ivs_dataset/fake_ivs_dataset/cell");
        let batch = |folder: &str, n: usize| {
            let d = data.join(folder);
            let mut files: Vec<_> = std::fs::read_dir(&d)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|f| f.ends_with(".jpg"))
                .collect();
            files.sort();
            let images: Vec<Value> = files
                .into_iter()
                .take(n)
                .map(|f| {
                    let (w, h) = imagesize::size(d.join(&f)).map(|s| (s.width, s.height)).unwrap();
                    serde_json::json!({"file": f, "width": w, "height": h})
                })
                .collect();
            serde_json::json!({"name": folder, "site": "Anode Cup Upper", "images_dir": d, "labels_dir": d, "warp_mode": "none", "images": images})
        };
        let profile: Value = serde_json::from_str(&std::fs::read_to_string(repo.join("profiles/cell.json")).unwrap()).unwrap();
        // IVS_TRAIN_FROZEN=1이면 .venv Python 대신 묶인 exe로 돌린다
        let frozen = std::env::var("IVS_TRAIN_FROZEN").is_ok_and(|v| v == "1");
        let run = |epochs: u64, stop_at: Option<u32>| -> (TrainingState, Option<String>) {
            let tmp = tempfile::tempdir().unwrap();
            let out_dir = tmp.path().join("current");
            std::fs::create_dir_all(&out_dir).unwrap();
            let db = Arc::new(Mutex::new(crate::db::open_memory()));
            let run_id = repo_training::insert(&db.lock().unwrap(), "CellKFD", &[], &["AU_trainval_01".into()], &["AU_test".into()], "x").unwrap();
            let mut train = profile["models"][0]["train"].clone();
            train["epochs"] = epochs.into();
            let job = serde_json::json!({
                "run_id": run_id, "tool": "cell", "model_key": "CellKFD", "model_label": "셀 검출 (KFD)", "model_site": null,
                "sites": ["Anode Cup Upper"], "classes": ["cell", "dent"],
                "trainval_batches": [batch("AU_trainval_01", 40)], "test_batches": [batch("AU_test", 6)],
                "train": train, "training": profile["training"], "output_dir": out_dir,
                "builder_dir": repo.join(".tools/ivs_dataset_builder"), "weights_dir": repo.join(".tools/weights"),
                "models_dir": tmp.path().join("models"),
            });
            let m = Arc::new(TrainingManager::new());
            let initial = TrainingState { status: "running".into(), run_id: Some(run_id), epochs: epochs as u32, ..Default::default() };
            let mut job = job;
            let spec = if frozen {
                // 배포와 같은 묶인 exe (worker\dist\ivs_worker, 빌더·가중치도 그 안의 것)
                let w = repo.join("worker/dist/ivs_worker");
                job["builder_dir"] = serde_json::json!(w.join("builder"));
                job["weights_dir"] = serde_json::json!(w.join("weights"));
                SpawnSpec { program: w.join("ivs_worker.exe"), args: vec!["--train".into()], cwd: w, job, out_dir: out_dir.clone() }
            } else {
                SpawnSpec {
                    program: repo.join(".venv/Scripts/python.exe"),
                    args: vec!["-m".into(), "ivs_worker".into(), "--train".into()],
                    cwd: repo.join("worker"),
                    job,
                    out_dir: out_dir.clone(),
                }
            };
            m.start(spec, initial, db.clone()).unwrap();
            let t0 = Instant::now();
            while m.is_running() && t0.elapsed() < Duration::from_secs(600) {
                if let Some(e) = stop_at {
                    if m.state().epoch >= e && !m.state().stopping {
                        m.stop().unwrap();
                    }
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            let st = m.state();
            let db_status = repo_training::last(&db.lock().unwrap()).unwrap().map(|r| r.status);
            println!("{st:?} db={db_status:?} 걸린 시간 {:?}", t0.elapsed());
            // stderr가 끝까지 UTF-8로 읽혀야 한다 (exe가 cp949로 쓰면 첫 줄에서 읽기가 끊겨 학습이 Errno 22로 실패했다)
            let log = std::fs::read_to_string(out_dir.join("train.log")).unwrap_or_default();
            assert!(log.contains("학습 시작"), "train.log에 한글 로그가 없음: {}", log.chars().take(300).collect::<String>());
            if st.status == "done" {
                assert!(out_dir.join(RESULT_FILE).is_file());
                assert!(out_dir.join(PROGRESS_FILE).is_file());
                assert_eq!(std::fs::read_dir(tmp.path().join("models")).unwrap().count(), 1);
            }
            (st, db_status)
        };
        let (st, db) = run(2, None);
        assert_eq!((st.status.as_str(), st.epoch, st.epochs, st.has_result), ("done", 2, 2, true));
        assert_eq!(db.as_deref(), Some("done"));
        let (st, db) = run(30, Some(1));
        assert_eq!((st.status.as_str(), st.has_result, st.stopping), ("stopped", false, false));
        assert_eq!(db.as_deref(), Some("stopped"));
    }

    #[test]
    fn restore_closes_orphan_run() {
        let conn = crate::db::open_memory();
        let d = tempfile::tempdir().unwrap();
        repo_training::insert(&conn, "CellKFD", &[], &[], &[], "x").unwrap();
        let m = TrainingManager::new();
        m.restore(&conn, d.path(), |k| k.to_string());
        assert_eq!(m.state().status, "failed");
        assert!(!m.state().has_result);
    }
}
