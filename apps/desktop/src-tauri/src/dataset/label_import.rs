//! 배치 생성 때 가져오는 라벨 형식 (2026-12-10 피드백: 폴더 라벨이 항상 YOLO라고 가정하지 않는다)
//!
//! 배치 안에서는 항상 YOLO txt로 저장한다(설계 8.3). 다른 형식은 가져올 때 YOLO로 바꾼다.
//!
//! | 형식 | 파일 | 좌표 | 클래스 |
//! |---|---|---|---|
//! | YOLO | 이미지와 같은 이름의 .txt | `class cx cy w h` (0~1 정규화) | 번호 (classes.txt가 있으면 프로파일과 비교) |
//! | Pascal VOC | 이미지와 같은 이름의 .xml | 픽셀 xmin ymin xmax ymax | 이름 |
//! | COCO | 폴더 안의 COCO .json 하나 | 픽셀 [x, y, w, h] | categories 이름 |
//!
//! txt 숫자만으로는 xyxy/xywh, 픽셀/정규화를 가릴 수 없으므로 형식은 사용자가 고른다.
//! VOC·COCO의 클래스 이름은 프로파일 클래스 key 또는 표시 이름과 맞춘다(대소문자·앞뒤 공백 무시).

use crate::profile::Profile;
use crate::yolo::YoloBox;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LabelFormat {
    #[default]
    Yolo,
    Voc,
    Coco,
}

impl LabelFormat {
    pub const ALL: [LabelFormat; 3] = [LabelFormat::Yolo, LabelFormat::Voc, LabelFormat::Coco];

    /// 화면 표시 이름
    pub fn label(self) -> &'static str {
        match self {
            LabelFormat::Yolo => "YOLO (txt)",
            LabelFormat::Voc => "Pascal VOC (xml)",
            LabelFormat::Coco => "COCO (json)",
        }
    }
}

/// 클래스 이름 → 프로파일 class id
pub fn class_id_by_name(profile: &Profile, name: &str) -> Option<usize> {
    let n = name.trim();
    profile
        .classes
        .iter()
        .position(|c| c.key.eq_ignore_ascii_case(n))
        .or_else(|| profile.classes.iter().position(|c| c.label.trim() == n))
}

fn unknown_class(profile: &Profile, name: &str) -> String {
    format!(
        "클래스 '{}'가 프로그램 클래스({})에 없습니다",
        name.trim(),
        profile.class_keys().join(", ")
    )
}

/// 픽셀 xyxy → YOLO. 이미지 밖은 잘라내고, 잘라서 넓이가 0이면 버린다(Ok(None)).
/// 폭·높이가 0 이하이면 잘못 만든 라벨이므로 오류다(yolo::parse와 같은 규칙).
fn pixel_box(class_id: usize, x1: f64, y1: f64, x2: f64, y2: f64, w: f64, h: f64) -> Result<Option<YoloBox>, String> {
    if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
        return Err("좌표가 숫자가 아닙니다".into());
    }
    if x2 <= x1 || y2 <= y1 {
        return Err("박스 폭·높이가 0 이하입니다".into());
    }
    let cx1 = x1.clamp(0.0, w);
    let cx2 = x2.clamp(0.0, w);
    let cy1 = y1.clamp(0.0, h);
    let cy2 = y2.clamp(0.0, h);
    if cx2 <= cx1 || cy2 <= cy1 {
        return Ok(None);
    }
    Ok(Some(YoloBox {
        class_id,
        cx: (cx1 + cx2) / 2.0 / w,
        cy: (cy1 + cy2) / 2.0 / h,
        w: (cx2 - cx1) / w,
        h: (cy2 - cy1) / h,
    }))
}

fn valid_size(w: f64, h: f64) -> Option<(f64, f64)> {
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
}

// ------------------------------------------------------------------ Pascal VOC

/// VOC xml 하나. 크기는 xml의 `<size>`를 쓰고, 없거나 0이면 `image_size`(실제 이미지 크기)를 쓴다.
pub fn parse_voc(
    text: &str,
    profile: &Profile,
    image_size: impl FnOnce() -> Option<(u32, u32)>,
) -> Result<Vec<YoloBox>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("xml을 읽을 수 없습니다 ({e})"))?;
    let root = doc.root_element();
    if !root.has_tag_name("annotation") {
        return Err("Pascal VOC xml이 아닙니다 (<annotation> 없음)".into());
    }
    fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
        n.children().find(|c| c.has_tag_name(tag))
    }
    fn text_of(n: roxmltree::Node<'_, '_>, tag: &str) -> Option<String> {
        child(n, tag).and_then(|c| c.text()).map(|t| t.trim().to_string())
    }
    fn num(n: roxmltree::Node<'_, '_>, tag: &str) -> Result<f64, String> {
        text_of(n, tag)
            .ok_or_else(|| format!("<{tag}>가 없습니다"))?
            .parse::<f64>()
            .map_err(|_| format!("<{tag}> 값이 숫자가 아닙니다"))
    }

    let from_xml = child(root, "size").and_then(|s| valid_size(num(s, "width").ok()?, num(s, "height").ok()?));
    let (w, h) = match from_xml {
        Some(v) => v,
        None => image_size()
            .and_then(|(w, h)| valid_size(w as f64, h as f64))
            .ok_or("이미지 크기를 알 수 없습니다")?,
    };

    let mut out = vec![];
    for obj in root.children().filter(|c| c.has_tag_name("object")) {
        let name = text_of(obj, "name").ok_or("<object>에 <name>이 없습니다")?;
        let class_id = class_id_by_name(profile, &name).ok_or_else(|| unknown_class(profile, &name))?;
        let bb = child(obj, "bndbox").ok_or("<object>에 <bndbox>가 없습니다")?;
        if let Some(b) = pixel_box(class_id, num(bb, "xmin")?, num(bb, "ymin")?, num(bb, "xmax")?, num(bb, "ymax")?, w, h)? {
            out.push(b);
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ COCO

/// COCO 파일에서 이미지 하나에 해당하는 내용
#[derive(Debug, Clone)]
pub struct CocoImage {
    size: Option<(f64, f64)>,
    /// (클래스 이름, [x, y, w, h])
    anns: Vec<(Result<String, i64>, [f64; 4])>,
}

/// COCO json 하나: 파일명(경로를 뗀 소문자) → 이미지
pub type CocoIndex = HashMap<String, CocoImage>;

/// COCO 형식으로 보이는 json인지 (images·annotations 배열이 있음)
pub fn looks_like_coco(v: &Value) -> bool {
    v.get("images").is_some_and(Value::is_array) && v.get("annotations").is_some_and(Value::is_array)
}

pub fn coco_key(file_name: &str) -> String {
    file_name.rsplit(['/', '\\']).next().unwrap_or(file_name).to_lowercase()
}

pub fn parse_coco(v: &Value) -> Result<CocoIndex, String> {
    if !looks_like_coco(v) {
        return Err("COCO json이 아닙니다 (images·annotations 없음)".into());
    }
    let cats: HashMap<i64, String> = v
        .get("categories")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| Some((c.get("id")?.as_i64()?, c.get("name")?.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();

    let mut by_id: HashMap<i64, String> = HashMap::new();
    let mut index = CocoIndex::new();
    for im in v["images"].as_array().into_iter().flatten() {
        let (Some(id), Some(name)) = (im.get("id").and_then(Value::as_i64), im.get("file_name").and_then(Value::as_str)) else {
            continue;
        };
        let size = valid_size(
            im.get("width").and_then(Value::as_f64).unwrap_or(0.0),
            im.get("height").and_then(Value::as_f64).unwrap_or(0.0),
        );
        let key = coco_key(name);
        by_id.insert(id, key.clone());
        index.insert(key, CocoImage { size, anns: vec![] });
    }
    for a in v["annotations"].as_array().into_iter().flatten() {
        let Some(img) = a.get("image_id").and_then(Value::as_i64).and_then(|id| by_id.get(&id)) else {
            continue;
        };
        let cat = a.get("category_id").and_then(Value::as_i64).unwrap_or(-1);
        let bbox: Vec<f64> = a
            .get("bbox")
            .and_then(Value::as_array)
            .map(|b| b.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default();
        let bbox = if bbox.len() == 4 { [bbox[0], bbox[1], bbox[2], bbox[3]] } else { [f64::NAN; 4] };
        let name = cats.get(&cat).cloned().ok_or(cat);
        if let Some(e) = index.get_mut(img) {
            e.anns.push((name, bbox));
        }
    }
    Ok(index)
}

/// COCO 이미지 하나 → YOLO. COCO에 크기가 없으면 `image_size`(실제 이미지 크기)를 쓴다.
pub fn coco_boxes(
    img: &CocoImage,
    profile: &Profile,
    image_size: impl FnOnce() -> Option<(u32, u32)>,
) -> Result<Vec<YoloBox>, String> {
    let (w, h) = match img.size {
        Some(v) => v,
        None => image_size()
            .and_then(|(w, h)| valid_size(w as f64, h as f64))
            .ok_or("이미지 크기를 알 수 없습니다")?,
    };
    let mut out = vec![];
    for (name, [x, y, bw, bh]) in &img.anns {
        let name = name.as_ref().map_err(|id| format!("category_id {id}가 categories에 없습니다"))?;
        let class_id = class_id_by_name(profile, name).ok_or_else(|| unknown_class(profile, name))?;
        if let Some(b) = pixel_box(class_id, *x, *y, x + bw, y + bh, w, h)? {
            out.push(b);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::test_profile;
    use serde_json::json;

    const VOC: &str = r#"<annotation>
  <filename>a.jpg</filename>
  <size><width>200</width><height>100</height><depth>3</depth></size>
  <object><name>dent</name><bndbox><xmin>20</xmin><ymin>10</ymin><xmax>60</xmax><ymax>50</ymax></bndbox></object>
  <object><name> Cell </name><bndbox><xmin>150</xmin><ymin>50</ymin><xmax>250</xmax><ymax>90</ymax></bndbox></object>
</annotation>"#;

    #[test]
    fn voc_converts_pixel_xyxy_and_clips() {
        let b = parse_voc(VOC, &test_profile(), || None).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].class_id, 1);
        assert!((b[0].cx - 0.2).abs() < 1e-9 && (b[0].cy - 0.3).abs() < 1e-9);
        assert!((b[0].w - 0.2).abs() < 1e-9 && (b[0].h - 0.4).abs() < 1e-9);
        // 이미지 밖(250)은 200으로 자른다, 이름은 대소문자·공백 무시
        assert_eq!(b[1].class_id, 0);
        assert!((b[1].w - 0.25).abs() < 1e-9);
    }

    #[test]
    fn voc_uses_image_size_when_missing() {
        let x = r#"<annotation><object><name>cell</name><bndbox><xmin>0</xmin><ymin>0</ymin><xmax>10</xmax><ymax>10</ymax></bndbox></object></annotation>"#;
        assert!(parse_voc(x, &test_profile(), || None).is_err());
        let b = parse_voc(x, &test_profile(), || Some((20, 40))).unwrap();
        assert!((b[0].w - 0.5).abs() < 1e-9 && (b[0].h - 0.25).abs() < 1e-9);
    }

    #[test]
    fn voc_errors() {
        let p = test_profile();
        assert!(parse_voc("not xml", &p, || None).is_err());
        assert!(parse_voc("<root/>", &p, || None).is_err());
        assert!(parse_voc(&VOC.replace(">dent<", ">scratch<"), &p, || None).unwrap_err().contains("scratch"));
        assert!(parse_voc(&VOC.replace("<xmax>60</xmax>", "<xmax>10</xmax>"), &p, || None).is_err());
        // 객체 없는 xml = 박스 0개 (라벨 있음)
        assert_eq!(parse_voc("<annotation><size><width>2</width><height>2</height></size></annotation>", &p, || None).unwrap().len(), 0);
    }

    #[test]
    fn coco_converts_xywh_by_file_name() {
        let v = json!({
            "images": [
                {"id": 1, "file_name": "sub/A.jpg", "width": 200, "height": 100},
                {"id": 2, "file_name": "b.jpg"}
            ],
            "annotations": [
                {"id": 1, "image_id": 1, "category_id": 7, "bbox": [20, 10, 40, 40]},
                {"id": 2, "image_id": 2, "category_id": 9, "bbox": [0, 0, 5, 5]}
            ],
            "categories": [{"id": 7, "name": "dent"}, {"id": 9, "name": "cell"}]
        });
        let p = test_profile();
        let idx = parse_coco(&v).unwrap();
        let b = coco_boxes(&idx["a.jpg"], &p, || None).unwrap();
        assert_eq!(b[0].class_id, 1);
        assert!((b[0].cx - 0.2).abs() < 1e-9 && (b[0].h - 0.4).abs() < 1e-9);
        // 크기 없는 이미지는 실제 크기로
        assert!(coco_boxes(&idx["b.jpg"], &p, || None).is_err());
        assert!((coco_boxes(&idx["b.jpg"], &p, || Some((10, 10))).unwrap()[0].w - 0.5).abs() < 1e-9);
    }

    #[test]
    fn coco_unknown_category_is_error() {
        let v = json!({
            "images": [{"id": 1, "file_name": "a.jpg", "width": 10, "height": 10}],
            "annotations": [{"id": 1, "image_id": 1, "category_id": 3, "bbox": [0, 0, 5, 5]}],
            "categories": [{"id": 3, "name": "scratch"}]
        });
        let idx = parse_coco(&v).unwrap();
        assert!(coco_boxes(&idx["a.jpg"], &test_profile(), || None).unwrap_err().contains("scratch"));
        assert!(!looks_like_coco(&json!({"images": []})));
    }
}
