mod commands;
mod dataset;
mod db;
mod error;
mod labels;
mod logging;
mod models;
mod paths;
mod profile;
mod resources;
mod shortcut;
mod sort;
mod state;
mod text;
mod training;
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

/// 시작 전에 띄우는 오류 창 (화면 엔진이 없어도 보이도록 Windows 기본 메시지 창을 쓴다)
fn startup_error(msg: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(msg), wide("IVS 재학습 도구"));
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONERROR);
    }
}

pub fn run() {
    // 설치 파일 없이 exe 하나로 배포하므로(2026-12-10 피드백) WebView2 런타임은 PC에 있어야 한다.
    // Windows 11은 기본 포함, Windows 10은 대부분 Windows 업데이트로 깔려 있다. 없으면 빈 창 대신 안내한다.
    if let Err(e) = tauri::webview_version() {
        eprintln!("WebView2 확인 실패: {e}");
        startup_error(
            "이 PC에 Microsoft Edge WebView2 런타임이 없어 프로그램을 열 수 없습니다.\n\n\
             WebView2 런타임(Evergreen Standalone Installer, x64)을 설치한 뒤 다시 실행하세요.",
        );
        return;
    }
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
            // 리소스 폴더: %LOCALAPPDATA%\<identifier>\resources (설치 없이 exe 하나로 배포, 2026-12-10 피드백)
            let resource_dir = app.path().app_local_data_dir().ok().map(|d| d.join("resources"));
            let launch = Launch::resolve(resource_dir.as_deref());
            log::info!("worker 실행: {:?}", launch.as_ref().map(|l| &l.program));
            let worker = Arc::new(WorkerManager::new(launch, paths.logs()));
            let mut bundled = Vec::new();
            if let Some(d) = &resource_dir {
                match resources::ensure_models(d) {
                    Ok(Some(models)) => bundled.push(models),
                    Ok(None) => {}
                    Err(e) => log::error!("기본 모델을 풀지 못했습니다 ({}): {e}", d.display()),
                }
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

            // 학습 (설계 11.3): 최근 학습 1회 상태를 되살리고, 바뀔 때마다 화면에 알린다
            let training = Arc::new(training::TrainingManager::new());
            training.restore(&conn, &paths.runs().join("current"), |key| {
                profile
                    .models
                    .iter()
                    .find(|m| m.key == key)
                    .map_or_else(|| key.to_string(), |m| m.label.clone())
            });
            {
                let handle = app.handle().clone();
                training.set_on_change(move |st| commands::training::emit_state(&handle, st));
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
                training,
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
            commands::models::list_model_groups,
            commands::models::get_model_info,
            commands::models::get_model_state,
            commands::models::select_model,
            commands::models::infer_image,
            commands::infer_batch::start_infer_batch,
            commands::infer_batch::cancel_infer_batch,
            commands::shortcut::get_shortcut_offer,
            commands::shortcut::answer_shortcut_offer,
            commands::training::get_training_state,
            commands::training::get_training_summary,
            commands::training::start_training,
            commands::training::stop_training,
        ])
        .build(tauri::generate_context!())
        .expect("앱 실행 실패")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(state) = app.try_state::<AppState>() {
                    state.training.kill_now();
                    state.worker.shutdown();
                }
            }
        });
}
