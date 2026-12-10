//! 배치 생성 전 폴더 검사 (설계 7.2 폴더 선택)
//! 라벨은 사용자가 고른 형식(YOLO · Pascal VOC · COCO)으로만 읽는다. label_import.rs 참고.

use super::label_import::{self, LabelFormat};
use super::{ext_of, stem_of};
use crate::profile::Profile;
use crate::sort::sort_explorer;
use crate::yolo::{self, YoloBox};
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
    /// 고른 형식이 아닌 라벨 파일이 있으면 그 형식 이름 (형식을 잘못 골랐을 수 있다)
    pub other_label_formats: Vec<String>,
    /// 폴더의 라벨을 통째로 가져오지 못한 이유 (COCO json이 여러 개 등)
    pub label_error: Option<String>,
    pub excluded: Option<Exclusion>,
    /// 탐색기 이름순 첫 이미지 전체 경로 (DS-03 대표 이미지)
    pub first_image: Option<String>,
    /// 탐색기 이름순 이미지 파일명
    #[serde(skip)]
    pub images: Vec<String>,
    /// 이미지 파일명 → 가져올 박스 (YOLO로 바꾼 값)
    #[serde(skip)]
    pub labels: HashMap<String, Vec<YoloBox>>,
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
            other_label_formats: vec![],
            label_error: None,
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

/// 라벨을 YOLO로 보고 검사한다 (이미지 목록만 필요할 때도 쓴다)
pub fn scan_folder(path: &Path, profile: &Profile) -> FolderScan {
    scan_folder_as(path, profile, LabelFormat::Yolo)
}

pub fn scan_folder_as(path: &Path, profile: &Profile, format: LabelFormat) -> FolderScan {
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
    let mut xmls: HashMap<String, String> = HashMap::new(); // 소문자 stem → xml 파일명
    let mut jsons: Vec<String> = vec![];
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
        } else if ext.eq_ignore_ascii_case("xml") {
            xmls.insert(stem_of(&name).to_lowercase(), name);
        } else if ext.eq_ignore_ascii_case("json") {
            jsons.push(name);
        }
    }
    sort_explorer(&mut jsons);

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

    // 고른 형식이 아닌 라벨 파일 (안내용)
    let has_pair = |m: &HashMap<String, String>| images.iter().any(|i| m.contains_key(&stem_of(i).to_lowercase()));
    scan.other_label_formats = LabelFormat::ALL
        .into_iter()
        .filter(|f| *f != format)
        .filter(|f| match f {
            LabelFormat::Yolo => has_pair(&txts),
            LabelFormat::Voc => has_pair(&xmls),
            LabelFormat::Coco => !jsons.is_empty(),
        })
        .map(|f| f.label().to_string())
        .collect();

    let image_size = |img: &str| imagesize::size(path.join(img)).ok().map(|s| (s.width as u32, s.height as u32));
    let add = |scan: &mut FolderScan, img: &str, src: &str, r: Result<Vec<YoloBox>, String>| match r {
        Ok(boxes) => {
            scan.label_files += 1;
            scan.labels.insert(img.to_string(), boxes);
        }
        Err(e) => {
            log::info!("라벨 형식 오류 {} ({img}): {e}", path.join(src).display());
            scan.label_invalid += 1;
        }
    };
    let read = |name: &str| std::fs::read_to_string(path.join(name)).map_err(|e| e.to_string());

    match format {
        LabelFormat::Yolo => {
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
                let r = read(txt).and_then(|t| yolo::parse(&t, profile.num_classes()));
                add(&mut scan, img, txt, r);
            }
        }
        LabelFormat::Voc => {
            for img in &images {
                let Some(xml) = xmls.get(&stem_of(img).to_lowercase()) else {
                    continue;
                };
                let r = read(xml).and_then(|t| label_import::parse_voc(&t, profile, || image_size(img)));
                add(&mut scan, img, xml, r);
            }
        }
        LabelFormat::Coco => {
            let mut found: Vec<(String, label_import::CocoIndex)> = vec![];
            let mut broken: Vec<String> = vec![];
            for j in &jsons {
                let v = read(j).and_then(|t| {
                    serde_json::from_str::<serde_json::Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).map_err(|e| e.to_string())
                });
                match v {
                    Ok(v) if label_import::looks_like_coco(&v) => match label_import::parse_coco(&v) {
                        Ok(idx) => found.push((j.clone(), idx)),
                        Err(e) => broken.push(format!("{j} ({e})")),
                    },
                    Ok(_) => {} // COCO가 아닌 json은 무시한다
                    Err(e) => broken.push(format!("{j} ({e})")),
                }
            }
            match found.len() {
                0 if !broken.is_empty() => {
                    scan.label_error = Some(format!("COCO json을 읽을 수 없습니다: {}", broken.join(", ")));
                }
                0 => {}
                1 => {
                    let (name, idx) = &found[0];
                    for img in &images {
                        if let Some(ci) = idx.get(&label_import::coco_key(img)) {
                            let r = label_import::coco_boxes(ci, profile, || image_size(img));
                            add(&mut scan, img, name, r);
                        }
                    }
                }
                _ => {
                    let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
                    scan.label_error = Some(format!(
                        "COCO json 파일이 여러 개라 라벨을 가져오지 않습니다: {}. 하나만 남겨 주세요.",
                        names.join(", ")
                    ));
                }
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
        assert_eq!(s.labels.get("img2.JPG").unwrap().len(), 1);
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

    #[test]
    fn yolo_pixel_coordinates_are_invalid() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "a.jpg", "x");
        touch(d.path(), "a.txt", "0 120 80 40 30\n"); // 픽셀 좌표 txt를 YOLO로 고른 경우
        let s = scan_folder(d.path(), &test_profile());
        assert_eq!(s.label_files, 0);
        assert_eq!(s.label_invalid, 1);
    }

    const VOC_A: &str = "<annotation><size><width>100</width><height>100</height></size>\
        <object><name>dent</name><bndbox><xmin>10</xmin><ymin>10</ymin><xmax>30</xmax><ymax>50</ymax></bndbox></object></annotation>";

    #[test]
    fn voc_folder() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "a.jpg", "x");
        touch(d.path(), "b.jpg", "x");
        touch(d.path(), "A.xml", VOC_A);
        touch(d.path(), "b.xml", &VOC_A.replace(">dent<", ">scratch<"));
        let s = scan_folder_as(d.path(), &test_profile(), LabelFormat::Voc);
        assert_eq!(s.label_files, 1);
        assert_eq!(s.label_invalid, 1);
        let b = &s.labels["a.jpg"][0];
        assert_eq!(b.class_id, 1);
        assert!((b.cx - 0.2).abs() < 1e-9 && (b.h - 0.4).abs() < 1e-9);

        // YOLO로 고르면 라벨 없음 + 다른 형식이 있다고 알려 준다
        let s = scan_folder(d.path(), &test_profile());
        assert_eq!(s.label_files, 0);
        assert_eq!(s.other_label_formats, vec!["Pascal VOC (xml)"]);
    }

    #[test]
    fn coco_folder() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "a.jpg", "x");
        touch(d.path(), "b.jpg", "x");
        touch(d.path(), "c.jpg", "x");
        touch(d.path(), "settings.json", "{\"x\": 1}"); // COCO가 아닌 json은 무시
        let coco = r#"{"images":[{"id":1,"file_name":"a.jpg","width":100,"height":50},{"id":2,"file_name":"B.JPG","width":100,"height":50}],
            "annotations":[{"id":1,"image_id":1,"category_id":1,"bbox":[0,0,50,25]}],
            "categories":[{"id":1,"name":"cell"}]}"#;
        touch(d.path(), "instances.json", coco);
        let s = scan_folder_as(d.path(), &test_profile(), LabelFormat::Coco);
        assert!(s.label_error.is_none());
        assert_eq!(s.label_files, 2); // b.jpg는 박스 0개 라벨, c.jpg는 라벨 없음
        assert_eq!(s.labels["a.jpg"].len(), 1);
        assert_eq!(s.labels["b.jpg"].len(), 0);
        assert!(!s.labels.contains_key("c.jpg"));

        touch(d.path(), "instances2.json", coco);
        let s = scan_folder_as(d.path(), &test_profile(), LabelFormat::Coco);
        assert_eq!(s.label_files, 0);
        assert!(s.label_error.unwrap().contains("여러 개"));
    }
}
