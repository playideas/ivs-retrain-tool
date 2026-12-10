//! 라벨링 탭 command (LB-01, 설계 7.5)

use crate::commands::dataset::BatchDetail;
use crate::dataset::sync::sync_batch;
use crate::db::repo_batches;
use crate::db::repo_images::{self, ImageRow};
use crate::db::repo_meta;
use crate::error::{AppError, AppResult};
use crate::labels::{find_label_file, from_pixel, to_pixel, write_atomic, PixelBox};
use crate::paths::DataPaths;
use crate::profile::Profile;
use crate::state::AppState;
use crate::yolo;
use rusqlite::Connection;
use serde::Serialize;
use tauri::State;

const META_LAST_BATCH: &str = "last_batch_id";
const META_LAST_IMAGE: &str = "last_image_id";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelingSession {
    pub batch: BatchDetail,
    pub images: Vec<ImageRow>,
    pub image_id: i64,
}

/// 라벨링 탭 진입 (7.5 ⑦)
/// - batch_id가 있으면 그 배치(DS-04에서 진입), 없으면 마지막으로 연 배치와 이미지
/// - 열 배치가 없으면 None ("데이터셋에서 배치를 선택하세요")
/// - 배치를 열 때 라벨 동기화(8.6)를 실행한다
#[tauri::command]
pub async fn open_labeling(
    state: State<'_, AppState>,
    batch_id: Option<i64>,
    image_id: Option<i64>,
) -> AppResult<Option<LabelingSession>> {
    state
        .blocking(move |conn, paths, profile| {
            open_session(conn, paths, profile, batch_id, image_id)
        })
        .await
}

fn open_session(
    conn: &mut Connection,
    paths: &DataPaths,
    profile: &Profile,
    batch_id: Option<i64>,
    image_id: Option<i64>,
) -> AppResult<Option<LabelingSession>> {
    let (bid, iid) = match batch_id {
        Some(b) => (b, image_id),
        None => {
            let last = |k| {
                repo_meta::get(conn, k)
                    .ok()
                    .flatten()
                    .and_then(|v| v.parse::<i64>().ok())
            };
            match last(META_LAST_BATCH) {
                Some(b) => (b, last(META_LAST_IMAGE)),
                None => return Ok(None),
            }
        }
    };
    let row = match repo_batches::get(conn, bid) {
        Ok(r) => r,
        Err(_) if batch_id.is_none() => return Ok(None), // 마지막 배치가 사라진 경우
        Err(e) => return Err(e),
    };
    sync_batch(conn, paths, bid, &row.name, profile.num_classes(), None)?;
    let images = repo_images::list(conn, bid)?;
    let Some(first) = images.first() else {
        return Err(AppError::new("EMPTY_BATCH", "배치에 이미지가 없습니다."));
    };
    let image_id = iid
        .filter(|id| images.iter().any(|i| i.id == *id))
        .unwrap_or(first.id);
    repo_meta::set(conn, META_LAST_BATCH, &bid.to_string())?;
    Ok(Some(LabelingSession {
        batch: BatchDetail::new(paths, row),
        images,
        image_id,
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLabels {
    pub image_id: i64,
    pub boxes: Vec<PixelBox>,
    /// txt가 있고 읽을 수 있음 ("저장됨")
    pub saved: bool,
    /// txt가 있지만 읽을 수 없음
    pub error: Option<String>,
    /// 미저장이고 boxes가 전체 추론의 검토 대기 박스임 ("추론됨")
    pub proposed: bool,
}

/// 이미지 1장의 라벨을 읽는다. 열 때마다 그 txt를 다시 확인한다(8.6).
#[tauri::command]
pub async fn load_labels(
    state: State<'_, AppState>,
    batch_id: i64,
    image_id: i64,
) -> AppResult<ImageLabels> {
    state
        .blocking(move |conn, paths, profile| load(conn, paths, profile, batch_id, image_id))
        .await
}

fn load(
    conn: &mut Connection,
    paths: &DataPaths,
    profile: &Profile,
    batch_id: i64,
    image_id: i64,
) -> AppResult<ImageLabels> {
    let batch = repo_batches::get(conn, batch_id)?;
    sync_batch(
        conn,
        paths,
        batch_id,
        &batch.name,
        profile.num_classes(),
        Some(image_id),
    )?;
    let img = repo_images::get(conn, batch_id, image_id)?;
    repo_meta::set(conn, META_LAST_BATCH, &batch_id.to_string())?;
    repo_meta::set(conn, META_LAST_IMAGE, &image_id.to_string())?;

    if let Some(err) = img.label_error {
        return Ok(ImageLabels {
            image_id,
            boxes: vec![],
            saved: false,
            error: Some(err),
            proposed: false,
        });
    }
    let label_dir = paths.batch_dir(&batch.name).join("labels");
    let Some(file) = find_label_file(&label_dir, &img.file_name) else {
        // 미저장: 전체 추론의 검토 대기 박스가 있으면 그것을 연다 (7.5 ⑤)
        let proposal = repo_images::get_proposal(conn, image_id)?;
        let boxes = proposal
            .as_deref()
            .map(parse_proposal)
            .unwrap_or_default();
        return Ok(ImageLabels {
            image_id,
            boxes,
            saved: false,
            error: None,
            proposed: proposal.is_some(),
        });
    };
    let text = std::fs::read_to_string(&file)?;
    match yolo::parse(&text, profile.num_classes()) {
        Ok(boxes) => {
            let (w, h) = (img.width as f64, img.height as f64);
            Ok(ImageLabels {
                image_id,
                boxes: boxes.iter().map(|b| to_pixel(b, w, h)).collect(),
                saved: true,
                error: None,
                proposed: false,
            })
        }
        Err(e) => Ok(ImageLabels {
            image_id,
            boxes: vec![],
            saved: false,
            error: Some(e),
            proposed: false,
        }),
    }
}

/// 검토 대기 박스 JSON → 박스. 깨졌으면 로그만 남기고 빈 목록.
pub fn parse_proposal(json: &str) -> Vec<PixelBox> {
    serde_json::from_str(json).unwrap_or_else(|e| {
        log::warn!("검토 대기 박스 해석 실패: {e}");
        vec![]
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub image_id: i64,
    pub box_count: i64,
}

/// 저장 (7.5 ⑥): txt.tmp → rename → DB 갱신. 박스가 0개여도 빈 txt를 쓰고 "저장됨"이 된다.
#[tauri::command]
pub async fn save_labels(
    state: State<'_, AppState>,
    batch_id: i64,
    image_id: i64,
    boxes: Vec<PixelBox>,
) -> AppResult<SaveResult> {
    state
        .blocking(move |conn, paths, profile| {
            save(conn, paths, profile, batch_id, image_id, &boxes)
        })
        .await
}

fn save(
    conn: &mut Connection,
    paths: &DataPaths,
    profile: &Profile,
    batch_id: i64,
    image_id: i64,
    boxes: &[PixelBox],
) -> AppResult<SaveResult> {
    let n = profile.num_classes();
    if boxes.iter().any(|b| b.class_id >= n) {
        return Err(AppError::new(
            "INVALID_PARAMS",
            "알 수 없는 클래스가 있습니다.",
        ));
    }
    let batch = repo_batches::get(conn, batch_id)?;
    let img = repo_images::get(conn, batch_id, image_id)?;
    let (w, h) = (img.width as f64, img.height as f64);
    let yolo_boxes: Vec<_> = boxes.iter().filter_map(|b| from_pixel(b, w, h)).collect();
    let label_dir = paths.batch_dir(&batch.name).join("labels");
    let st = write_atomic(
        &label_dir,
        &img.file_name,
        &yolo_boxes,
        &profile.class_keys(),
    )
    .map_err(|e| {
        log::error!("라벨 저장 실패 {}/{}: {e}", batch.name, img.file_name);
        AppError::new(
            "SAVE_FAILED",
            format!("라벨을 저장하지 못했습니다. ({})", e.kind()),
        )
    })?;
    repo_images::set_saved(conn, image_id, &st)?;
    Ok(SaveResult {
        image_id,
        box_count: st.box_count,
    })
}

/// 다른 모듈 테스트(전체 추론)에서 쓰는 배치 준비·저장·읽기
#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;
    use crate::dataset::create::{create_batches, CreateRequest, CreateRow};
    use crate::dataset::warp::NoWarper;
    use crate::db::open_memory;
    use crate::profile::test_profile;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    pub struct Env {
        _src: tempfile::TempDir,
        _data: tempfile::TempDir,
        pub paths: DataPaths,
        pub db: Mutex<Connection>,
        pub bid: i64,
    }

    impl Env {
        pub fn images(&self) -> Vec<ImageRow> {
            repo_images::list(&self.db.lock().unwrap(), self.bid).unwrap()
        }
        pub fn image_id(&self, stem: &str) -> i64 {
            let f = format!("{stem}.bmp");
            self.images().into_iter().find(|i| i.file_name == f).unwrap().id
        }
        /// 라벨 txt를 밖에서 망가뜨리고 동기화한다 (label_error)
        pub fn break_label(&self, stem: &str) {
            let mut conn = self.db.lock().unwrap();
            let name = repo_batches::get(&conn, self.bid).unwrap().name;
            let dir = self.paths.batch_dir(&name).join("labels");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{stem}.txt")), "0 0.5 x\n").unwrap();
            sync_batch(&mut conn, &self.paths, self.bid, &name, 2, None).unwrap();
        }
    }

    /// 100x50 BMP 이미지들로 배치 1개 (라벨 없음)
    pub fn bmp_batch(stems: &[&str]) -> Env {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        paths.ensure().unwrap();
        let d = src.path().join("A");
        std::fs::create_dir_all(&d).unwrap();
        let mut bmp = vec![
            0x42, 0x4D, 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 100, 0, 0, 0, 50, 0, 0, 0,
            1, 0, 24, 0,
        ];
        bmp.extend(std::iter::repeat(0).take(28));
        for s in stems {
            std::fs::write(d.join(format!("{s}.bmp")), &bmp).unwrap();
        }
        let db = Mutex::new(open_memory());
        let req = CreateRequest {
            pressed_ts: "2026-12-09_150000".into(),
            label_format: Default::default(),
            rows: vec![CreateRow {
                path: d.to_string_lossy().into(),
                site_name: "Bottom".into(),
                memo: "".into(),
                warp_mode: "none".into(),
                warp: None,
            }],
        };
        create_batches(&req, &test_profile(), &paths, &db, &NoWarper, &AtomicBool::new(false), |_| {})
            .unwrap();
        let bid = repo_batches::list(&db.lock().unwrap()).unwrap()[0].id;
        Env { _src: src, _data: data, paths, db, bid }
    }

    pub fn load_for_test(env: &Env, stem: &str) -> ImageLabels {
        let id = env.image_id(stem);
        load(&mut env.db.lock().unwrap(), &env.paths, &test_profile(), env.bid, id).unwrap()
    }

    pub fn save_for_test(env: &Env, stem: &str, boxes: &[PixelBox]) {
        let id = env.image_id(stem);
        save(&mut env.db.lock().unwrap(), &env.paths, &test_profile(), env.bid, id, boxes).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use crate::dataset::warp::NoWarper;
    use super::*;
    use crate::dataset::create::{create_batches, CreateRequest, CreateRow};
    use crate::db::open_memory;
    use crate::profile::test_profile;
    use std::fs;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    /// 100x50 BMP 헤더 (크기만 읽으면 된다)
    fn bmp() -> Vec<u8> {
        let mut v = vec![
            0x42, 0x4D, 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 100, 0, 0, 0, 50, 0, 0,
            0, 1, 0, 24, 0,
        ];
        v.extend(std::iter::repeat(0).take(28));
        v
    }

    fn close(a: &PixelBox, b: &PixelBox) -> bool {
        a.class_id == b.class_id
            && [(a.x1, b.x1), (a.y1, b.y1), (a.x2, b.x2), (a.y2, b.y2)]
                .iter()
                .all(|(p, q)| (p - q).abs() < 1e-6)
    }

    fn setup() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        DataPaths,
        Connection,
        i64,
    ) {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(data.path());
        paths.ensure().unwrap();
        let d = src.path().join("A");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.bmp"), bmp()).unwrap();
        fs::write(d.join("b.bmp"), bmp()).unwrap();
        fs::write(d.join("b.txt"), "0 0.5 0.5 x 0.1\n").unwrap(); // 읽을 수 없는 txt
        let db = Mutex::new(open_memory());
        let req = CreateRequest {
            pressed_ts: "2026-12-09_150000".into(),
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
        let conn = db.into_inner().unwrap();
        let bid = repo_batches::list(&conn).unwrap()[0].id;
        (src, data, paths, conn, bid)
    }

    #[test]
    fn save_then_load_roundtrip_and_resume() {
        let (_s, _d, paths, mut conn, bid) = setup();
        let p = test_profile();
        let sess = open_session(&mut conn, &paths, &p, None, None).unwrap();
        assert!(sess.is_none(), "처음에는 마지막 배치가 없다");
        let sess = open_session(&mut conn, &paths, &p, Some(bid), None)
            .unwrap()
            .unwrap();
        let a = sess.images[0].id;

        let boxes = vec![
            PixelBox {
                class_id: 0,
                x1: 10.0,
                y1: 5.0,
                x2: 60.0,
                y2: 30.0,
            },
            PixelBox {
                class_id: 1,
                x1: 70.0,
                y1: 20.0,
                x2: 70.0,
                y2: 40.0,
            }, // 넓이 0 → 버림
        ];
        assert_eq!(
            save(&mut conn, &paths, &p, bid, a, &boxes)
                .unwrap()
                .box_count,
            1
        );
        let got = load(&mut conn, &paths, &p, bid, a).unwrap();
        assert!(got.saved && got.error.is_none());
        assert_eq!(got.boxes.len(), 1);
        assert!(close(&got.boxes[0], &boxes[0]));

        // 마지막으로 연 배치·이미지로 다시 들어온다
        let again = open_session(&mut conn, &paths, &p, None, None)
            .unwrap()
            .unwrap();
        assert_eq!(again.image_id, a);
        assert!(again.images[0].label_saved);

        // 0박스 저장 = 빈 txt, 저장됨
        assert_eq!(
            save(&mut conn, &paths, &p, bid, a, &[]).unwrap().box_count,
            0
        );
        let got = load(&mut conn, &paths, &p, bid, a).unwrap();
        assert!(got.saved && got.boxes.is_empty());

        // 알 수 없는 클래스는 거부
        let bad = vec![PixelBox {
            class_id: 9,
            x1: 1.0,
            y1: 1.0,
            x2: 5.0,
            y2: 5.0,
        }];
        assert_eq!(
            save(&mut conn, &paths, &p, bid, a, &bad).unwrap_err().code,
            "INVALID_PARAMS"
        );
    }

    #[test]
    fn broken_txt_is_reported_then_replaced_by_save() {
        let (_s, _d, paths, mut conn, bid) = setup();
        let p = test_profile();
        let sess = open_session(&mut conn, &paths, &p, Some(bid), None)
            .unwrap()
            .unwrap();
        let b = sess.images[1].id;
        let lbl = paths.batch_dir(&sess.batch.row.name).join("labels");
        fs::create_dir_all(&lbl).unwrap();
        fs::write(
            lbl.join("b.txt"),
            "0 0.5 0.5 x 0.1
",
        )
        .unwrap(); // 밖에서 망가뜨린 txt
        let got = load(&mut conn, &paths, &p, bid, b).unwrap();
        assert!(!got.saved && got.error.is_some() && got.boxes.is_empty());

        let boxes = vec![PixelBox {
            class_id: 1,
            x1: 0.0,
            y1: 0.0,
            x2: 50.0,
            y2: 25.0,
        }];
        save(&mut conn, &paths, &p, bid, b, &boxes).unwrap();
        let got = load(&mut conn, &paths, &p, bid, b).unwrap();
        assert!(got.saved && got.error.is_none());
        assert!(close(&got.boxes[0], &boxes[0]));
        assert_eq!(
            fs::read_to_string(lbl.join("b.txt")).unwrap(),
            "1 0.250000 0.250000 0.500000 0.500000\n"
        );
    }
}
