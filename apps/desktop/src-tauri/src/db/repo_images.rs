use rusqlite::{params, Connection, Row};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRow {
    pub id: i64,
    pub file_name: String,
    pub sort_index: i64,
    pub width: i64,
    pub height: i64,
    pub label_saved: bool,
    pub box_count: i64,
    pub label_error: Option<String>,
    /// 전체 추론 결과가 검토 대기 중 ("추론됨"). 미저장 이미지에만 있다.
    pub proposed: bool,
}

fn map(r: &Row) -> rusqlite::Result<ImageRow> {
    Ok(ImageRow {
        id: r.get(0)?,
        file_name: r.get(1)?,
        sort_index: r.get(2)?,
        width: r.get(3)?,
        height: r.get(4)?,
        label_saved: r.get::<_, i64>(5)? != 0,
        box_count: r.get(6)?,
        label_error: r.get(7)?,
        proposed: r.get::<_, i64>(8)? != 0,
    })
}

pub fn list(conn: &Connection, batch_id: i64) -> rusqlite::Result<Vec<ImageRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, file_name, sort_index, width, height, label_saved, box_count, label_error,
                (label_saved = 0 AND proposal IS NOT NULL)
         FROM images WHERE batch_id = ?1 ORDER BY sort_index",
    )?;
    let v = stmt
        .query_map(params![batch_id], map)?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

pub fn get(conn: &Connection, batch_id: i64, image_id: i64) -> crate::error::AppResult<ImageRow> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT id, file_name, sort_index, width, height, label_saved, box_count, label_error,
                (label_saved = 0 AND proposal IS NOT NULL)
         FROM images WHERE batch_id = ?1 AND id = ?2",
        params![batch_id, image_id],
        map,
    )
    .optional()?
    .ok_or_else(|| crate::error::AppError::new("NOT_FOUND", "이미지를 찾을 수 없습니다."))
}

pub struct NewImage<'a> {
    pub file_name: &'a str,
    pub source_file_name: &'a str,
    pub sort_index: i64,
    pub width: i64,
    pub height: i64,
    pub label: Option<LabelState>,
}

/// txt와 동기화된 라벨 상태
#[derive(Debug, Clone)]
pub struct LabelState {
    pub box_count: i64,
    pub mtime_ms: i64,
    pub size: i64,
    pub updated_at: String,
}

pub fn insert(conn: &Connection, batch_id: i64, img: &NewImage) -> rusqlite::Result<()> {
    let (saved, count, mtime, size, updated) = match &img.label {
        Some(l) => (
            1,
            l.box_count,
            Some(l.mtime_ms),
            Some(l.size),
            Some(l.updated_at.clone()),
        ),
        None => (0, 0, None, None, None),
    };
    conn.execute(
        "INSERT INTO images(batch_id, file_name, source_file_name, sort_index, width, height,
                            label_saved, box_count, label_updated_at, label_mtime_ms, label_size)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            batch_id,
            img.file_name,
            img.source_file_name,
            img.sort_index,
            img.width,
            img.height,
            saved,
            count,
            updated,
            mtime,
            size
        ],
    )?;
    Ok(())
}

/// 동기화용으로 필요한 열
pub struct SyncRow {
    pub id: i64,
    pub file_name: String,
    pub label_saved: bool,
    pub label_mtime_ms: Option<i64>,
    pub label_size: Option<i64>,
    pub label_error: Option<String>,
}

pub fn list_for_sync(
    conn: &Connection,
    batch_id: i64,
    image_id: Option<i64>,
) -> rusqlite::Result<Vec<SyncRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, file_name, label_saved, label_mtime_ms, label_size, label_error
         FROM images WHERE batch_id = ?1 AND (?2 IS NULL OR id = ?2)",
    )?;
    let v = stmt
        .query_map(params![batch_id, image_id], |r| {
            Ok(SyncRow {
                id: r.get(0)?,
                file_name: r.get(1)?,
                label_saved: r.get::<_, i64>(2)? != 0,
                label_mtime_ms: r.get(3)?,
                label_size: r.get(4)?,
                label_error: r.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

pub fn set_saved(conn: &Connection, id: i64, l: &LabelState) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE images SET label_saved = 1, box_count = ?2, label_updated_at = ?3, label_mtime_ms = ?4,
                label_size = ?5, label_error = NULL, proposal = NULL WHERE id = ?1",
        params![id, l.box_count, l.updated_at, l.mtime_ms, l.size],
    )?;
    Ok(())
}

pub fn set_error(
    conn: &Connection,
    id: i64,
    error: &str,
    mtime_ms: i64,
    size: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE images SET label_saved = 0, box_count = 0, label_mtime_ms = ?2, label_size = ?3, label_error = ?4
         WHERE id = ?1",
        params![id, mtime_ms, size, error],
    )?;
    Ok(())
}

pub fn set_missing(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE images SET label_saved = 0, box_count = 0, label_mtime_ms = NULL, label_size = NULL,
                label_error = NULL, label_updated_at = NULL WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

/// 전체 추론 대상: 미저장이고 라벨 파일 오류가 없는 이미지 (탐색기 순서)
pub struct InferTarget {
    pub id: i64,
    pub file_name: String,
    pub width: i64,
    pub height: i64,
    pub proposal: Option<String>,
}

pub fn list_infer_targets(conn: &Connection, batch_id: i64) -> rusqlite::Result<Vec<InferTarget>> {
    let mut stmt = conn.prepare(
        "SELECT id, file_name, width, height, proposal FROM images
         WHERE batch_id = ?1 AND label_saved = 0 AND label_error IS NULL ORDER BY sort_index",
    )?;
    let v = stmt
        .query_map(params![batch_id], |r| {
            Ok(InferTarget {
                id: r.get(0)?,
                file_name: r.get(1)?,
                width: r.get(2)?,
                height: r.get(3)?,
                proposal: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

/// 검토 대기 박스(JSON, 이미지 픽셀 좌표 PixelBox 배열). 저장된 이미지에는 쓰지 않는다.
pub fn get_proposal(conn: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT proposal FROM images WHERE id = ?1 AND label_saved = 0",
        params![id],
        |r| r.get(0),
    )
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        e => Err(e),
    })
}

pub fn set_proposal(conn: &Connection, id: i64, json: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE images SET proposal = ?2 WHERE id = ?1 AND label_saved = 0",
        params![id, json],
    )?;
    Ok(())
}
