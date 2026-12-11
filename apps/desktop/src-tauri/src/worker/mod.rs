//! Python worker 프로세스 관리 (설계 10장, stdin/stdout 줄 단위 JSON-RPC)
//!
//! - 앱 시작 때 상주 프로세스로 띄우고 `system.info`로 상태를 확인한다.
//! - 요청마다 id를 붙이고, stdout 읽기 스레드가 응답을 id로 돌려준다. 요청마다 타임아웃을 둔다.
//! - stderr는 `logs\worker_YYYYMMDD.log`에 기록한다.
//! - worker가 죽으면 다음 요청 때 1회 재시작한다. 그래도 안 되면 worker가 필요한 기능만 비활성화한다.
//! - 경로·문자열은 JSON(UTF-8)으로만 넘긴다(명령줄 인자로 한글 경로를 넘기지 않음).

use crate::error::{AppError, AppResult};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TIMEOUT_INFO: Duration = Duration::from_secs(60);
pub const TIMEOUT_LOAD: Duration = Duration::from_secs(120);
pub const TIMEOUT_INFER: Duration = Duration::from_secs(30);
pub const TIMEOUT_PREVIEW: Duration = Duration::from_secs(10);
/// 오래 걸리는 작업(warp.apply_batch): 진행 이벤트가 이 시간 이상 없으면 실패
pub const TIMEOUT_IDLE: Duration = Duration::from_secs(30);
/// 응답·취소 확인 주기
const POLL: Duration = Duration::from_millis(100);
const MAX_RESTARTS: u32 = 1;

/// worker 실행 방법
#[derive(Debug, Clone)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// 띄우기 전에 이 폴더(exe 옆 worker\)를 cwd(리소스 폴더)로 복사한다
    pub stage_from: Option<PathBuf>,
}

pub const WORKER_EXE: &str = "ivs_worker.exe";

impl Launch {
    /// PyInstaller로 묶은 실행 파일인가 (아니면 개발용 `python -m ivs_worker`)
    pub fn is_frozen(&self) -> bool {
        self.program.file_name().map_or(false, |n| n.eq_ignore_ascii_case(WORKER_EXE))
    }

    fn frozen(dir: PathBuf, stage_from: Option<PathBuf>) -> Launch {
        Launch {
            program: dir.join(WORKER_EXE),
            args: vec![],
            cwd: dir,
            stage_from,
        }
    }

    /// 실행 파일 찾기 (PyInstaller onedir, M6)
    /// 1. 배포 폴더의 exe 옆 `worker\`가 리소스 폴더 `%LOCALAPPDATA%\<identifier>\resources\worker\`와
    ///    다른 빌드(BUILD_ID)면, 처음 띄울 때 리소스 폴더로 복사해서 쓴다(모델과 같은 방식).
    /// 2. 리소스 폴더 `resources\worker\ivs_worker.exe`
    /// 3. exe 옆 `worker\ivs_worker.exe`
    /// 4. 디버그 빌드: 레포 `.venv\Scripts\python.exe -m ivs_worker` (cwd = 레포 worker\)
    pub fn resolve(resource_dir: Option<&Path>) -> Option<Launch> {
        let exe_side = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("worker")))
            .filter(|d| d.join(WORKER_EXE).is_file());
        let res_side = resource_dir.map(|d| d.join("worker"));
        if let Some(res) = res_side {
            let res_ok = res.join(WORKER_EXE).is_file();
            if let Some(src) = &exe_side {
                if !res_ok || crate::resources::build_id(src) != crate::resources::build_id(&res) {
                    return Some(Launch::frozen(res, Some(src.clone())));
                }
            }
            if res_ok {
                return Some(Launch::frozen(res, None));
            }
        }
        if let Some(src) = exe_side {
            return Some(Launch::frozen(src, None));
        }
        if cfg!(debug_assertions) {
            let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
            let py = repo.join(".venv").join("Scripts").join("python.exe");
            if py.is_file() {
                return Some(Launch {
                    program: py,
                    args: vec!["-m".into(), "ivs_worker".into()],
                    cwd: repo.join("worker"),
                    stage_from: None,
                });
            }
        }
        None
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStatus {
    /// starting | ready | failed
    pub state: &'static str,
    /// `system.info` 결과
    pub info: Option<Value>,
    pub reason: Option<String>,
}

type Reply = Result<Value, AppError>;

/// 읽기 스레드가 요청 쪽으로 넘기는 것: 진행 이벤트 또는 최종 응답
enum Msg {
    Event(Value),
    Reply(Reply),
}

type Pending = Arc<Mutex<HashMap<u64, Sender<Msg>>>>;

struct Proc {
    child: Child,
    stdin: ChildStdin,
    pending: Pending,
    alive: Arc<AtomicBool>,
}

pub struct WorkerManager {
    launch: Mutex<Option<Launch>>,
    /// 처음 실행: exe 옆 worker\를 리소스 폴더로 복사하는 중 (오래 걸릴 수 있어 요청이 기다린다)
    preparing: AtomicBool,
    log_dir: PathBuf,
    proc: Mutex<Option<Proc>>,
    status: Mutex<WorkerStatus>,
    next_id: AtomicU64,
    /// 몇 번째로 띄운 프로세스인지 (재시작하면 올라간다. 모델은 다시 로드해야 한다)
    generation: AtomicU64,
    restarts: AtomicU32,
    shutting_down: AtomicBool,
    on_status: Mutex<Option<Box<dyn Fn(&WorkerStatus) + Send + Sync>>>,
}

impl WorkerManager {
    pub fn new(launch: Option<Launch>, log_dir: PathBuf) -> Self {
        WorkerManager {
            launch: Mutex::new(launch),
            preparing: AtomicBool::new(false),
            log_dir,
            proc: Mutex::new(None),
            status: Mutex::new(WorkerStatus {
                state: "starting",
                info: None,
                reason: None,
            }),
            next_id: AtomicU64::new(1),
            generation: AtomicU64::new(0),
            restarts: AtomicU32::new(0),
            shutting_down: AtomicBool::new(false),
            on_status: Mutex::new(None),
        }
    }

    pub fn set_on_status(&self, f: impl Fn(&WorkerStatus) + Send + Sync + 'static) {
        *self.on_status.lock().unwrap() = Some(Box::new(f));
    }

    pub fn status(&self) -> WorkerStatus {
        self.status.lock().unwrap().clone()
    }

    /// 학습 모드(`--train`)로 띄울 실행 방법. 상주 worker와 같은 실행 파일이다.
    /// 처음 실행이라 리소스 폴더로 복사하는 중이면 기다리지 않고 알린다.
    pub fn training_launch(&self) -> AppResult<Launch> {
        let launch = self.launch.lock().unwrap().clone();
        match launch {
            Some(l) if self.preparing.load(Ordering::SeqCst) || l.stage_from.is_some() => Err(AppError::new(
                "WORKER_PREPARING",
                "추론 엔진을 준비하는 중입니다. 잠시 뒤 다시 시작하세요.",
            )),
            Some(l) => Ok(l),
            None => Err(AppError::new("WORKER_UNAVAILABLE", "학습 실행 파일이 없습니다.")),
        }
    }

    fn set_status(&self, st: WorkerStatus) {
        *self.status.lock().unwrap() = st.clone();
        if let Some(f) = self.on_status.lock().unwrap().as_ref() {
            f(&st);
        }
    }

    fn fail(&self, reason: impl Into<String>) {
        let reason = reason.into();
        log::error!("worker 사용 불가: {reason}");
        self.set_status(WorkerStatus {
            state: "failed",
            info: None,
            reason: Some(reason),
        });
    }

    /// 앱 시작 때 1회: 띄우고 `system.info` 확인
    pub fn start(&self) {
        if self.launch.lock().unwrap().is_none() {
            self.fail("worker 실행 파일이 없습니다.");
            return;
        }
        self.stage();
        match self
            .spawn()
            .and_then(|_| self.call("system.info", json!({}), TIMEOUT_INFO))
        {
            Ok(info) => {
                log::info!("worker 준비: {info}");
                self.set_status(WorkerStatus {
                    state: "ready",
                    info: Some(info),
                    reason: None,
                });
            }
            Err(e) => self.fail(format!("worker를 시작하지 못했습니다. ({})", e.message_ko)),
        }
    }

    /// exe 옆 worker\를 리소스 폴더로 복사한다(처음 실행, 또는 워커 빌드가 바뀐 경우).
    /// 실패하면 exe 옆 폴더에서 바로 띄운다.
    fn stage(&self) {
        let Some((src, dst)) = self
            .launch
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|l| l.stage_from.clone().map(|s| (s, l.cwd.clone())))
        else {
            return;
        };
        self.preparing.store(true, Ordering::SeqCst);
        self.set_status(WorkerStatus {
            state: "starting",
            info: None,
            reason: Some("처음 실행이라 추론 엔진을 준비하는 중입니다. 1~2분 걸릴 수 있습니다.".into()),
        });
        log::info!("worker 복사: {} → {}", src.display(), dst.display());
        let t0 = Instant::now();
        let next = match crate::resources::stage_dir(&src, &dst) {
            Ok(n) => {
                log::info!("worker 복사 완료: 파일 {n}개, {:?}", t0.elapsed());
                Launch::frozen(dst, None)
            }
            Err(e) => {
                log::error!("worker를 리소스 폴더로 복사하지 못해 exe 옆 폴더에서 실행합니다: {e}");
                Launch::frozen(src, None)
            }
        };
        *self.launch.lock().unwrap() = Some(next);
        self.preparing.store(false, Ordering::SeqCst);
    }

    fn spawn(&self) -> AppResult<()> {
        let guard = self.launch.lock().unwrap();
        let launch = guard
            .as_ref()
            .ok_or_else(|| AppError::new("WORKER_UNAVAILABLE", "worker 실행 파일이 없습니다."))?;
        let mut cmd = Command::new(&launch.program);
        cmd.args(&launch.args)
            .current_dir(&launch.cwd)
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
            log::error!("worker 실행 실패 {}: {e}", launch.program.display());
            AppError::new("WORKER_UNAVAILABLE", "worker를 실행하지 못했습니다.")
        })?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        log::info!("worker 시작 (pid {}, {}번째)", child.id(), gen);

        // 응답 읽기
        {
            let pending = pending.clone();
            let alive = alive.clone();
            std::thread::Builder::new()
                .name("worker-stdout".into())
                .spawn(move || {
                    for_each_line_lossy(stdout, |line| route(&pending, line));
                    alive.store(false, Ordering::SeqCst);
                    // 기다리던 요청은 sender가 사라지면서 끊김으로 끝난다
                    pending.lock().unwrap().clear();
                    log::warn!("worker 출력이 끝났습니다 ({gen}번째)");
                })
                .ok();
        }
        // 로그
        {
            let dir = self.log_dir.clone();
            std::thread::Builder::new()
                .name("worker-stderr".into())
                .spawn(move || {
                    for_each_line_lossy(stderr, |line| append_worker_log(&dir, line));
                })
                .ok();
        }
        *self.proc.lock().unwrap() = Some(Proc {
            child,
            stdin,
            pending,
            alive,
        });
        Ok(())
    }

    /// 살아 있는지 확인하고, 죽었으면 1회 재시작한다.
    fn ensure(&self) -> AppResult<()> {
        if self.shutting_down.load(Ordering::SeqCst) {
            return Err(AppError::new(
                "WORKER_UNAVAILABLE",
                "앱을 종료하는 중입니다.",
            ));
        }
        // 시작(또는 재시작) 중이면 끝날 때까지 기다린다
        let t0 = std::time::Instant::now();
        while self.status().state == "starting" && (t0.elapsed() < TIMEOUT_INFO || self.preparing.load(Ordering::SeqCst)) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let alive = self
            .proc
            .lock()
            .unwrap()
            .as_ref()
            .map(|p| p.alive.load(Ordering::SeqCst))
            .unwrap_or(false);
        if alive {
            return Ok(());
        }
        if self.status().state == "failed" && self.restarts.load(Ordering::SeqCst) >= MAX_RESTARTS {
            return Err(AppError::new(
                "WORKER_UNAVAILABLE",
                "worker를 사용할 수 없습니다.",
            ));
        }
        if self.restarts.fetch_add(1, Ordering::SeqCst) >= MAX_RESTARTS {
            self.fail("worker가 다시 종료되어 사용할 수 없습니다.");
            return Err(AppError::new(
                "WORKER_UNAVAILABLE",
                "worker를 사용할 수 없습니다.",
            ));
        }
        log::warn!("worker가 종료되어 다시 시작합니다");
        if let Some(mut p) = self.proc.lock().unwrap().take() {
            let _ = p.child.kill();
        }
        self.set_status(WorkerStatus {
            state: "starting",
            info: None,
            reason: None,
        });
        match self
            .spawn()
            .and_then(|_| self.call("system.info", json!({}), TIMEOUT_INFO))
        {
            Ok(info) => {
                self.set_status(WorkerStatus {
                    state: "ready",
                    info: Some(info),
                    reason: None,
                });
                Ok(())
            }
            Err(e) => {
                self.fail(format!(
                    "worker를 다시 시작하지 못했습니다. ({})",
                    e.message_ko
                ));
                Err(e)
            }
        }
    }

    /// 요청을 보내고 응답을 기다린다(블로킹). UI 스레드에서 부르지 말 것.
    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> AppResult<Value> {
        self.ensure()?;
        self.call(method, params, timeout)
    }

    /// 오래 걸리는 요청. `on_event`로 진행 이벤트를 받는다.
    /// `idle`: 이벤트·응답이 이 시간 이상 없으면 실패.
    /// `cancel`이 서면 worker에 `job.cancel`을 보내고, worker가 `CANCELLED`로 끝낼 때까지 기다린다.
    pub fn request_stream(
        &self,
        method: &str,
        params: Value,
        idle: Duration,
        cancel: &AtomicBool,
        mut on_event: impl FnMut(&Value),
    ) -> AppResult<Value> {
        self.ensure()?;
        self.call_with(method, params, idle, Some(cancel), &mut on_event)
    }

    fn call(&self, method: &str, params: Value, timeout: Duration) -> AppResult<Value> {
        self.call_with(method, params, timeout, None, &mut |_| {})
    }

    fn write_line(&self, line: &str) -> std::io::Result<()> {
        let mut guard = self.proc.lock().unwrap();
        let p = guard
            .as_mut()
            .ok_or_else(|| std::io::Error::other("worker가 실행 중이 아닙니다"))?;
        writeln!(p.stdin, "{line}").and_then(|_| p.stdin.flush())
    }

    fn call_with(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
        on_event: &mut dyn FnMut(&Value),
    ) -> AppResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = channel();
        let pending = {
            let mut guard = self.proc.lock().unwrap();
            let p = guard.as_mut().ok_or_else(|| {
                AppError::new("WORKER_UNAVAILABLE", "worker가 실행 중이 아닙니다.")
            })?;
            p.pending.lock().unwrap().insert(id, tx);
            let line = json!({ "id": id, "method": method, "params": params }).to_string();
            if let Err(e) = writeln!(p.stdin, "{line}").and_then(|_| p.stdin.flush()) {
                p.pending.lock().unwrap().remove(&id);
                log::error!("worker 요청 쓰기 실패 {method}: {e}");
                return Err(AppError::new("WORKER_DIED", "worker와 연결이 끊겼습니다."));
            }
            p.pending.clone()
        };
        let mut last = Instant::now();
        let mut cancel_sent = false;
        loop {
            // 진행 이벤트가 계속 와도 취소가 늦지 않게 매번 확인한다
            if !cancel_sent && cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                cancel_sent = true;
                last = Instant::now();
                let cid = self.next_id.fetch_add(1, Ordering::SeqCst);
                let line = json!({ "id": cid, "method": "job.cancel", "params": { "target_id": id } });
                log::info!("worker 작업 취소 요청 {method} (id {id})");
                if let Err(e) = self.write_line(&line.to_string()) {
                    log::error!("worker 취소 요청 쓰기 실패: {e}");
                }
            }
            match rx.recv_timeout(POLL) {
                Ok(Msg::Reply(reply)) => return reply,
                Ok(Msg::Event(ev)) => {
                    last = Instant::now();
                    on_event(&ev);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if last.elapsed() >= timeout {
                        pending.lock().unwrap().remove(&id);
                        log::error!("worker 응답 시간 초과 {method} ({}초)", timeout.as_secs());
                        return Err(AppError::new(
                            "WORKER_TIMEOUT",
                            "worker 응답 시간이 지났습니다.",
                        ));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(AppError::new("WORKER_DIED", "worker가 종료되었습니다."));
                }
            }
        }
    }

    /// 앱 종료: stdin을 닫아 worker가 스스로 끝나게 하고, 늦으면 강제 종료한다.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let Some(Proc {
            mut child, stdin, ..
        }) = self.proc.lock().unwrap().take()
        else {
            return;
        };
        drop(stdin);
        for _ in 0..20 {
            if let Ok(Some(_)) = child.try_wait() {
                log::info!("worker 종료");
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
        log::warn!("worker 강제 종료");
    }
}

/// 자식 프로세스 출력을 줄 단위로 끝까지 읽는다. UTF-8이 아닌 바이트는 U+FFFD로 바꾸고 계속 읽는다.
///
/// `BufRead::lines()`는 UTF-8이 아닌 줄에서 오류를 내는데, 그때 읽기를 멈추면 파이프가 닫혀
/// 자식이 다음에 쓸 때 실패한다(Windows Python: `OSError: [Errno 22] Invalid argument`).
/// 그래서 읽기는 파이프가 끝날 때(자식 종료)까지 멈추지 않는다.
pub(crate) fn for_each_line_lossy(reader: impl std::io::Read, mut f: impl FnMut(&str)) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                f(&String::from_utf8_lossy(&buf));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn route(pending: &Mutex<HashMap<u64, Sender<Msg>>>, line: &str) {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        log::warn!(
            "worker 출력 해석 실패: {}",
            line.chars().take(200).collect::<String>()
        );
        return;
    };
    if v.get("event").is_some() {
        // 진행 이벤트: 요청 쪽으로 넘기기만 하고 대기 목록에서 빼지 않는다
        if let Some(id) = v.get("id").and_then(Value::as_u64) {
            if let Some(tx) = pending.lock().unwrap().get(&id) {
                let _ = tx.send(Msg::Event(v));
            }
        }
        return;
    }
    let Some(id) = v.get("id").and_then(Value::as_u64) else {
        return;
    };
    let Some(tx) = pending.lock().unwrap().remove(&id) else {
        return;
    };
    let reply = if let Some(err) = v.get("error") {
        let code = err
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("INTERNAL");
        let msg = err
            .get("message_ko")
            .and_then(Value::as_str)
            .unwrap_or("worker 오류가 발생했습니다.");
        let detail = err.get("detail").and_then(Value::as_str).unwrap_or("");
        log::warn!("worker 오류 {code}: {msg} {detail}");
        Err(AppError::new(code, msg))
    } else {
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    };
    let _ = tx.send(Msg::Reply(reply));
}

fn append_worker_log(dir: &Path, line: &str) {
    let now = chrono::Local::now();
    let file = dir.join(format!("worker_{}.log", now.format("%Y%m%d")));
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = writeln!(f, "{line}");
    }
    #[cfg(debug_assertions)]
    eprintln!("[worker] {line}");
}

#[cfg(test)]
mod tests {
    use super::for_each_line_lossy;

    #[test]
    fn reads_past_non_utf8_lines() {
        // cp949 "학습" 줄이 섞여도 멈추지 않고 끝까지 읽는다 (CRLF·마지막 줄 개행 없음 포함)
        let input: &[u8] = b"first\r\n\xc7\xd0\xbd\xc0 start\nlast";
        let mut lines = Vec::new();
        for_each_line_lossy(input, |l| lines.push(l.to_string()));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "first");
        assert!(lines[1].ends_with(" start") && lines[1].contains('\u{FFFD}'));
        assert_eq!(lines[2], "last");
    }
}
