//! 도구 프로파일 (설계 4장)
//! 빌드 시 build.rs가 검증해서 넣은 profiles/<tool>.json을 읽기 전용으로 쓴다.

use serde::{Deserialize, Serialize};

const PROFILE_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/profile.json"));

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub tool: String,
    pub product_name: String,
    pub identifier: String,
    pub image_extensions: Vec<String>,
    pub features: Features,
    #[serde(default)]
    pub warp: Option<WarpConfig>,
    pub classes: Vec<ClassDef>,
    pub sites: Vec<String>,
    pub models: Vec<ModelDef>,
    /// 학습 공통 설정 (입력 크기, 분할, sweep 조합, Fault 블러). worker 학습 모드에 그대로 넘긴다.
    #[serde(default)]
    pub training: Option<serde_json::Value>,
    #[serde(default)]
    pub frame_rules: Option<FrameRules>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Features {
    pub warp4pt: bool,
    /// 개소 열을 보일지. false면 개소를 묻지 않고 `sites[0]`을 쓴다 (소팅머신)
    #[serde(default = "yes")]
    pub site_column: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpConfig {
    /// warp_by_polygon.py `--fit-margin`
    pub fit_margin: f64,
    /// warp_by_polygon.py `--expand`
    pub expand: bool,
    pub keep_originals: bool,
    pub jpeg_quality: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassDef {
    pub key: String,
    pub label: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDef {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub site: Option<String>,
    /// 학습 설정 {pipeline, base, epochs}. 없으면 학습 화면에서 고를 수 없다.
    #[serde(default)]
    pub train: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameRules {
    pub auto_exclude_on_train: bool,
    pub exactly_one: Vec<Vec<String>>,
    pub max_iou: Vec<MaxIou>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaxIou {
    pub classes: Vec<String>,
    pub max: f64,
}

impl Profile {
    /// 빌드 때 넣은 프로파일. build.rs에서 검증했으므로 파싱 실패는 빌드 오류다.
    pub fn embedded() -> Profile {
        serde_json::from_str(PROFILE_JSON).expect("내장 프로파일 파싱 실패")
    }

    /// 확장자가 이미지 확장자인지 (대소문자 무시)
    pub fn is_image_ext(&self, ext: &str) -> bool {
        self.image_extensions
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ext))
    }

    pub fn class_keys(&self) -> Vec<String> {
        self.classes.iter().map(|c| c.key.clone()).collect()
    }

    pub fn num_classes(&self) -> usize {
        self.classes.len()
    }
}

#[cfg(test)]
pub fn test_profile() -> Profile {
    serde_json::from_str(
        r##"{
        "tool": "cell", "productName": "셀찍힘 재학습 도구", "identifier": "com.playidealab.ivs.cell",
        "imageExtensions": ["jpg", "jpeg", "png", "bmp"],
        "features": { "warp4pt": false },
        "classes": [
            { "key": "cell", "label": "셀", "color": "#0A84FF" },
            { "key": "dent", "label": "찍힘", "color": "#FF3B30" }
        ],
        "sites": ["Bottom", "DSF"],
        "models": [],
        "frameRules": { "autoExcludeOnTrain": false, "exactlyOne": [["cell"]], "maxIou": [] }
    }"##,
    )
    .unwrap()
}
