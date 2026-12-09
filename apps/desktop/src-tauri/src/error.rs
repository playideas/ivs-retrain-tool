//! 모든 Rust command가 돌려주는 오류 타입 (설계 13장)
//! UI에는 code와 한국어 메시지만 보낸다. 상세 내용은 로그에만 남긴다.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: String,
    pub message_ko: String,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(code: &str, message_ko: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message_ko: message_ko.into(),
        }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message_ko)
    }
}

impl std::error::Error for AppError {}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        log::error!("DB 오류: {e:?}");
        AppError::new("DB", "데이터베이스 처리 중 오류가 발생했습니다.")
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        log::error!("IO 오류: {e:?}");
        AppError::new(
            "IO",
            format!("파일 처리 중 오류가 발생했습니다. ({})", e.kind()),
        )
    }
}

impl From<tauri::Error> for AppError {
    fn from(e: tauri::Error) -> Self {
        log::error!("Tauri 오류: {e:?}");
        AppError::new("INTERNAL", "내부 오류가 발생했습니다.")
    }
}
