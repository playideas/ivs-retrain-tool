//! SQLite 연결과 마이그레이션 (설계 6장)

pub mod repo_batches;
pub mod repo_images;
pub mod repo_meta;
pub mod repo_sites;
pub mod repo_training;
pub mod schema;

use crate::error::AppResult;
use rusqlite::Connection;
use std::path::Path;

pub fn open(path: &Path) -> AppResult<Connection> {
    let mut conn = Connection::open(path)?;
    configure(&conn)?;
    migrate(&mut conn)?;
    Ok(conn)
}

#[cfg(test)]
pub fn open_memory() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    configure(&conn).unwrap();
    migrate(&mut conn).unwrap();
    conn
}

fn configure(conn: &Connection) -> AppResult<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

fn migrate(conn: &mut Connection) -> AppResult<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS app_meta (key TEXT PRIMARY KEY, value TEXT);")?;
    let current: usize = repo_meta::get(conn, "schema_version")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    for (i, sql) in schema::MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        repo_meta::set(&tx, "schema_version", &(i + 1).to_string())?;
        tx.commit()?;
        log::info!("DB 마이그레이션 적용: v{}", i + 1);
    }
    Ok(())
}

pub fn now_str() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}
