//! 빌드 스크립트
//! - IVS_TOOL(sorting|cell, 기본 cell)로 profiles/<tool>.json을 골라 OUT_DIR/profile.json으로 넣는다.
//! - 프로파일 스키마를 검증하고, 잘못되면 빌드를 실패시킨다(설계 4장).

use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;

fn fail(msg: &str) -> ! {
    panic!("[프로파일 검증 실패] {msg}");
}

fn main() {
    println!("cargo:rerun-if-env-changed=IVS_TOOL");
    let tool = std::env::var("IVS_TOOL").unwrap_or_else(|_| "cell".to_string());
    if tool != "cell" && tool != "sorting" {
        fail(&format!(
            "IVS_TOOL은 cell 또는 sorting이어야 합니다: {tool}"
        ));
    }

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest.join("..").join("..").join("..");
    let profile_path = repo_root.join("profiles").join(format!("{tool}.json"));
    let conf_path = manifest.join(format!("tauri.{tool}.conf.json"));
    println!("cargo:rerun-if-changed={}", profile_path.display());
    println!("cargo:rerun-if-changed={}", conf_path.display());

    let text = std::fs::read_to_string(&profile_path)
        .unwrap_or_else(|e| fail(&format!("{} 읽기 실패: {e}", profile_path.display())));
    let p: Value = serde_json::from_str(&text).unwrap_or_else(|e| {
        fail(&format!(
            "JSON 파싱 실패(주석 없는 표준 JSON이어야 함): {e}"
        ))
    });

    validate(&p, &tool);

    // tauri.<tool>.conf.json의 identifier와 프로파일 identifier가 같은지 확인
    let conf_text = std::fs::read_to_string(&conf_path)
        .unwrap_or_else(|e| fail(&format!("{} 읽기 실패: {e}", conf_path.display())));
    let conf: Value = serde_json::from_str(&conf_text)
        .unwrap_or_else(|e| fail(&format!("tauri conf 파싱 실패: {e}")));
    if conf["identifier"] != p["identifier"] {
        fail("프로파일 identifier와 tauri conf identifier가 다릅니다");
    }

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("profile.json");
    std::fs::write(&out, &text).unwrap();
    println!("cargo:rustc-env=IVS_TOOL={tool}");

    tauri_build::build();
}

fn validate(p: &Value, tool: &str) {
    if p["tool"].as_str() != Some(tool) {
        fail("tool 값이 파일 이름과 다릅니다");
    }
    for k in ["productName", "identifier"] {
        if p[k].as_str().map(|s| s.is_empty()).unwrap_or(true) {
            fail(&format!("{k}가 없습니다"));
        }
    }
    let exts = p["imageExtensions"]
        .as_array()
        .unwrap_or_else(|| fail("imageExtensions가 없습니다"));
    if exts.is_empty() {
        fail("imageExtensions가 비어 있습니다");
    }

    let classes = p["classes"]
        .as_array()
        .unwrap_or_else(|| fail("classes가 없습니다"));
    if classes.is_empty() {
        fail("classes가 비어 있습니다");
    }
    let mut keys = HashSet::new();
    for c in classes {
        let key = c["key"]
            .as_str()
            .unwrap_or_else(|| fail("class key가 없습니다"));
        if !keys.insert(key.to_string()) {
            fail(&format!("클래스 key 중복: {key}"));
        }
        if c["label"].as_str().is_none() || c["color"].as_str().is_none() {
            fail(&format!("클래스 {key}에 label 또는 color가 없습니다"));
        }
    }

    if !p["frameRules"].is_null() {
        let fr = &p["frameRules"];
        let check = |k: &str| {
            if !keys.contains(k) {
                fail(&format!("frameRules가 없는 클래스를 참조합니다: {k}"));
            }
        };
        for group in fr["exactlyOne"].as_array().into_iter().flatten() {
            for k in group.as_array().into_iter().flatten() {
                check(k.as_str().unwrap_or(""));
            }
        }
        for rule in fr["maxIou"].as_array().into_iter().flatten() {
            for k in rule["classes"].as_array().into_iter().flatten() {
                check(k.as_str().unwrap_or(""));
            }
        }
    }

    // 개소 열: 없으면 true. false면 sites의 첫 값을 모든 배치에 쓴다.
    let site_column = match &p["features"]["siteColumn"] {
        serde_json::Value::Null => true,
        v => v
            .as_bool()
            .unwrap_or_else(|| fail("features.siteColumn은 true/false여야 합니다")),
    };
    if !site_column && p["sites"].as_array().map_or(true, |a| a.is_empty()) {
        fail("siteColumn=false이면 sites에 기본 개소가 하나 있어야 합니다");
    }

    let warp4pt = p["features"]["warp4pt"]
        .as_bool()
        .unwrap_or_else(|| fail("features.warp4pt가 없습니다"));
    if warp4pt {
        let w = &p["warp"];
        if w.is_null() {
            fail("warp4pt=true인데 warp가 없습니다");
        }
        let m = w["fitMargin"]
            .as_f64()
            .unwrap_or_else(|| fail("warp.fitMargin이 없습니다"));
        if !(0.0..0.5).contains(&m) {
            fail("warp.fitMargin은 0 이상 0.5 미만이어야 합니다");
        }
        if w["expand"].as_bool().is_none() {
            fail("warp.expand가 없습니다");
        }
        if w["keepOriginals"].as_bool().is_none() {
            fail("warp.keepOriginals가 없습니다");
        }
        let q = w["jpegQuality"].as_u64().unwrap_or(0);
        if !(1..=100).contains(&q) {
            fail("warp.jpegQuality는 1~100이어야 합니다");
        }
    }
}
