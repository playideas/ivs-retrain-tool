//! 가짜 데이터셋(fake_ivs_dataset)으로 배치 생성·동기화 결과를 출력한다. 수동 확인용.
//! 실행: FAKE_IVS=<fake_ivs_dataset 경로> cargo test fake_dataset -- --ignored --nocapture
//! 실제 worker 보정: FAKE_IVS=... WARP_OUT=<빈 폴더> cargo test real_worker_warp -- --ignored --nocapture

use crate::dataset::warp::NoWarper;
use crate::dataset::create::{create_batches, CreateRequest, CreateRow};
use crate::dataset::scan::scan_folder;
use crate::db::{open_memory, repo_batches, repo_images};
use crate::paths::DataPaths;
use crate::profile::Profile;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

fn profile(tool: &str) -> Profile {
    let p =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../../profiles/{tool}.json"));
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
#[ignore]
fn fake_dataset() {
    let Ok(root) = std::env::var("FAKE_IVS") else {
        return;
    };
    let root = PathBuf::from(root);
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("edge_cases"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    dirs.sort();
    for d in dirs {
        let name = d.file_name().unwrap().to_string_lossy().to_string();
        let tool = if name.starts_with("sorting") {
            "sorting"
        } else {
            "cell"
        };
        let prof = profile(tool);
        let s = scan_folder(&d, &prof);
        println!(
            "\n[{name}] ({tool}) 이미지 {} 라벨 {} 오류 {} 무시 {} 불일치 {:?} 제외 {:?}",
            s.image_count,
            s.label_files,
            s.label_invalid,
            s.label_skipped,
            s.classes_mismatch.as_ref().map(|m| &m.folder),
            s.excluded
                .as_ref()
                .map(|e| format!("{}: {}", e.code, e.message))
        );
        if s.excluded.is_some() {
            continue;
        }
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        paths.ensure().unwrap();
        let db = Mutex::new(open_memory());
        let req = CreateRequest {
            pressed_ts: "2026-12-09_160000".into(),
            label_format: Default::default(),
            rows: vec![CreateRow {
                path: d.to_string_lossy().into(),
                site_name: "Bottom".into(),
                memo: "".into(),
                warp_mode: if prof.features.warp4pt {
                    "as_is"
                } else {
                    "none"
                }
                .into(),
                warp: None,
            }],
        };
        let out =
            create_batches(&req, &prof, &paths, &db, &NoWarper, &AtomicBool::new(false), |_| {}).unwrap();
        if !out.failed.is_empty() {
            println!(
                "  생성 실패: {:?}",
                out.failed.iter().map(|f| &f.message).collect::<Vec<_>>()
            );
            continue;
        }
        let conn = db.lock().unwrap();
        let b = repo_batches::list(&conn).unwrap().remove(0);
        for i in repo_images::list(&conn, b.id).unwrap() {
            let st = match (&i.label_error, i.label_saved) {
                (Some(e), _) => format!("오류 ({e})"),
                (None, true) => format!("저장됨 {}박스", i.box_count),
                (None, false) => "미저장".into(),
            };
            println!(
                "  {:>3} {:<32} {}x{} {st}",
                i.sort_index, i.file_name, i.width, i.height
            );
        }
    }
}

/// 수동 시험용 데이터 루트 만들기: 실제 배치 생성 코드로 폴더들을 배치로 넣는다.
/// 실행: SEED_ROOT=<데이터 루트> SEED_FOLDERS="<폴더1>;<폴더2>=<개소>" [IVS_TOOL=sorting] cargo test seed_data_root -- --ignored --nocapture
#[test]
#[ignore]
fn seed_data_root() {
    let (Ok(root), Ok(folders)) = (std::env::var("SEED_ROOT"), std::env::var("SEED_FOLDERS"))
    else {
        return;
    };
    let prof = profile(std::env::var("IVS_TOOL").as_deref().unwrap_or("cell"));
    let paths = DataPaths::at(&root);
    paths.ensure().unwrap();
    let conn = crate::db::open(&paths.db_file()).unwrap();
    crate::db::repo_sites::ensure_builtin(&conn, &prof.sites).unwrap();
    let db = Mutex::new(conn);
    let rows = folders
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|item| {
            // "<폴더>=<개소>" 로 개소를 줄 수 있다. 없으면 첫 개소.
            let (p, site) = item.split_once('=').unwrap_or((item, prof.sites[0].as_str()));
            (p, site.to_string())
        })
        .map(|(p, site)| CreateRow {
            path: p.into(),
            site_name: site,
            memo: "가짜 데이터셋".into(),
            warp_mode: if prof.features.warp4pt { "as_is" } else { "none" }.into(),
            warp: None,
        })
        .collect();
    let ts = chrono::Local::now().format("%Y-%m-%d_%H%M%S").to_string();
    let out = create_batches(
        &CreateRequest {
            pressed_ts: ts,
            label_format: Default::default(),
            rows,
        },
        &prof,
        &paths,
        &db,
        &NoWarper,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    println!(
        "생성 {:?} 실패 {:?}",
        out.created,
        out.failed.iter().map(|f| &f.message).collect::<Vec<_>>()
    );
}

/// 실제 worker(.venv)로 sorting 카메라 폴더 4개를 보정 배치로 만든다.
/// 점은 반시계 순서로 넘겨 찍는 순서와 무관한지 본다. 끝으로 취소가 흔적 없이 끝나는지 확인한다.
#[test]
#[ignore]
fn real_worker_warp() {
    use crate::dataset::warp::{WarpSpec, WorkerWarper};
    use crate::worker::{Launch, WorkerManager};
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    let (Ok(root), Ok(out)) = (std::env::var("FAKE_IVS"), std::env::var("WARP_OUT")) else {
        return;
    };
    let root = PathBuf::from(root);
    let corners: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("_meta/raw_unwarped_corners.json")).unwrap()).unwrap();
    let prof = profile("sorting");
    let worker = Arc::new(WorkerManager::new(Launch::resolve(None), std::env::temp_dir()));
    worker.start();
    assert_eq!(worker.status().state, "ready", "{:?}", worker.status().reason);
    let warper = WorkerWarper(worker.clone());

    let mut folders: Vec<String> = corners.as_object().unwrap().keys().cloned().collect();
    folders.sort();
    let rows: Vec<CreateRow> = folders
        .iter()
        .map(|f| {
            let c = &corners[f];
            let rep = c["representative_image"].as_str().unwrap().to_string();
            let pts: [[f64; 2]; 4] =
                serde_json::from_value(c["frames"][&rep]["click_points_counterclockwise"].clone()).unwrap();
            CreateRow {
                path: root.join("sorting").join(f).to_string_lossy().into(),
                site_name: prof.sites[0].clone(),
                memo: f.clone(),
                warp_mode: "applied".into(),
                warp: Some(WarpSpec { reference: rep, points: pts }),
            }
        })
        .collect();
    let paths = DataPaths::at(&out);
    paths.ensure().unwrap();
    let db = Mutex::new(open_memory());
    let t0 = std::time::Instant::now();
    let mut events = 0;
    let res = create_batches(
        &CreateRequest { pressed_ts: "2026-12-09_170000".into(), rows: rows.clone(), label_format: Default::default() },
        &prof,
        &paths,
        &db,
        &warper,
        &AtomicBool::new(false),
        |_| events += 1,
    )
    .unwrap();
    println!("생성 {:?} 실패 {:?} 진행 이벤트 {events}회 {:?}", res.created, res.failed, t0.elapsed());
    assert_eq!(res.created.len(), folders.len());
    for (name, f) in res.created.iter().zip(&folders) {
        println!("MAP {name} {f}");
    }

    // 취소: 5장째에서 취소 → 배치·원본 보관 폴더 모두 남지 않아야 한다
    let before_b = std::fs::read_dir(paths.batches()).unwrap().count();
    let before_o = std::fs::read_dir(paths.originals()).unwrap().count();
    let cancel = AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let mut t_cancel = None;
    let mut max_done = 0;
    let res = create_batches(
        &CreateRequest { pressed_ts: "2026-12-09_180000".into(), rows: rows[..1].to_vec(), label_format: Default::default() },
        &prof,
        &paths,
        &db,
        &warper,
        &cancel,
        |p| {
            max_done = max_done.max(p.done);
            if p.done == 5 && t_cancel.is_none() {
                t_cancel = Some(std::time::Instant::now());
                cancel.store(true, Ordering::SeqCst);
            }
        },
    )
    .unwrap();
    println!("취소 결과 cancelled={} 마지막 진행 {max_done}/40 취소 후 {:?} (전체 {:?})", res.cancelled, t_cancel.map(|t| t.elapsed()), t0.elapsed());
    assert!(res.cancelled);
    assert!(max_done < 40, "worker가 끝까지 돌았음");
    assert!(t_cancel.unwrap().elapsed() < std::time::Duration::from_millis(300), "취소가 늦음");
    assert_eq!(std::fs::read_dir(paths.batches()).unwrap().count(), before_b);
    assert_eq!(std::fs::read_dir(paths.originals()).unwrap().count(), before_o);
    worker.shutdown();
}

/// 실제 worker·실제 초도 모델로 전체 추론 2단계(검출 → 기준 박스로 Fault/셀 OD)를 돌려 본다.
/// 실행: FAKE_IVS=<fake_ivs_dataset 경로> cargo test real_worker_infer_batch -- --ignored --nocapture
#[test]
#[ignore]
fn real_worker_infer_batch() {
    use crate::commands::infer_batch::{infer_batch, Inferer};
    use crate::error::AppResult;
    use crate::worker::{Launch, WorkerManager, TIMEOUT_INFER, TIMEOUT_LOAD};
    use serde_json::{json, Value};
    use std::sync::Arc;
    let Ok(root) = std::env::var("FAKE_IVS") else {
        return;
    };
    let root = PathBuf::from(root);
    let models = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../models");
    let worker = Arc::new(WorkerManager::new(Launch::resolve(None), std::env::temp_dir()));
    worker.start();
    assert_eq!(worker.status().state, "ready", "{:?}", worker.status().reason);

    struct W(Arc<WorkerManager>);
    impl Inferer for W {
        fn infer(&self, image: &std::path::Path, context: Vec<Value>) -> AppResult<Value> {
            self.0.request(
                "model.infer",
                json!({ "image_path": image.to_string_lossy(), "context": { "boxes": context } }),
                TIMEOUT_INFER,
            )
        }
    }
    let load = |tool: &str, prefix: &str| {
        let dir = std::fs::read_dir(models.join(tool))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
            .unwrap_or_else(|| panic!("모델 없음: {prefix}"));
        let v = worker
            .request("model.load", json!({ "model_dir": dir.to_string_lossy() }), TIMEOUT_LOAD)
            .unwrap();
        assert_eq!(v["can_infer"], true, "{v}");
    };
    // 정답 개수 (manifest)
    let manifest = std::fs::read_to_string(root.join("_meta/manifest.csv")).unwrap();
    let truth = |folder: &str, cols: &[usize]| -> std::collections::HashMap<String, (usize, String)> {
        manifest
            .lines()
            .skip(1)
            .map(|l| l.split(',').collect::<Vec<_>>())
            .filter(|c| c[0] == folder)
            .map(|c| {
                let n = cols.iter().map(|&i| c[i].parse::<usize>().unwrap_or(0)).sum();
                (c[1].to_string(), (n, c[7].to_string()))
            })
            .collect()
    };

    for (tool, folder, site, first, second, cls, cols) in [
        ("cell", "CL_unlabeled", "Cathode Cup Lower", "cell_cellkfd", "cell_fault_cathodecuplower", 1usize, vec![6usize]),
        ("sorting", "M1_unlabeled", "SortingMachine", "sorting_kfd", "sorting_cellod", 3usize, vec![9usize, 10]),
    ] {
        let prof = profile(tool);
        let out = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(out.path());
        paths.ensure().unwrap();
        let db = Mutex::new(open_memory());
        crate::db::repo_sites::ensure_builtin(&db.lock().unwrap(), &prof.sites).unwrap();
        let req = CreateRequest {
            pressed_ts: "2026-12-09_170000".into(),
            label_format: Default::default(),
            rows: vec![CreateRow {
                path: root.join(tool).join(folder).to_string_lossy().into(),
                site_name: site.into(),
                memo: "".into(),
                warp_mode: if prof.features.warp4pt { "as_is" } else { "none" }.into(),
                warp: None,
            }],
        };
        create_batches(&req, &prof, &paths, &db, &NoWarper, &AtomicBool::new(false), |_| {}).unwrap();
        let bid = repo_batches::list(&db.lock().unwrap()).unwrap()[0].id;

        let w = W(worker.clone());
        let t0 = std::time::Instant::now();
        load(tool, first);
        let o1 = infer_batch(&db, &paths, &prof, bid, None, &w, &AtomicBool::new(false), |_, _| {}).unwrap();
        load(tool, second);
        let o2 = infer_batch(&db, &paths, &prof, bid, None, &w, &AtomicBool::new(false), |_, _| {}).unwrap();
        println!(
            "[{tool}/{folder}] {:.1}s\n  1단계 {first}: {}/{} 박스 {} 없음 {} 건너뜀 {}\n  2단계 {second}: {}/{} 박스 {} 없음 {} 건너뜀 {}",
            t0.elapsed().as_secs_f64(),
            o1.done, o1.total, o1.box_count, o1.empty, o1.skipped.len(),
            o2.done, o2.total, o2.box_count, o2.empty, o2.skipped.len(),
        );
        for s in o2.skipped.iter().take(3) {
            println!("    건너뜀 {}: {}", s.file_name, s.message);
        }
        // 2단계 결과 개수가 정답과 같은 이미지 비율
        let t = truth(&format!("{tool}/{folder}"), &cols);
        let rows = repo_images::list(&db.lock().unwrap(), bid).unwrap();
        assert!(rows.iter().all(|r| !r.label_saved));
        let (mut same, mut n) = (0, 0);
        for r in &rows {
            let json = repo_images::get_proposal(&db.lock().unwrap(), r.id).unwrap();
            let boxes = json.as_deref().map(crate::commands::labeling::parse_proposal).unwrap_or_default();
            let got = boxes.iter().filter(|b| if tool == "cell" { b.class_id == cls } else { b.class_id == 3 || b.class_id == 4 }).count();
            if let Some((want, frame)) = t.get(&r.file_name) {
                n += 1;
                if got == *want {
                    same += 1;
                } else if n - same <= 3 {
                    println!("    {} 정답 {want} 추론 {got} {frame}", r.file_name);
                }
            }
        }
        println!("  정답 개수와 같은 이미지 {same}/{n}");
        assert_eq!(o1.total, rows.len());
    }
    worker.shutdown();
}
