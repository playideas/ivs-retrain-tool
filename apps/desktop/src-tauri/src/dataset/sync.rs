//! 라벨 txt ↔ DB 캐시 동기화 (설계 8.6)
//! txt가 진실 원천이다. (mtime, size)가 바뀐 파일만 다시 파싱하고, 바뀐 행만 한 트랜잭션으로 갱신한다.

use super::{mtime_ms, mtime_str, stem_of};
use crate::db::repo_images::{self, LabelState};
use crate::error::AppResult;
use crate::paths::DataPaths;
use crate::yolo;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::PathBuf;

struct TxtInfo {
    path: PathBuf,
    mtime_ms: i64,
    size: i64,
    meta: std::fs::Metadata,
}

/// labels\의 txt 목록. classes.txt와 임시 파일(*.tmp)과 txt가 아닌 파일은 뺀다. 키는 소문자 stem.
fn list_label_files(dir: &std::path::Path) -> HashMap<String, TxtInfo> {
    let mut m = HashMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return m;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        if !lower.ends_with(".txt") || lower == yolo::CLASSES_FILE {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        m.insert(
            stem_of(&name).to_lowercase(),
            TxtInfo {
                path: e.path(),
                mtime_ms: mtime_ms(&meta),
                size: meta.len() as i64,
                meta,
            },
        );
    }
    m
}

/// 배치(또는 그 안의 이미지 1개)를 동기화하고, 바뀐 행 수를 돌려준다.
pub fn sync_batch(
    conn: &mut Connection,
    paths: &DataPaths,
    batch_id: i64,
    batch_name: &str,
    num_classes: usize,
    image_id: Option<i64>,
) -> AppResult<usize> {
    let label_dir = paths.batch_dir(batch_name).join("labels");
    let files = list_label_files(&label_dir);
    let rows = repo_images::list_for_sync(conn, batch_id, image_id)?;

    let tx = conn.transaction()?;
    let mut changed = 0;
    for row in &rows {
        match files.get(&stem_of(&row.file_name).to_lowercase()) {
            Some(f) => {
                if row.label_mtime_ms == Some(f.mtime_ms) && row.label_size == Some(f.size) {
                    continue;
                }
                let parsed = std::fs::read_to_string(&f.path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| yolo::parse(&t, num_classes));
                match parsed {
                    Ok(boxes) => repo_images::set_saved(
                        &tx,
                        row.id,
                        &LabelState {
                            box_count: boxes.len() as i64,
                            mtime_ms: f.mtime_ms,
                            size: f.size,
                            updated_at: mtime_str(&f.meta),
                        },
                    )?,
                    Err(e) => {
                        log::warn!("라벨 파싱 실패 {}: {e}", f.path.display());
                        repo_images::set_error(&tx, row.id, &e, f.mtime_ms, f.size)?;
                    }
                }
                changed += 1;
            }
            None => {
                if row.label_saved || row.label_error.is_some() || row.label_mtime_ms.is_some() {
                    repo_images::set_missing(&tx, row.id)?;
                    changed += 1;
                }
            }
        }
    }
    tx.commit()?;
    if changed > 0 {
        log::info!("라벨 동기화 {batch_name}: {changed}건 갱신");
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use crate::dataset::warp::NoWarper;
    use super::*;
    use crate::dataset::create::{create_batches, CreateRequest, CreateRow};
    use crate::db::{open_memory, repo_batches};
    use crate::profile::test_profile;
    use std::fs;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    #[test]
    fn external_delete_and_edit_are_detected() {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        paths.ensure().unwrap();
        let d = src.path().join("A");
        fs::create_dir_all(&d).unwrap();
        // 최소 BMP 헤더(1x1)
        let bmp: Vec<u8> = {
            let mut v = vec![
                0x42, 0x4D, 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0,
                0, 1, 0, 24, 0,
            ];
            v.extend(std::iter::repeat(0).take(28));
            v
        };
        fs::write(d.join("a.bmp"), &bmp).unwrap();
        fs::write(d.join("b.bmp"), &bmp).unwrap();
        fs::write(d.join("a.txt"), "0 0.5 0.5 0.1 0.1\n").unwrap();

        let db = Mutex::new(open_memory());
        let req = CreateRequest {
            pressed_ts: "2026-11-26_181500".into(),
            label_format: Default::default(),
            rows: vec![CreateRow {
                path: d.to_string_lossy().into(),
                site_name: "Bottom".into(),
                memo: "".into(),
                warp_mode: "none".into(),
                warp: None,
            }],
        };
        create_batches(
            &req,
            &test_profile(),
            &paths,
            &db,
            &NoWarper,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let mut conn = db.lock().unwrap();
        let b = repo_batches::list(&conn).unwrap().remove(0);
        assert_eq!(b.saved_count, 1);
        assert_eq!(
            sync_batch(&mut conn, &paths, b.id, &b.name, 2, None).unwrap(),
            0
        );

        let lbl = paths.batch_dir(&b.name).join("labels");
        fs::remove_file(lbl.join("a.txt")).unwrap();
        fs::write(lbl.join("B.TXT"), "").unwrap(); // 대소문자 다른 빈 txt → 0박스 저장됨
        fs::write(lbl.join("b.txt.tmp"), "garbage").unwrap(); // 임시 파일 무시
        assert_eq!(
            sync_batch(&mut conn, &paths, b.id, &b.name, 2, None).unwrap(),
            2
        );
        let imgs = repo_images::list(&conn, b.id).unwrap();
        assert!(!imgs[0].label_saved);
        assert!(imgs[1].label_saved);
        assert_eq!(imgs[1].box_count, 0);

        fs::write(lbl.join("B.TXT"), "9 0.5 0.5 0.1 0.1\n").unwrap(); // 오류
        sync_batch(&mut conn, &paths, b.id, &b.name, 2, None).unwrap();
        let imgs = repo_images::list(&conn, b.id).unwrap();
        assert!(!imgs[1].label_saved);
        assert!(imgs[1].label_error.is_some());
    }
}
