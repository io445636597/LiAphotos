use rusqlite::{Connection, Transaction};
use std::path::Path;
use std::time::Duration;

use crate::naming;

pub const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode=WAL;
PRAGMA synchronous=NORMAL;
PRAGMA foreign_keys=ON;
CREATE TABLE IF NOT EXISTS images (
    id INTEGER PRIMARY KEY,
    file TEXT NOT NULL DEFAULT '',
    date_available TEXT NOT NULL DEFAULT '1970-01-01 00:00:00',
    date_creation TEXT,
    name TEXT,
    comment TEXT,
    author TEXT,
    hit INTEGER NOT NULL DEFAULT 0,
    filesize INTEGER,
    width INTEGER,
    height INTEGER,
    coi TEXT,
    representative_ext TEXT,
    date_metadata_update TEXT,
    rating_score REAL,
    path TEXT NOT NULL DEFAULT '',
    storage_category_id INTEGER,
    level INTEGER NOT NULL DEFAULT 0,
    md5sum TEXT,
    content_md5 TEXT,
    pid TEXT,
    page INTEGER NOT NULL DEFAULT 0,
    added_by INTEGER NOT NULL DEFAULT 0,
    rotation INTEGER,
    latitude REAL,
    longitude REAL,
    lastmodified TEXT
);
CREATE INDEX IF NOT EXISTS idx_images_sort ON images(date_available DESC, file ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_images_path ON images(path);
CREATE INDEX IF NOT EXISTS idx_images_md5 ON images(md5sum);
CREATE TABLE IF NOT EXISTS tags (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL DEFAULT '',
    url_name TEXT NOT NULL DEFAULT '',
    lastmodified TEXT
);
CREATE TABLE IF NOT EXISTS image_tag (
    image_id INTEGER NOT NULL,
    tag_id INTEGER NOT NULL,
    PRIMARY KEY (image_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_it_tag ON image_tag(tag_id);
"#;

pub type DbResult<T> = Result<T, String>;

fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

pub fn open(path: &Path) -> DbResult<Connection> {
    let conn = Connection::open(path).map_err(e)?;
    conn.busy_timeout(Duration::from_millis(5000)).map_err(e)?;
    conn.execute_batch(SCHEMA_SQL).map_err(e)?;
    conn.execute_batch("PRAGMA cache_size=-4096;").map_err(e)?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn migrate(conn: &Connection) -> DbResult<()> {
    for q in ["DROP TABLE IF EXISTS image_category", "DROP TABLE IF EXISTS categories"] {
        conn.execute_batch(q).map_err(e)?;
    }
    let mut cols: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(images)").map_err(e)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(e)?;
        for r in rows {
            cols.push(r.map_err(e)?);
        }
    }
    let has = |name: &str| cols.iter().any(|c| c == name);
    if !has("pid") {
        conn.execute_batch("ALTER TABLE images ADD COLUMN pid TEXT").map_err(e)?;
    }
    if !has("page") {
        conn.execute_batch("ALTER TABLE images ADD COLUMN page INTEGER NOT NULL DEFAULT 0")
            .map_err(e)?;
    }
    if !has("content_md5") {
        conn.execute_batch("ALTER TABLE images ADD COLUMN content_md5 TEXT").map_err(e)?;
        conn.execute_batch(
            "UPDATE images SET content_md5=md5sum WHERE content_md5 IS NULL OR content_md5=''",
        )
        .map_err(e)?;
    }
    for q in [
        "DROP INDEX IF EXISTS idx_images_pid",
        "CREATE INDEX IF NOT EXISTS idx_images_pid ON images(pid)",
        "CREATE INDEX IF NOT EXISTS idx_images_pid_page ON images(pid, page)",
        "CREATE INDEX IF NOT EXISTS idx_images_md5 ON images(md5sum)",
        "CREATE INDEX IF NOT EXISTS idx_images_content_md5 ON images(content_md5)",
        "CREATE INDEX IF NOT EXISTS idx_images_size ON images((filesize IS NULL), filesize DESC, file ASC, id ASC)",
        "CREATE INDEX IF NOT EXISTS idx_images_author ON images((author IS NULL OR author = ''), author ASC, file ASC, id ASC)",
    ] {
        conn.execute_batch(q).map_err(e)?;
    }
    backfill_pages(conn)
}

fn backfill_pages(conn: &Connection) -> DbResult<()> {
    let mut todo: Vec<(i64, i64)> = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, name FROM images WHERE pid IS NOT NULL AND pid <> ''")
            .map_err(e)?;
        let rows = stmt
            .query_map([], |row| {
                let id: i64 = row.get(0)?;
                let name: Option<String> = row.get(1)?;
                Ok((id, name.unwrap_or_default()))
            })
            .map_err(e)?;
        for r in rows {
            let (id, name) = r.map_err(e)?;
            let page = naming::page_from_title(&name);
            if page > 0 {
                todo.push((id, page));
            }
        }
    }
    for (id, page) in todo {
        conn.execute(
            "UPDATE images SET page=? WHERE id=? AND page=0",
            rusqlite::params![page, id],
        )
        .map_err(e)?;
    }
    Ok(())
}

pub fn ensure_tag(conn: &Connection, name: &str) -> i64 {
    let existing: Result<i64, _> = conn.query_row(
        "SELECT id FROM tags WHERE name=?",
        rusqlite::params![name],
        |r| r.get(0),
    );
    if let Ok(id) = existing {
        return id;
    }
    match conn.execute(
        "INSERT INTO tags(name, url_name) VALUES(?,?)",
        rusqlite::params![name, name],
    ) {
        Ok(_) => conn.last_insert_rowid(),
        Err(_) => 0,
    }
}

/// Transaction wrapper usable where `&Connection` is expected.
pub fn ensure_tag_tx(tx: &Transaction<'_>, name: &str) -> i64 {
    ensure_tag(tx, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_creates_schema() {
        let dir = std::env::temp_dir().join(format!("ph-db-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");
        let conn = open(&path).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('images','tags','image_tag')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 3);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
