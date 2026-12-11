use crate::commands::models::ModelService;
use crate::error::{AppError, AppResult};
use crate::paths::DataPaths;
use crate::profile::Profile;
use crate::training::TrainingManager;
use crate::worker::WorkerManager;
use rusqlite::Connection;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard};

pub struct AppState {
    pub profile: Profile,
    pub paths: DataPaths,
    pub db: Arc<Mutex<Connection>>,
    /// 진행 중인 장기 작업의 취소 플래그
    pub jobs: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>>,
    pub next_job_id: AtomicU64,
    /// 배치 생성은 한 번에 하나만
    pub creating: Arc<AtomicBool>,
    /// 전체 추론은 한 번에 하나만 (7.5 ⑤)
    pub inferring: AtomicBool,
    /// 프론트가 창 닫기 이벤트를 처리할 준비가 됐는지 (8.4)
    pub frontend_ready: AtomicBool,
    /// Python worker (설계 10장)
    pub worker: Arc<WorkerManager>,
    /// 모델 저장소·선택 상태 (설계 11.2)
    pub models: Arc<ModelService>,
    /// 학습 실행 (설계 11.3). 한 번에 하나만
    pub training: Arc<TrainingManager>,
}

impl AppState {
    pub fn conn(&self) -> AppResult<MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|_| AppError::new("INTERNAL", "DB 잠금에 실패했습니다."))
    }

    /// 파일·DB 작업을 UI 스레드 밖에서 실행한다.
    pub async fn blocking<T, F>(&self, f: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection, &DataPaths, &Profile) -> AppResult<T> + Send + 'static,
    {
        let db = self.db.clone();
        let paths = self.paths.clone();
        let profile = self.profile.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut conn = db
                .lock()
                .map_err(|_| AppError::new("INTERNAL", "DB 잠금에 실패했습니다."))?;
            f(&mut conn, &paths, &profile)
        })
        .await
        .map_err(|_| AppError::new("INTERNAL", "작업이 중단되었습니다."))?
    }
}
