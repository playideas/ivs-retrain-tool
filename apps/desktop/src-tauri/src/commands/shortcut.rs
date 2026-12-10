//! 첫 실행 바탕화면 바로가기 묻기 (shortcut.rs)

use crate::error::{AppError, AppResult};
use crate::shortcut::{Ctx, OfferKind};
use crate::state::AppState;
use serde::Serialize;
use tauri::{AppHandle, Manager};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutOffer {
    pub kind: OfferKind,
    /// 바로가기 이름 (확장자 없음)
    pub name: String,
}

fn ctx(app: &AppHandle) -> Option<Ctx> {
    let name = app.state::<AppState>().profile.product_name.clone();
    let dir = app.path().app_local_data_dir().ok()?;
    Ctx::detect(&name, &dir)
}

/// 물어볼 것이 없으면 null (디버그 빌드, exe 옆 worker 없음, 이미 답함, 바로가기가 이미 이 exe)
#[tauri::command]
pub async fn get_shortcut_offer(app: AppHandle) -> AppResult<Option<ShortcutOffer>> {
    tauri::async_runtime::spawn_blocking(move || {
        let c = ctx(&app)?;
        c.offer().map(|kind| ShortcutOffer { kind, name: c.name.clone() })
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "작업이 중단되었습니다."))
}

#[tauri::command]
pub async fn answer_shortcut_offer(app: AppHandle, accept: bool) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(c) = ctx(&app) else {
            return Ok(());
        };
        c.answer(accept).map_err(|e| {
            log::error!("바탕화면 바로가기 처리 실패: {e}");
            AppError::new("SHORTCUT", format!("바탕화면 바로가기를 만들지 못했습니다: {e}"))
        })
    })
    .await
    .map_err(|_| AppError::new("INTERNAL", "작업이 중단되었습니다."))?
}
