//! 탐색기 이름순 정렬 (설계 8.2)
//! Windows StrCmpLogicalW를 그대로 써서 탐색기와 같은 순서를 낸다.

use std::cmp::Ordering;

#[cfg(windows)]
pub fn explorer_cmp(a: &str, b: &str) -> Ordering {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::StrCmpLogicalW;
    let wa: Vec<u16> = a.encode_utf16().chain(std::iter::once(0)).collect();
    let wb: Vec<u16> = b.encode_utf16().chain(std::iter::once(0)).collect();
    let r = unsafe { StrCmpLogicalW(PCWSTR(wa.as_ptr()), PCWSTR(wb.as_ptr())) };
    r.cmp(&0)
}

#[cfg(not(windows))]
pub fn explorer_cmp(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

pub fn sort_explorer(names: &mut [String]) {
    names.sort_by(|a, b| explorer_cmp(a, b));
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn numbers_sort_numerically() {
        let mut v: Vec<String> = ["img10.jpg", "img2.jpg", "img1.jpg", "IMG3.jpg"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        sort_explorer(&mut v);
        assert_eq!(v, vec!["img1.jpg", "img2.jpg", "IMG3.jpg", "img10.jpg"]);
    }

    #[test]
    fn korean_names() {
        let mut v: Vec<String> = ["사진 10.png", "사진 9.png"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        sort_explorer(&mut v);
        assert_eq!(v[0], "사진 9.png");
    }
}
