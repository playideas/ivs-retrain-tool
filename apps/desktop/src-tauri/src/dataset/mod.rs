//! 데이터셋 핵심 로직 (Tauri와 무관하게 테스트할 수 있게 분리)

pub mod create;
#[cfg(test)]
mod fake_dataset_check;
pub mod label_import;
pub mod naming;
pub mod scan;
pub mod sync;
pub mod warp;

use std::path::Path;

/// 파일명에서 확장자를 뺀 부분
pub fn stem_of(file_name: &str) -> String {
    Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn ext_of(file_name: &str) -> String {
    Path::new(file_name)
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn mtime_str(meta: &std::fs::Metadata) -> String {
    match meta.modified() {
        Ok(t) => chrono::DateTime::<chrono::Local>::from(t)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        Err(_) => crate::db::now_str(),
    }
}
