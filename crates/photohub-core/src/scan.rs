use chrono::{DateTime, Local};
use md5::{Digest, Md5};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::db::ensure_tag;
use crate::meta::{self, MetaError, Payload};
use crate::naming;
use crate::paths;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanResult {
    pub added: i64,
    pub updated: i64,
    pub unchanged: i64,
    pub missing: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

struct PathRow {
    id: i64,
    pid: String,
    page: i64,
    lastmod: String,
}

pub fn md5_hex(data: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(data);
    let out = h.finalize();
    let mut s = String::with_capacity(32);
    for b in out {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn mtime_str(t: SystemTime) -> String {
    let dt: DateTime<Local> = t.into();
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn now_str() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn scan(conn: &Connection, scan_root: &Path, force: bool) -> Result<ScanResult, String> {
    let mut res = ScanResult::default();
    let scan_root: PathBuf = match std::fs::read_link(scan_root) {
        Ok(p) if !p.as_os_str().is_empty() => p,
        _ => scan_root.to_path_buf(),
    };

    let mut by_pid_page: HashMap<String, i64> = HashMap::new();
    let mut by_path: HashMap<String, PathRow> = HashMap::new();
    let mut by_file: HashMap<String, Vec<i64>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, file, path, pid, page, COALESCE(lastmodified, '') FROM images")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                let id: i64 = row.get(0)?;
                let file: Option<String> = row.get(1)?;
                let path: Option<String> = row.get(2)?;
                let pid: Option<String> = row.get(3)?;
                let page: i64 = row.get(4)?;
                let lastmod: String = row.get(5)?;
                Ok((id, file.unwrap_or_default(), path.unwrap_or_default(), pid.unwrap_or_default(), page, lastmod))
            })
            .map_err(|e| e.to_string())?;
        for r in rows {
            let (id, file, path, pid, page, lastmod) = r.map_err(|e| e.to_string())?;
            if !pid.is_empty() {
                by_pid_page.insert(format!("{pid}:{page}"), id);
            }
            by_path.insert(path, PathRow { id, pid, page, lastmod });
            by_file.entry(file).or_default().push(id);
        }
    }

    let mut seen: HashSet<String> = HashSet::new();

    let walker = walkdir::WalkDir::new(&scan_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                return !name.starts_with('.');
            }
            true
        });

    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if entry.file_type().is_dir() {
            continue;
        }
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if !paths::is_image_ext(&p.to_string_lossy()) || name.starts_with('.') || name.ends_with(".tmp") {
            continue;
        }
        let rel = match p.strip_prefix(&scan_root) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let db_path = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("/");
        seen.insert(db_path.clone());

        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(mtime_str)
            .unwrap_or_default();
        let lastmod = mtime.clone();

        if !force {
            if let Some(r) = by_path.get(&db_path) {
                if !r.lastmod.is_empty() && r.lastmod == mtime {
                    if r.pid.is_empty()
                        || by_pid_page.get(&format!("{}:{}", r.pid, r.page)).copied() == Some(r.id)
                    {
                        res.unchanged += 1;
                        continue;
                    }
                }
            }
        }

        let (payload, meta_err): (Option<Payload>, Option<MetaError>) = match meta::read(p) {
            Ok(pl) => (Some(pl), None),
            Err(e) => (None, Some(e)),
        };
        let has_meta = meta_err.is_none()
            && payload
                .as_ref()
                .map(|pl| !pl.pid.is_empty() || !pl.title.is_empty() || !pl.tags.is_empty())
                .unwrap_or(false);

        if let Some(pl) = payload.as_ref().filter(|pl| !pl.pid.is_empty()) {
            let page = naming::page_from_title(&pl.title);
            let key = format!("{}:{page}", pl.pid);
            if let Some(id) = by_pid_page.get(&key).copied() {
                update_from_meta(conn, id, pl, &db_path, page, &lastmod);
                res.updated += 1;
            } else {
                match insert_new(conn, p, Some(pl), &db_path, page, &lastmod) {
                    Ok(_) => res.added += 1,
                    Err(e) => res.errors.push(format!("{name}: {e}")),
                }
            }
        } else if let Some(r) = by_path.get(&db_path) {
            let r_id = r.id;
            if has_meta {
                update_from_meta(conn, r_id, payload.as_ref().unwrap(), &db_path, 0, &lastmod);
                res.updated += 1;
            } else {
                let meta_recoverable =
                    meta_err.is_none() || matches!(meta_err, Some(MetaError::Unsupported));
                if meta_recoverable {
                    let _ = conn.execute(
                        "UPDATE images SET lastmodified=? WHERE id=?",
                        params![lastmod, r_id],
                    );
                }
                res.unchanged += 1;
            }
        } else {
            match adopt_orphan(conn, &scan_root, &name, &by_file, payload.as_ref(), &db_path, &lastmod) {
                Some(adopted) => {
                    if adopted {
                        res.updated += 1;
                    } else {
                        res.unchanged += 1;
                    }
                }
                None => match insert_new(conn, p, payload.as_ref(), &db_path, 0, &lastmod) {
                    Ok(_) => res.added += 1,
                    Err(e) => res.errors.push(format!("{name}: {e}")),
                },
            }
        }
    }

    for pth in by_path.keys() {
        if seen.contains(pth) {
            continue;
        }
        let rel = pth.trim_start_matches('/');
        let full = scan_root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if !full.exists() {
            res.missing += 1;
        }
    }

    Ok(res)
}

/// Returns Some(true) if updated from metadata, Some(false) if path re-pointed, None if not adopted.
fn adopt_orphan(
    conn: &Connection,
    root_dir: &Path,
    base: &str,
    by_file: &HashMap<String, Vec<i64>>,
    payload: Option<&Payload>,
    db_path: &str,
    lastmod: &str,
) -> Option<bool> {
    let ids = by_file.get(base)?;
    for &id in ids {
        let pth: String = match conn.query_row(
            "SELECT path FROM images WHERE id=?",
            params![id],
            |r| r.get::<_, Option<String>>(0),
        ) {
            Ok(Some(p)) => p,
            Ok(None) => String::new(),
            Err(_) => continue,
        };
        let candidate = root_dir.join(paths::rel(&pth).replace('/', std::path::MAIN_SEPARATOR_STR));
        if !candidate.exists() {
            if let Some(pl) = payload {
                if !pl.title.is_empty() || !pl.tags.is_empty() {
                    update_from_meta(conn, id, pl, db_path, 0, lastmod);
                    return Some(true);
                }
            }
            let _ = conn.execute(
                "UPDATE images SET path=?, lastmodified=? WHERE id=?",
                params![db_path, lastmod, id],
            );
            return Some(false);
        }
    }
    None
}

fn update_from_meta(conn: &Connection, id: i64, p: &Payload, db_path: &str, page: i64, lastmod: &str) {
    let mut sets: Vec<&str> = vec!["path=?", "name=?", "author=?", "pid=?", "page=?", "lastmodified=?"];
    let mut vals: Vec<rusqlite::types::Value> = vec![
        db_path.to_string().into(),
        p.title.clone().into(),
        p.author.clone().into(),
        p.pid.clone().into(),
        page.into(),
        lastmod.to_string().into(),
    ];
    if let Some(lv) = p.level {
        sets.push("level=?");
        vals.push((lv as i64).into());
    }
    if let Some(rt) = p.rating {
        sets.push("rating_score=?");
        vals.push((rt as f64).into());
    }
    vals.push(id.into());
    let sql = format!("UPDATE images SET {} WHERE id=?", sets.join(", "));
    let params_vec: Vec<&dyn rusqlite::ToSql> = vals.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
    let tx = match conn.unchecked_transaction() {
        Ok(t) => t,
        Err(_) => return,
    };
    let _ = tx.execute(&sql, params_vec.as_slice());
    let _ = tx.execute("DELETE FROM image_tag WHERE image_id=?", params![id]);
    for tn in &p.tags {
        if tn.is_empty() {
            continue;
        }
        let tid = ensure_tag(&tx, tn);
        if tid != 0 {
            let _ = tx.execute(
                "INSERT OR IGNORE INTO image_tag(image_id, tag_id) VALUES(?,?)",
                params![id, tid],
            );
        }
    }
    let _ = tx.commit();
}

fn insert_new(
    conn: &Connection,
    p: &Path,
    payload: Option<&Payload>,
    db_path: &str,
    page: i64,
    lastmod: &str,
) -> Result<i64, String> {
    let (w, h) = crate::images::dimensions(p)?;
    let data = std::fs::read(p).map_err(|e| e.to_string())?;
    let hm = md5_hex(&data);
    let (title, author, pid, tags) = match payload {
        Some(pl) => (pl.title.clone(), pl.author.clone(), pl.pid.clone(), pl.tags.clone()),
        None => (String::new(), String::new(), String::new(), Vec::new()),
    };
    let mut title = title;
    if title.is_empty() {
        // Go: strings.TrimSuffix(filepath.Base(p), filepath.Ext(p))
        let base = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        title = base.strip_suffix(&ext).unwrap_or(&base).to_string();
    }
    let now = now_str();
    let file_name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let filesize = (data.len() / 1024) as i64;
    let level: i64 = payload.and_then(|pl| pl.level).map(|v| v as i64).unwrap_or(0);
    let rating: Option<i64> = payload.and_then(|pl| pl.rating).map(|v| v as i64);
    let inserted = conn.execute(
        "INSERT INTO images(file,name,author,pid,page,path,width,height,filesize,date_available,md5sum,content_md5,lastmodified,level,rating_score,added_by) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,1)",
        params![
            file_name,
            title,
            author,
            pid,
            page,
            db_path,
            w as i64,
            h as i64,
            filesize,
            now,
            hm,
            hm,
            lastmod,
            level,
            rating.map(|r| r as f64),
        ],
    );
    if let Err(e) = inserted {
        return Err(e.to_string());
    }
    let id = conn.last_insert_rowid();
    for tn in tags {
        let tid = ensure_tag(conn, &tn);
        if tid != 0 {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO image_tag(image_id, tag_id) VALUES(?,?)",
                params![id, tid],
            );
        }
    }
    Ok(id)
}
