mod commands;
mod dataset;
mod db;
mod error;
mod labels;
mod logging;
mod models;
mod paths;
mod profile;
mod sort;
mod state;
mod text;
mod worker;
mod yolo;

use paths::DataPaths;
use profile::Profile;
use state::AppState;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, RunEvent};
use worker::{Launch, WorkerManager};

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let profile = Profile::embedded();
            let paths = DataPaths::for_tool(&profile.tool);
            paths.ensure()?;
            logging::init(paths.logs());
            log::info!(
                "시작: {} v{} (데이터 루트 {})",
                profile.product_name,
                env!("CARGO_PKG_VERSION"),
                paths.root.display()
            );
            paths.cleanup_tmp();

            let conn = db::open(&paths.db_file())?;
            db::repo_sites::ensure_builtin(&conn, &profile.sites)?;

            // 이미지 표시 범위: 데이터 루트. 내부 폴더(.internal)는 막는다(8.1)
            let scope = app.asset_protocol_scope();
            scope.allow_directory(&paths.root, true)?;
            scope.forbid_directory(paths.internal(), true)?;

            // worker와 모델 저장소 (설계 10장, 11.2)
            let resource_dir = app.path().resource_dir().ok();
            let launch = Launch::resolve(resource_dir.as_deref());
            log::info!("worker 실행: {:?}", launch.as_ref().map(|l| &l.program));
            let worker = Arc::new(WorkerManager::new(launch, paths.logs()));
            let mut bundled = Vec::new();
            if let Some(d) = &resource_dir {
                bundled.push(d.join("models"));
            }
            if cfg!(debug_assertions) {
                bundled.push(
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../../../models")
                        .join(&profile.tool),
                );
            }
            let store = models::ModelStore::new(&profile.tool, bundled, paths.internal_models());
            let models = Arc::new(commands::models::ModelService::new(store));
            {
                let handle = app.handle().clone();
                worker.set_on_status(move |_| commands::models::emit_state(&handle));
            }

            app.manage(AppState {
                profile,
                paths,
                db: Arc::new(Mutex::new(conn)),
                jobs: Arc::new(Mutex::new(HashMap::new())),
                next_job_id: AtomicU64::new(0),
                creating: Arc::new(AtomicBool::new(false)),
                inferring: AtomicBool::new(false),
                frontend_ready: AtomicBool::new(false),
                worker,
                models,
            });
            commands::models::start_background(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                // 프론트가 준비됐으면 닫기 판단을 프론트에 맡긴다(학습 잠금, 자동 저장)
                if state.frontend_ready.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.emit(commands::app::EV_CLOSE_REQUESTED, ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app::frontend_ready,
            commands::app::exit_app,
            commands::dataset::get_app_info,
            commands::dataset::list_sites,
            commands::dataset::list_batches,
            commands::dataset::get_batch,
            commands::dataset::set_batch_usage,
            commands::dataset::update_batch_memo,
            commands::dataset::sync_batch_labels,
            commands::dataset::list_batch_images,
            commands::dataset::scan_folders,
            commands::dataset::propose_batch_names,
            commands::dataset::start_create_batches,
            commands::dataset::cancel_create_batches,
            commands::dataset::preview_warp,
            commands::dataset::list_folder_images,
            commands::labeling::open_labeling,
            commands::labeling::load_labels,
            commands::labeling::save_labels,
            commands::fs::list_examples,
            commands::fs::open_examples_folder,
            commands::models::list_models,
            commands::models::get_model_state,
            commands::models::select_model,
            commands::models::infer_image,
            commands::infer_batch::start_infer_batch,
            commands::infer_batch::cancel_infer_batch,
        ])
        .build(tauri::generate_context!())
        .expect("앱 실행 실패")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(state) = app.try_state::<AppState>() {
                    state.worker.shutdown();
                }
            }
        });
}
