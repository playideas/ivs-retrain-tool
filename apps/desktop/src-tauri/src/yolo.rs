//! YOLO 라벨 포맷 (설계 8.3, labelImg 호환)
//! 한 줄: class_id cx cy w h (0~1 정규화, 소수 6자리)

use serde::{Deserialize, Serialize};

pub const CLASSES_FILE: &str = "classes.txt";

/// 0~1 범위 검사 허용 오차 (다른 도구의 반올림 오차)
const RANGE_TOL: f64 = 1e-3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoloBox {
    pub class_id: usize,
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
}

/// txt 내용을 읽는다.
/// - 빈 줄은 무시한다.
/// - 박스가 이미지 밖으로 나가면 이미지 경계로 자른다. 잘라서 넓이가 0이 되면 그 박스는 버린다.
/// - 값 개수가 틀리거나, 숫자가 아니거나, 박스 중심(cx cy)이 0~1 밖이거나, class id가 범위 밖이면
///   파일 전체를 오류로 처리한다.
pub fn parse(text: &str, num_classes: usize) -> Result<Vec<YoloBox>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let tok: Vec<&str> = t.split_whitespace().collect();
        if tok.len() != 5 {
            return Err(format!("{}번째 줄: 값이 5개가 아닙니다", i + 1));
        }
        let class_id: usize = tok[0]
            .parse()
            .map_err(|_| format!("{}번째 줄: 클래스 번호가 정수가 아닙니다", i + 1))?;
        if class_id >= num_classes {
            return Err(format!(
                "{}번째 줄: 클래스 번호 {class_id}가 범위(0~{})를 벗어났습니다",
                i + 1,
                num_classes - 1
            ));
        }
        let mut v = [0f64; 4];
        for k in 0..4 {
            let x: f64 = tok[k + 1]
                .parse()
                .map_err(|_| format!("{}번째 줄: 좌표가 숫자가 아닙니다", i + 1))?;
            if !x.is_finite() {
                return Err(format!("{}번째 줄: 좌표가 숫자가 아닙니다", i + 1));
            }
            v[k] = x;
        }
        let [cx, cy, w, h] = v;
        // YOLO 값은 이미지 크기로 나눈 0~1이다. 박스 중심이 이미지 밖(0~1 밖)이면 픽셀 좌표 등
        // 다른 형식 txt이므로 잘라서 받지 않고 오류로 본다(2026-12-10 피드백: 다른 형식을 YOLO로 잘못 읽지 않게).
        // 폭·높이가 이미지 밖으로 나가는 것은 아래에서 잘라서 쓴다(8.3).
        let in_range = |x: f64| (-RANGE_TOL..=1.0 + RANGE_TOL).contains(&x);
        if !in_range(cx) || !in_range(cy) {
            return Err(format!(
                "{}번째 줄: 박스 중심이 0~1 범위가 아닙니다 (YOLO 형식이 아닐 수 있습니다)",
                i + 1
            ));
        }
        // 폭·높이가 0 이하이면 잘못 만든 라벨이다. 조용히 버리면 박스 없는 정답이 되어 학습에 섞이므로 오류로 본다.
        if w <= 0.0 || h <= 0.0 {
            return Err(format!("{}번째 줄: 폭·높이가 0 이하입니다", i + 1));
        }
        let x1 = (cx - w / 2.0).clamp(0.0, 1.0);
        let x2 = (cx + w / 2.0).clamp(0.0, 1.0);
        let y1 = (cy - h / 2.0).clamp(0.0, 1.0);
        let y2 = (cy + h / 2.0).clamp(0.0, 1.0);
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        out.push(YoloBox {
            class_id,
            cx: (x1 + x2) / 2.0,
            cy: (y1 + y2) / 2.0,
            w: x2 - x1,
            h: y2 - y1,
        });
    }
    Ok(out)
}

/// labelImg와 같은 형식으로 쓴다.
pub fn format(boxes: &[YoloBox]) -> String {
    let mut s = String::new();
    for b in boxes {
        s.push_str(&format!(
            "{} {:.6} {:.6} {:.6} {:.6}\n",
            b.class_id, b.cx, b.cy, b.w, b.h
        ));
    }
    s
}

pub fn classes_txt(keys: &[String]) -> String {
    let mut s = keys.join("\n");
    s.push('\n');
    s
}

/// classes.txt 줄 목록 (빈 줄·앞뒤 공백 무시)
pub fn parse_classes_txt(text: &str) -> Vec<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format_roundtrip() {
        let t = "0 0.5 0.5 0.2 0.4\n\n1 0.1 0.2 0.05 0.05\n";
        let b = parse(t, 2).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(
            format(&b),
            "0 0.500000 0.500000 0.200000 0.400000\n1 0.100000 0.200000 0.050000 0.050000\n"
        );
    }

    #[test]
    fn clips_out_of_range() {
        let b = parse("0 0.95 0.5 0.2 0.2", 2).unwrap();
        assert!((b[0].cx + b[0].w / 2.0 - 1.0).abs() < 1e-9);
        assert!((b[0].w - 0.15).abs() < 1e-9);
    }

    #[test]
    fn class_out_of_range_is_error() {
        assert!(parse("2 0.5 0.5 0.1 0.1", 2).is_err());
    }

    #[test]
    fn malformed_is_error() {
        assert!(parse("0 0.5 0.5 0.1", 2).is_err());
        assert!(parse("a 0.5 0.5 0.1 0.1", 2).is_err());
        assert!(parse("0 0.5 x 0.1 0.1", 2).is_err());
        assert!(parse("0 0.5 0.5 -0.2 0.2", 2).is_err());
        assert!(parse("0 0.5 0.5 0.2 0", 2).is_err());
        // 픽셀 좌표 등 박스 중심이 0~1 밖
        assert!(parse("0 120 80 40 30", 2).is_err());
        assert!(parse("0 1.2 0.5 0.1 0.1", 2).is_err());
        // 반올림 오차, 이미지 밖으로 나가는 폭은 허용(잘라서 쓴다)
        assert!(parse("0 1.0004 0.5 0.1 0.1", 2).is_ok());
        assert!(parse("0 0.5 0.5 1.4 0.3", 2).is_ok());
    }

    #[test]
    fn empty_file_is_zero_boxes() {
        assert_eq!(parse("", 2).unwrap().len(), 0);
        assert_eq!(parse("\n  \n", 2).unwrap().len(), 0);
    }

    #[test]
    fn classes_txt_parsing() {
        assert_eq!(
            parse_classes_txt("\u{feff}cell\r\n dent \n\n"),
            vec!["cell", "dent"]
        );
    }
}
