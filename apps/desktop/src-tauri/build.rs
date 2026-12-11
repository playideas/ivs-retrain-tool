//! 빌드 스크립트
//! - IVS_TOOL(sorting|cell, 기본 cell)로 profiles/<tool>.json을 골라 OUT_DIR/profile.json으로 넣는다.
//! - 프로파일 스키마를 검증하고, 잘못되면 빌드를 실패시킨다(설계 4장).
//! - release 빌드는 repo `models/<tool>/`를 OUT_DIR/models.pack으로 묶어 실행 파일에 넣는다
//!   (설치 파일 없이 exe 하나로 배포, 2026-12-10 피드백). 형식은 src/resources.rs 참고.
//!   debug 빌드는 빈 묶음을 넣고 repo 모델 폴더를 직접 읽는다.

use serde_json::Value;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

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

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out_dir.join("profile.json"), &text).unwrap();
    println!("cargo:rustc-env=IVS_TOOL={tool}");

    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    pack_models(&repo_root.join("models").join(&tool), &out_dir.join("models.pack"), release);

    tauri_build::build();
}

/// models.pack: b"IVSPACK1", u64 stamp(FNV-1a, 경로+내용), u32 파일 수,
/// 파일마다 u16 경로 길이, 경로(UTF-8, '/' 구분), u64 크기, 내용. 숫자는 little endian.
/// 빈 묶음(debug)은 파일 수 0.
fn pack_models(src: &Path, out: &Path, release: bool) {
    println!("cargo:rerun-if-changed={}", src.display());
    let mut files: Vec<(String, PathBuf)> = vec![];
    if release {
        if !src.is_dir() {
            panic!(
                "[모델 묶기 실패] {}가 없습니다. 드라이브의 ivs_models zip을 레포 루트에 풀어 두세요 (models/README.md).",
                src.display()
            );
        }
        collect(src, "", &mut files);
        files.sort();
        if files.is_empty() {
            panic!("[모델 묶기 실패] {}가 비어 있습니다.", src.display());
        }
    }
    let mut body: Vec<u8> = vec![];
    let mut stamp: u64 = 0xcbf29ce484222325;
    let mut fnv = |bytes: &[u8]| {
        for b in bytes {
            stamp ^= *b as u64;
            stamp = stamp.wrapping_mul(0x100000001b3);
        }
    };
    for (rel, path) in &files {
        let data = std::fs::read(path).unwrap_or_else(|e| panic!("[모델 묶기 실패] {} ({e})", path.display()));
        fnv(rel.as_bytes());
        fnv(&data);
        body.extend_from_slice(&(rel.len() as u16).to_le_bytes());
        body.extend_from_slice(rel.as_bytes());
        body.extend_from_slice(&(data.len() as u64).to_le_bytes());
        body.extend_from_slice(&data);
    }
    let mut f = std::fs::File::create(out).unwrap();
    f.write_all(b"IVSPACK1").unwrap();
    f.write_all(&stamp.to_le_bytes()).unwrap();
    f.write_all(&(files.len() as u32).to_le_bytes()).unwrap();
    f.write_all(&body).unwrap();
}

fn collect(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue; // .gitkeep 등
        }
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let p = e.path();
        if p.is_dir() {
            collect(&p, &rel, out);
        } else {
            out.push((rel, p));
        }
    }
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

    // 학습 설정 (Phase 2): 모델의 train이 있으면 학습 대상이다. 값은 worker 학습 모드가 그대로 쓴다.
    let mut trainable = false;
    for m in p["models"].as_array().into_iter().flatten() {
        let t = &m["train"];
        if t.is_null() {
            continue;
        }
        trainable = true;
        let key = m["key"].as_str().unwrap_or("?");
        if !matches!(t["pipeline"].as_str(), Some("cell_od" | "cell_fault")) {
            fail(&format!("모델 {key}: train.pipeline은 cell_od | cell_fault여야 합니다"));
        }
        if t["base"].as_str().map_or(true, |b| !b.ends_with(".pt")) {
            fail(&format!("모델 {key}: train.base는 .pt 파일 이름이어야 합니다"));
        }
        if t["epochs"].as_u64().unwrap_or(0) == 0 {
            fail(&format!("모델 {key}: train.epochs는 1 이상이어야 합니다"));
        }
        if t["pipeline"] == "cell_fault" && m["site"].as_str().is_none() {
            fail(&format!("모델 {key}: cell_fault 모델은 site가 있어야 합니다"));
        }
    }
    if trainable {
        let tr = &p["training"];
        if tr["imgsz"].as_u64().unwrap_or(0) == 0 {
            fail("training.imgsz가 없습니다");
        }
        let v = tr["split"]["valid"].as_f64().unwrap_or(-1.0);
        if !(v > 0.0 && v < 1.0) {
            fail("training.split.valid는 0과 1 사이여야 합니다");
        }
        for k in ["batch", "weight_decay"] {
            if tr["sweep"][k].as_array().map_or(true, |a| a.is_empty() || a.iter().any(|x| !x.is_number())) {
                fail(&format!("training.sweep.{k}는 숫자 배열(1개 이상)이어야 합니다"));
            }
        }
    }
}
