//! 학습 기록 (training_runs). 결과 폴더는 최근 1회만 남지만 기록은 쌓는다(설계 11.3).

use super::now_str;
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: i64,
    pub model_key: String,
    pub sites: Vec<String>,
    pub trainval_batches: Vec<String>,
    pub test_batches: Vec<String>,
    /// running | done | failed | stopped
    pub status: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub output_dir: Option<String>,
}

fn to_json(v: &[String]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

fn from_json(s: String) -> Vec<String> {
    serde_json::from_str(&s).unwrap_or_default()
}

pub fn insert(
    conn: &Connection,
    model_key: &str,
    sites: &[String],
    trainval: &[String],
    test: &[String],
    output_dir: &str,
) -> rusqlite::Result<i64> {
    let now = now_str();
    conn.execute(
        "INSERT INTO training_runs(model_key, sites_json, trainval_batches_json, test_batches_json, status,
                                   started_at, output_dir, created_at)
         VALUES (?1, ?2, ?3, ?4, 'running', ?5, ?6, ?5)",
        params![model_key, to_json(sites), to_json(trainval), to_json(test), now, output_dir],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn finish(conn: &Connection, id: i64, status: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE training_runs SET status = ?2, finished_at = ?3 WHERE id = ?1",
        params![id, status, now_str()],
    )?;
    Ok(())
}

pub fn last(conn: &Connection) -> rusqlite::Result<Option<RunRow>> {
    conn.query_row(
        "SELECT id, model_key, sites_json, trainval_batches_json, test_batches_json, status, started_at,
                finished_at, output_dir
         FROM training_runs ORDER BY id DESC LIMIT 1",
        [],
        |r| {
            Ok(RunRow {
                id: r.get(0)?,
                model_key: r.get(1)?,
                sites: from_json(r.get(2)?),
                trainval_batches: from_json(r.get(3)?),
                test_batches: from_json(r.get(4)?),
                status: r.get(5)?,
                started_at: r.get(6)?,
                finished_at: r.get(7)?,
                output_dir: r.get(8)?,
            })
        },
    )
    .optional()
}

/// 앱이 학습 중에 꺼졌으면 남은 running 기록을 실패로 닫는다
pub fn close_orphans(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE training_runs SET status = 'failed', finished_at = ?1 WHERE status = 'running'",
        params![now_str()],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_finish_last() {
        let conn = crate::db::open_memory();
        assert!(last(&conn).unwrap().is_none());
        let s = vec!["Bottom".to_string()];
        let id = insert(&conn, "CellKFD", &s, &["b1".into(), "b2".into()], &["t1".into()], "C:\\IVS\\cell\\runs\\current").unwrap();
        let r = last(&conn).unwrap().unwrap();
        assert_eq!((r.id, r.status.as_str(), r.trainval_batches.len()), (id, "running", 2));
        assert_eq!(close_orphans(&conn).unwrap(), 1);
        assert_eq!(last(&conn).unwrap().unwrap().status, "failed");
        let id2 = insert(&conn, "Fault_Bottom", &s, &[], &[], "x").unwrap();
        finish(&conn, id2, "done").unwrap();
        let r = last(&conn).unwrap().unwrap();
        assert_eq!((r.id, r.status.as_str(), r.model_key.as_str()), (id2, "done", "Fault_Bottom"));
        assert!(r.finished_at.is_some());
    }
}
