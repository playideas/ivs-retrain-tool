//! 파일 시스템 보조 command — 라벨링 예시 (LB-03, 설계 7.6)

use crate::dataset::ext_of;
use crate::error::{AppError, AppResult};
use crate::sort::sort_explorer;
use crate::state::AppState;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

/// examples\ 폴더의 이미지 전체 경로(탐색기 이름순). 열 때마다 다시 읽는다.
#[tauri::command]
pub fn list_examples(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    let dir = state.paths.examples();
    std::fs::create_dir_all(&dir)?;
    let mut names: Vec<String> = std::fs::read_dir(&dir)?
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| state.profile.is_image_ext(&ext_of(n)))
        .collect();
    sort_explorer(&mut names);
    Ok(names
        .into_iter()
        .map(|n| dir.join(n).to_string_lossy().to_string())
        .collect())
}

#[tauri::command]
pub fn open_examples_folder(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let dir = state.paths.examples();
    std::fs::create_dir_all(&dir)?;
    app.opener()
        .open_path(dir.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| {
            log::error!("예시 폴더 열기 실패: {e}");
            AppError::new("OPEN_FAILED", "예시 폴더를 열 수 없습니다.")
        })
}
