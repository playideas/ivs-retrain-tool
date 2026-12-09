//! 앱 수명 주기: 창 닫기 가로채기 (설계 8.4, 7.5 ⑥)
//! 창 닫기 요청 → 프론트에 app-close-requested 이벤트 → 프론트가 학습 잠금 확인·자동 저장 후 exit_app 호출

use crate::state::AppState;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, State};

pub const EV_CLOSE_REQUESTED: &str = "app-close-requested";

#[tauri::command]
pub fn frontend_ready(state: State<'_, AppState>) {
    state.frontend_ready.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn exit_app(app: AppHandle) {
    log::info!("앱 종료");
    app.exit(0);
}
