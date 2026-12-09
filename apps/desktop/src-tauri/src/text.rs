//! 글자 수 기준 (설계 8.5): NFC 정규화 후 유니코드 코드포인트 수

use crate::error::{AppError, AppResult};
use unicode_normalization::UnicodeNormalization;

pub const MEMO_MAX: usize = 40;

/// NFC 정규화 + 앞뒤 공백 제거 후 40자 이내인지 확인한다.
pub fn normalize_memo(s: &str) -> AppResult<String> {
    let n: String = s.nfc().collect::<String>().trim().to_string();
    if n.chars().count() > MEMO_MAX {
        return Err(AppError::new(
            "MEMO_TOO_LONG",
            format!("메모는 {MEMO_MAX}자 이내로 입력하세요."),
        ));
    }
    Ok(n)
}

pub fn normalize_name(s: &str) -> String {
    s.nfc().collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn korean_40_ok_41_rejected() {
        let s40: String = "가".repeat(40);
        let s41: String = "가".repeat(41);
        assert_eq!(normalize_memo(&s40).unwrap().chars().count(), 40);
        assert!(normalize_memo(&s41).is_err());
    }

    #[test]
    fn nfd_is_normalized_before_count() {
        // NFD로 분해된 '가'(ᄀ + ᅡ) 40개는 NFC로 40자다
        let nfd: String = "\u{1100}\u{1161}".repeat(40);
        assert_eq!(normalize_memo(&nfd).unwrap(), "가".repeat(40));
    }

    #[test]
    fn trims() {
        assert_eq!(normalize_memo("  메모 ").unwrap(), "메모");
    }
}
