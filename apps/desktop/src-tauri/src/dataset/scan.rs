//! 배치 생성 전 폴더 검사 (설계 7.2 폴더 선택)

use super::{ext_of, stem_of};
use crate::profile::Profile;
use crate::sort::sort_explorer;
use crate::yolo;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exclusion {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassesMismatch {
    pub folder: Vec<String>,
    pub profile: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderScan {
    pub path: String,
    pub folder_name: String,
    pub image_count: usize,
    /// 가져올 라벨 파일 수 (형식 정상)
    pub label_files: usize,
    /// 형식 오류·class id 범위 밖으로 빠진 라벨 수
    pub label_invalid: usize,
    /// classes.txt 불일치로 빠진 라벨 수
    pub label_skipped: usize,
    pub classes_mismatch: Option<ClassesMismatch>,
    pub excluded: Option<Exclusion>,
    /// 탐색기 이름순 첫 이미지 전체 경로 (DS-03 대표 이미지)
    pub first_image: Option<String>,
    /// 탐색기 이름순 이미지 파일명
    #[serde(skip)]
    pub images: Vec<String>,
    /// 이미지 파일명 → 가져올 txt 파일명
    #[serde(skip)]
    pub labels: HashMap<String, String>,
}

impl FolderScan {
    fn new(path: &Path) -> Self {
        FolderScan {
            path: path.to_string_lossy().to_string(),
            folder_name: path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().to_string()),
            image_count: 0,
            label_files: 0,
            label_invalid: 0,
            label_skipped: 0,
            classes_mismatch: None,
            excluded: None,
            first_image: None,
            images: vec![],
            labels: HashMap::new(),
        }
    }

    fn exclude(mut self, code: &str, message: String) -> Self {
        self.excluded = Some(Exclusion {
            code: code.to_string(),
            message,
        });
        self
    }
}

fn join_names(groups: &[String]) -> String {
    let mut s = groups
        .iter()
        .take(5)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if groups.len() > 5 {
        s.push_str(&format!(" 외 {}건", groups.len() - 5));
    }
    s
}

pub fn scan_folder(path: &Path, profile: &Profile) -> FolderScan {
    let scan = FolderScan::new(path);
    if !path.is_dir() {
        return scan.exclude("NOT_DIR", "폴더가 아닙니다.".into());
    }
    let rd = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(e) => {
            log::warn!("폴더 읽기 실패 {}: {e}", path.display());
            return scan.exclude("READ_FAILED", "폴더를 읽을 수 없습니다.".into());
        }
    };

    let mut images: Vec<String> = vec![];
    let mut txts: HashMap<String, String> = HashMap::new(); // 소문자 stem → txt 파일명
    let mut classes_file: Option<String> = None;
    for e in rd.flatten() {
        if !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue; // 하위 폴더는 보지 않는다
        }
        let name = e.file_name().to_string_lossy().to_string();
        let ext = ext_of(&name);
        if profile.is_image_ext(&ext) {
            images.push(name);
        } else if ext.eq_ignore_ascii_case("txt") {
            if name.eq_ignore_ascii_case(yolo::CLASSES_FILE) {
                classes_file = Some(name);
            } else {
                txts.insert(stem_of(&name).to_lowercase(), name);
            }
        }
    }

    let mut scan = scan;
    if images.is_empty() {
        return scan.exclude("NO_IMAGES", "이미지가 없습니다.".into());
    }
    sort_explorer(&mut images);

    // 같은 stem 이미지 (대소문자 무시)
    let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
    for img in &images {
        by_stem
            .entry(stem_of(img).to_lowercase())
            .or_default()
            .push(img.clone());
    }
    let mut dups: Vec<String> = by_stem
        .values()
        .filter(|v| v.len() > 1)
        .map(|v| v.join(" / "))
        .collect();
    if !dups.is_empty() {
        sort_explorer(&mut dups);
        return scan.exclude(
            "DUP_STEM",
            format!("이름이 같은 이미지가 있습니다: {}", join_names(&dups)),
        );
    }
    // stem이 classes인 이미지는 labels\classes.txt와 겹친다
    if let Some(v) = by_stem.get("classes") {
        return scan.exclude(
            "CLASSES_STEM",
            format!("'classes' 이름의 이미지는 쓸 수 없습니다: {}", v.join(", ")),
        );
    }

    scan.image_count = images.len();
    scan.first_image = Some(path.join(&images[0]).to_string_lossy().to_string());

    // classes.txt 비교
    let profile_keys = profile.class_keys();
    let mut import_labels = true;
    if let Some(cf) = &classes_file {
        let folder_keys = std::fs::read_to_string(path.join(cf))
            .map(|t| yolo::parse_classes_txt(&t))
            .unwrap_or_default();
        if folder_keys != profile_keys {
            import_labels = false;
            scan.classes_mismatch = Some(ClassesMismatch {
                folder: folder_keys,
                profile: profile_keys.clone(),
            });
        }
    }

    for img in &images {
        let Some(txt) = txts.get(&stem_of(img).to_lowercase()) else {
            continue;
        };
        if !import_labels {
            scan.label_skipped += 1;
            continue;
        }
        let ok = std::fs::read_to_string(path.join(txt))
            .map_err(|e| e.to_string())
            .and_then(|t| yolo::parse(&t, profile.num_classes()));
        match ok {
            Ok(_) => {
                scan.label_files += 1;
                scan.labels.insert(img.clone(), txt.clone());
            }
            Err(e) => {
                log::info!("라벨 형식 오류 {}: {e}", path.join(txt).display());
                scan.label_invalid += 1;
            }
        }
    }

    scan.images = images;
    scan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::test_profile;
    use std::fs;

    fn touch(dir: &Path, name: &str, content: &str) {
        fs::write(dir.join(name), content).unwrap();
    }

    #[test]
    fn basic_scan_with_labels() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "img10.jpg", "x");
        touch(d.path(), "img2.JPG", "x");
        touch(d.path(), "img2.txt", "0 0.5 0.5 0.1 0.1\n");
        touch(d.path(), "IMG10.TXT", "5 0.5 0.5 0.1 0.1\n"); // class 범위 밖
        touch(d.path(), "note.md", "x");
        fs::create_dir(d.path().join("sub")).unwrap();
        touch(&d.path().join("sub"), "deep.jpg", "x");
        let s = scan_folder(d.path(), &test_profile());
        assert!(s.excluded.is_none());
        assert_eq!(s.images, vec!["img2.JPG", "img10.jpg"]);
        assert_eq!(s.label_files, 1);
        assert_eq!(s.label_invalid, 1);
        assert_eq!(s.labels.get("img2.JPG").unwrap(), "img2.txt");
    }

    #[test]
    fn empty_folder_excluded() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "a.txt", "");
        assert_eq!(
            scan_folder(d.path(), &test_profile())
                .excluded
                .unwrap()
                .code,
            "NO_IMAGES"
        );
    }

    #[test]
    fn duplicate_stem_excluded() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "a.jpg", "x");
        touch(d.path(), "A.png", "x");
        assert_eq!(
            scan_folder(d.path(), &test_profile())
                .excluded
                .unwrap()
                .code,
            "DUP_STEM"
        );
    }

    #[test]
    fn classes_stem_excluded() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "Classes.png", "x");
        assert_eq!(
            scan_folder(d.path(), &test_profile())
                .excluded
                .unwrap()
                .code,
            "CLASSES_STEM"
        );
    }

    #[test]
    fn classes_txt_match_and_mismatch() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "a.jpg", "x");
        touch(d.path(), "a.txt", "0 0.5 0.5 0.1 0.1\n");
        touch(d.path(), "classes.txt", "cell\ndent\n");
        let s = scan_folder(d.path(), &test_profile());
        assert!(s.classes_mismatch.is_none());
        assert_eq!(s.label_files, 1);

        touch(d.path(), "classes.txt", "dent\ncell\n");
        let s = scan_folder(d.path(), &test_profile());
        assert!(s.classes_mismatch.is_some());
        assert_eq!(s.label_files, 0);
        assert_eq!(s.label_skipped, 1);
        assert!(s.excluded.is_none());
    }
}
