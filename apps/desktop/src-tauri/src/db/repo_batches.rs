use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRow {
    pub id: i64,
    pub name: String,
    pub source_folder_name: String,
    pub site_name: String,
    pub memo: String,
    pub image_count: i64,
    pub saved_count: i64,
    pub use_trainval: bool,
    pub use_test: bool,
    pub warp_mode: String,
    pub created_at: String,
}

const SELECT: &str = "
SELECT b.id, b.name, b.source_folder_name, s.name, b.memo, b.image_count,
       (SELECT COUNT(*) FROM images i WHERE i.batch_id = b.id AND i.label_saved = 1),
       b.use_trainval, b.use_test, b.warp_mode, b.created_at
FROM batches b JOIN sites s ON s.id = b.site_id";

fn map(r: &Row) -> rusqlite::Result<BatchRow> {
    Ok(BatchRow {
        id: r.get(0)?,
        name: r.get(1)?,
        source_folder_name: r.get(2)?,
        site_name: r.get(3)?,
        memo: r.get(4)?,
        image_count: r.get(5)?,
        saved_count: r.get(6)?,
        use_trainval: r.get::<_, i64>(7)? != 0,
        use_test: r.get::<_, i64>(8)? != 0,
        warp_mode: r.get(9)?,
        created_at: r.get(10)?,
    })
}

/// 최근 배치가 위 (name_ts DESC, name_seq DESC) — 설계 7.1
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<BatchRow>> {
    let sql = format!("{SELECT} ORDER BY b.name_ts DESC, b.name_seq DESC");
    let mut stmt = conn.prepare(&sql)?;
    let v = stmt.query_map([], map)?.collect::<Result<_, _>>()?;
    Ok(v)
}

pub fn get(conn: &Connection, id: i64) -> AppResult<BatchRow> {
    let sql = format!("{SELECT} WHERE b.id = ?1");
    conn.query_row(&sql, params![id], map)
        .optional()?
        .ok_or_else(|| AppError::new("NOT_FOUND", "배치를 찾을 수 없습니다."))
}

pub fn name_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM batches WHERE name = ?1",
            params![name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn set_usage(conn: &Connection, id: i64, field: &str, value: bool) -> AppResult<()> {
    let col = match field {
        "trainval" => "use_trainval",
        "test" => "use_test",
        _ => return Err(AppError::new("INVALID_PARAMS", "알 수 없는 용도입니다.")),
    };
    let n = conn.execute(
        &format!("UPDATE batches SET {col} = ?1 WHERE id = ?2"),
        params![value as i64, id],
    )?;
    if n == 0 {
        return Err(AppError::new("NOT_FOUND", "배치를 찾을 수 없습니다."));
    }
    Ok(())
}

pub fn set_memo(conn: &Connection, id: i64, memo: &str) -> AppResult<()> {
    let n = conn.execute(
        "UPDATE batches SET memo = ?1 WHERE id = ?2",
        params![memo, id],
    )?;
    if n == 0 {
        return Err(AppError::new("NOT_FOUND", "배치를 찾을 수 없습니다."));
    }
    Ok(())
}

pub struct NewBatch<'a> {
    pub name: &'a str,
    pub name_ts: &'a str,
    pub name_seq: i64,
    pub source_folder_name: &'a str,
    pub source_folder_path: &'a str,
    pub site_id: i64,
    pub memo: &'a str,
    pub warp_mode: &'a str,
    pub image_count: i64,
    pub created_at: &'a str,
    pub warp_src_points: Option<&'a str>,
    pub warp_matrix: Option<&'a str>,
    pub warp_output_w: Option<i64>,
    pub warp_output_h: Option<i64>,
    pub warp_params: Option<&'a str>,
    pub originals_dir: Option<&'a str>,
}

pub fn insert(conn: &Connection, b: &NewBatch) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO batches(name, name_ts, name_seq, source_folder_name, source_folder_path, site_id, memo,
                             warp_mode, image_count, created_at,
                             warp_src_points, warp_matrix, warp_output_w, warp_output_h, warp_params, originals_dir)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            b.name,
            b.name_ts,
            b.name_seq,
            b.source_folder_name,
            b.source_folder_path,
            b.site_id,
            b.memo,
            b.warp_mode,
            b.image_count,
            b.created_at,
            b.warp_src_points,
            b.warp_matrix,
            b.warp_output_w,
            b.warp_output_h,
            b.warp_params,
            b.originals_dir
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
