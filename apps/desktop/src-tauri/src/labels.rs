//! 라벨 파일 읽기·저장 (설계 7.5 ⑥, 8.3)
//! 화면은 이미지 픽셀 좌표(float)로 다루고, 파일은 YOLO 정규화 좌표로 쓴다.

use crate::dataset::{mtime_ms, stem_of};
use crate::db::repo_images::LabelState;
use crate::yolo::{self, YoloBox};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PixelBox {
    pub class_id: usize,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

pub fn to_pixel(b: &YoloBox, w: f64, h: f64) -> PixelBox {
    PixelBox {
        class_id: b.class_id,
        x1: (b.cx - b.w / 2.0) * w,
        y1: (b.cy - b.h / 2.0) * h,
        x2: (b.cx + b.w / 2.0) * w,
        y2: (b.cy + b.h / 2.0) * h,
    }
}

/// 이미지 경계로 자르고 정규화한다. 넓이가 0이면 None.
pub fn from_pixel(p: &PixelBox, w: f64, h: f64) -> Option<YoloBox> {
    let x1 = p.x1.min(p.x2).clamp(0.0, w);
    let x2 = p.x1.max(p.x2).clamp(0.0, w);
    let y1 = p.y1.min(p.y2).clamp(0.0, h);
    let y2 = p.y1.max(p.y2).clamp(0.0, h);
    if !(x1.is_finite() && x2.is_finite() && y1.is_finite() && y2.is_finite())
        || x2 <= x1
        || y2 <= y1
    {
        return None;
    }
    Some(YoloBox {
        class_id: p.class_id,
        cx: (x1 + x2) / 2.0 / w,
        cy: (y1 + y2) / 2.0 / h,
        w: (x2 - x1) / w,
        h: (y2 - y1) / h,
    })
}

/// labels\ 안에서 이미지 stem에 맞는 txt를 찾는다(대소문자 무시).
pub fn find_label_file(label_dir: &Path, image_file: &str) -> Option<PathBuf> {
    let stem = stem_of(image_file);
    let exact = label_dir.join(format!("{stem}.txt"));
    if exact.is_file() {
        return Some(exact);
    }
    let want = format!("{}.txt", stem.to_lowercase());
    std::fs::read_dir(label_dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().to_lowercase() == want)
        .map(|e| e.path())
}

/// txt.tmp에 쓰고 원자적으로 rename한다. 저장한 파일의 상태를 돌려준다.
pub fn write_atomic(
    label_dir: &Path,
    image_file: &str,
    boxes: &[YoloBox],
    class_keys: &[String],
) -> std::io::Result<LabelState> {
    std::fs::create_dir_all(label_dir)?;
    let classes = label_dir.join(yolo::CLASSES_FILE);
    if !classes.exists() {
        std::fs::write(&classes, yolo::classes_txt(class_keys))?;
    }
    let target = find_label_file(label_dir, image_file)
        .unwrap_or_else(|| label_dir.join(format!("{}.txt", stem_of(image_file))));
    let tmp = target.with_extension("txt.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(yolo::format(boxes).as_bytes())?;
        f.sync_all()?;
    }
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let meta = std::fs::metadata(&target)?;
    Ok(LabelState {
        box_count: boxes.len() as i64,
        mtime_ms: mtime_ms(&meta),
        size: meta.len() as i64,
        updated_at: crate::db::now_str(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_roundtrip() {
        let p = PixelBox {
            class_id: 1,
            x1: 10.0,
            y1: 20.0,
            x2: 110.0,
            y2: 70.0,
        };
        let y = from_pixel(&p, 200.0, 100.0).unwrap();
        assert_eq!(
            yolo::format(&[y.clone()]),
            "1 0.300000 0.450000 0.500000 0.500000\n"
        );
        let back = to_pixel(&y, 200.0, 100.0);
        assert!((back.x1 - 10.0).abs() < 1e-9 && (back.y2 - 70.0).abs() < 1e-9);
    }

    #[test]
    fn clamps_and_drops() {
        let p = PixelBox {
            class_id: 0,
            x1: -10.0,
            y1: -10.0,
            x2: 50.0,
            y2: 50.0,
        };
        let y = from_pixel(&p, 100.0, 100.0).unwrap();
        assert!((y.w - 0.5).abs() < 1e-9);
        assert!(from_pixel(
            &PixelBox {
                class_id: 0,
                x1: 150.0,
                y1: 0.0,
                x2: 200.0,
                y2: 10.0
            },
            100.0,
            100.0
        )
        .is_none());
    }

    #[test]
    fn atomic_write_replaces_without_duplicates() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("IMG1.TXT"), "old").unwrap();
        let keys = vec!["cell".to_string(), "dent".to_string()];
        let st = write_atomic(d.path(), "img1.png", &[], &keys).unwrap();
        assert_eq!(st.box_count, 0);
        assert_eq!(st.size, 0);
        let names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        let labels: Vec<_> = names
            .iter()
            .filter(|n| n.to_lowercase() != "classes.txt")
            .collect();
        assert_eq!(labels.len(), 1, "{names:?}");
        assert_eq!(labels[0].to_lowercase(), "img1.txt");
        assert!(names.contains(&"classes.txt".to_string()));
        assert!(!names.iter().any(|n| n.ends_with(".tmp")));
    }
}
