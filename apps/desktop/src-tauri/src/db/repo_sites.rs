use super::now_str;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: i64,
    pub name: String,
    pub is_builtin: bool,
}

/// 프로파일 기본 개소를 DB에 넣는다(이미 있으면 그대로).
pub fn ensure_builtin(conn: &Connection, names: &[String]) -> rusqlite::Result<()> {
    for n in names {
        conn.execute(
            "INSERT INTO sites(name, is_builtin, created_at) VALUES (?1, 1, ?2)
             ON CONFLICT(name) DO UPDATE SET is_builtin = 1",
            params![n, now_str()],
        )?;
    }
    Ok(())
}

/// 기본 개소(프로파일 순서)를 먼저, 사용자가 추가한 개소를 이름순으로 뒤에 둔다.
pub fn list(conn: &Connection, builtin_order: &[String]) -> rusqlite::Result<Vec<Site>> {
    let mut stmt = conn.prepare("SELECT id, name, is_builtin FROM sites")?;
    let mut v: Vec<Site> = stmt
        .query_map([], |r| {
            Ok(Site {
                id: r.get(0)?,
                name: r.get(1)?,
                is_builtin: r.get::<_, i64>(2)? != 0,
            })
        })?
        .collect::<Result<_, _>>()?;
    let pos = |s: &Site| {
        builtin_order
            .iter()
            .position(|b| b == &s.name)
            .unwrap_or(usize::MAX)
    };
    v.sort_by(|a, b| pos(a).cmp(&pos(b)).then_with(|| a.name.cmp(&b.name)));
    Ok(v)
}

/// 이름으로 개소 id를 찾고, 없으면 사용자 개소로 추가한다.
pub fn get_or_create(conn: &Connection, name: &str) -> rusqlite::Result<i64> {
    if let Some(id) = conn
        .query_row("SELECT id FROM sites WHERE name = ?1", params![name], |r| {
            r.get(0)
        })
        .optional()?
    {
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO sites(name, is_builtin, created_at) VALUES (?1, 0, ?2)",
        params![name, now_str()],
    )?;
    Ok(conn.last_insert_rowid())
}
