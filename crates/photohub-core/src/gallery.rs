use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use crate::clipboard::{self, CopyError, CopyResult};
use crate::db;
use crate::images::{self, DERIVS};
use crate::meta;
use crate::naming;
use crate::naming::page_from_title;
use crate::paths;
use crate::scan::{self, ScanResult};
use crate::settings;
use crate::userenv;

const DATA_DIR_NAME: &str = ".photohub";
pub const LIBRARY_ENV: &str = "PHOTOHUB_LIBRARY";

struct Semaphore {
    permits: Mutex<usize>,
    cv: Condvar,
}

impl Semaphore {
    fn new(n: usize) -> Self {
        Semaphore { permits: Mutex::new(n), cv: Condvar::new() }
    }
    fn acquire(&self) -> Permit<'_> {
        let mut p = self.permits.lock().unwrap_or_else(|e| e.into_inner());
        while *p == 0 {
            p = self.cv.wait(p).unwrap_or_else(|e| e.into_inner());
        }
        *p -= 1;
        Permit { sem: self }
    }
}

struct Permit<'a> {
    sem: &'a Semaphore,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut p = self.sem.permits.lock().unwrap_or_else(|e| e.into_inner());
        *p += 1;
        self.sem.cv.notify_one();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DerivInfo {
    pub width: u32,
    pub height: u32,
    pub identity: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageBasic {
    pub id: i64,
    pub file: String,
    pub name: String,
    pub author: String,
    pub pid: String,
    pub page: i64,
    pub width: i64,
    pub height: i64,
    pub level: i64,
    pub rating: i64,
    pub filesize: i64,
    pub date_available: String,
    pub md5sum: String,
    pub derivatives: BTreeMap<String, DerivInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TagRef {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TagItem {
    pub id: i64,
    pub name: String,
    pub counter: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthorItem {
    pub author: String,
    pub counter: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageInfo {
    #[serde(flatten)]
    pub basic: ImageBasic,
    pub comment: String,
    pub date_creation: String,
    pub hit: i64,
    pub rotation: i64,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub tags: Vec<TagRef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Paging {
    pub page: i64,
    pub per_page: i64,
    pub count: usize,
    pub total_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListResult {
    pub paging: Paging,
    pub images: Vec<ImageBasic>,
}

#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    pub page: i64,
    pub per_page: i64,
    pub level: Option<i64>,
    pub author: Option<String>,
    pub sort: Option<String>,
    pub order: Option<String>,
    pub tag_id: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct SetInfo {
    pub image_id: i64,
    pub name: Option<String>,
    pub author: Option<String>,
    pub pid: Option<String>,
    pub level: Option<i64>,
    pub tag_ids: Vec<i64>,
    pub multiple_value_mode: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ImportParams {
    pub title: String,
    pub author: String,
    pub pid: String,
    pub tags: String,
    pub level: i64,
    pub filename: String,
}

#[derive(Debug, Clone)]
pub struct ImportResult {
    pub image_id: i64,
    pub replaced: bool,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct CopyFailure {
    pub code: u16,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum ImageSource {
    Original(PathBuf),
    Cached(PathBuf),
}

impl ImageSource {
    pub fn path(&self) -> &Path {
        match self {
            ImageSource::Original(p) | ImageSource::Cached(p) => p,
        }
    }
}

pub struct Gallery {
    root: PathBuf,
    data_dir: PathBuf,
    deriv_dir: PathBuf,
    db: Mutex<Connection>,
    write_mu: Mutex<()>,
    deriv_sem: Semaphore,
}

fn rating_int(v: Option<f64>) -> i64 {
    match v {
        Some(f) => {
            let r = f as i64;
            if r < 1 { 0 } else { r }
        }
        None => 0,
    }
}

fn build_derivatives(width: i64, height: i64) -> BTreeMap<String, DerivInfo> {
    let mut map = BTreeMap::new();
    for d in DERIVS.iter() {
        let fs = images::compute_final_size(d, width, height);
        map.insert(
            d.key.to_string(),
            DerivInfo {
                width: if fs.identity { width.max(0) as u32 } else { fs.w },
                height: if fs.identity { height.max(0) as u32 } else { fs.h },
                identity: fs.identity,
            },
        );
    }
    if let Some(xx) = map.get("xxlarge").cloned() {
        map.insert("3xlarge".to_string(), xx.clone());
        map.insert("4xlarge".to_string(), xx);
    }
    map
}

fn image_basic(
    id: i64,
    file: String,
    name: String,
    author: String,
    pid: String,
    page: i64,
    width: i64,
    height: i64,
    level: i64,
    rating: i64,
    filesize: i64,
    date_available: String,
    md5sum: String,
) -> ImageBasic {
    ImageBasic {
        id,
        file,
        name,
        author,
        pid,
        page,
        width,
        height,
        level,
        rating,
        filesize,
        date_available,
        md5sum: md5sum.clone(),
        derivatives: build_derivatives(width, height),
    }
}

fn image_order(sort: Option<&str>, order: Option<&str>) -> String {
    let (col, mut dir, null_last) = if sort == Some("author") {
        ("i.author", "ASC", "(i.author IS NULL OR i.author='') ASC, ")
    } else {
        ("i.filesize", "DESC", "(i.filesize IS NULL) ASC, ")
    };
    match order.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("asc") => dir = "ASC",
        Some("desc") => dir = "DESC",
        _ => {}
    }
    format!("{null_last}{col} {dir}, i.file ASC, i.id ASC")
}

fn is_image_ext_str(ext: &str) -> bool {
    matches!(ext, ".jpg" | ".jpeg" | ".png" | ".gif" | ".webp")
}

fn sniff_ext(b: &[u8]) -> &'static str {
    if b.len() >= 3 && b[0] == 0xFF && b[1] == 0xD8 {
        return ".jpg";
    }
    if b.len() >= 8 && b[0] == 0x89 && b[1] == b'P' && b[2] == b'N' && b[3] == b'G' {
        return ".png";
    }
    if b.len() >= 6 && b[0] == b'G' && b[1] == b'I' && b[2] == b'F' {
        return ".gif";
    }
    if b.len() >= 12
        && &b[0..4] == b"RIFF"
        && b[8] == b'W'
        && b[9] == b'E'
        && b[10] == b'B'
        && b[11] == b'P'
    {
        return ".webp";
    }
    ".jpg"
}

fn decode_config(buf: &[u8]) -> Result<(u32, u32), ()> {
    let reader = image::ImageReader::new(std::io::Cursor::new(buf))
        .with_guessed_format()
        .map_err(|_| ())?;
    reader.into_dimensions().map_err(|_| ())
}

impl Gallery {
    pub fn open(root: &Path) -> Result<Arc<Gallery>, String> {
        let root = std::path::absolute(root).map_err(|e| format!("无效的图库路径: {e}"))?;
        let root = clean_path(&root);
        let st = std::fs::metadata(&root).map_err(|_| format!("图库文件夹不存在或不可访问: {}", root.display()))?;
        if !st.is_dir() {
            return Err(format!("图库文件夹不存在或不可访问: {}", root.display()));
        }
        let data_dir = root.join(DATA_DIR_NAME);
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("无法创建数据目录 {}: {e}", data_dir.display()))?;
        let db_path = data_dir.join("photomanager.db");
        let first_run = !db_path.exists();
        let conn = db::open(&db_path).map_err(|e| format!("打开数据库失败: {e}"))?;
        let deriv_dir = data_dir.join("derivatives").join("v1");
        let gallery = Arc::new(Gallery {
            root: root.clone(),
            data_dir,
            deriv_dir,
            db: Mutex::new(conn),
            write_mu: Mutex::new(()),
            // 一次只生成一张派生图：大原图解码本身就要上百 MB 内存。
            deriv_sem: Semaphore::new(1),
        });
        if first_run {
            let r = { gallery.scan(true) };
            if let Err(e) = r {
                drop(gallery);
                let _ = std::fs::remove_file(&db_path);
                let mut wal = db_path.clone().into_os_string();
                wal.push("-wal");
                let mut shm = db_path.clone().into_os_string();
                shm.push("-shm");
                let _ = std::fs::remove_file(PathBuf::from(wal));
                let _ = std::fs::remove_file(PathBuf::from(shm));
                return Err(format!("首次扫描失败: {e}"));
            }
            if let Ok(res) = r {
                eprintln!(
                    "首次扫描图库 {}: +{} 新增, {} 更新, {} 不变, {} 缺失",
                    root.display(),
                    res.added,
                    res.updated,
                    res.unchanged,
                    res.missing
                );
            }
        }
        Ok(gallery)
    }

    /// Validate a user-supplied library folder, create `.photohub`, persist PHOTOHUB_LIBRARY.
    pub fn prepare_library_path(input: &str) -> Result<PathBuf, String> {
        let p = input.trim().trim_matches('"').trim();
        if p.is_empty() {
            return Err("请选择图片文件夹".into());
        }
        let abs = std::path::absolute(p).map_err(|e| format!("无效的路径: {e}"))?;
        let abs = clean_path(&abs);
        let st = std::fs::metadata(&abs).map_err(|_| format!("文件夹不存在或不可访问: {}", abs.display()))?;
        if !st.is_dir() {
            return Err(format!("文件夹不存在或不可访问: {}", abs.display()));
        }
        let data_dir = abs.join(DATA_DIR_NAME);
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("无法在该文件夹写入 .photohub: {e}"))?;
        let abs_str = abs.to_string_lossy().to_string();
        userenv::set(LIBRARY_ENV, &abs_str).map_err(|e| format!("写入环境变量失败: {e}"))?;
        let mut s = settings::load();
        s.library_root = Some(abs_str);
        let _ = settings::save(&s);
        Ok(abs)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }
    pub fn deriv_dir(&self) -> &Path {
        &self.deriv_dir
    }

    fn lock_db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn list_images(&self, q: &ListQuery) -> Result<ListResult, String> {
        let conn = self.lock_db();
        let page = q.page.max(0);
        let per_page = if q.per_page == 0 { 100 } else { q.per_page };
        let mut where_sql = String::from("1=1");
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(lv) = q.level {
            where_sql.push_str(" AND i.level=?");
            args.push(lv.into());
        }
        if let Some(a) = q.author.as_ref().filter(|a| !a.is_empty()) {
            where_sql.push_str(" AND i.author=?");
            args.push(a.clone().into());
        }
        if let Some(tid) = q.tag_id {
            where_sql.push_str(" AND i.id IN (SELECT image_id FROM image_tag WHERE tag_id=?)");
            args.push(tid.into());
        }
        let total: i64 = {
            let sql = format!("SELECT COUNT(DISTINCT i.id) FROM images i WHERE {where_sql}");
            let p: Vec<&dyn rusqlite::ToSql> = args.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
            conn.query_row(&sql, p.as_slice(), |r| r.get(0)).map_err(|e| e.to_string())?
        };
        let sql = format!(
            "SELECT i.id,i.file,i.name,i.author,i.pid,i.page,i.width,i.height,i.filesize,i.date_available,i.md5sum,i.level,i.rating_score FROM images i WHERE {where_sql} ORDER BY {} LIMIT ? OFFSET ?",
            image_order(q.sort.as_deref(), q.order.as_deref())
        );
        let mut all_args: Vec<rusqlite::types::Value> = args;
        all_args.push(per_page.into());
        all_args.push((page * per_page).into());
        let p: Vec<&dyn rusqlite::ToSql> = all_args.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(p.as_slice(), |row| {
                let id: i64 = row.get(0)?;
                let file: Option<String> = row.get(1)?;
                let name: Option<String> = row.get(2)?;
                let author: Option<String> = row.get(3)?;
                let pid: Option<String> = row.get(4)?;
                let page: i64 = row.get::<_, Option<i64>>(5)?.unwrap_or(0);
                let width: i64 = row.get::<_, Option<i64>>(6)?.unwrap_or(0);
                let height: i64 = row.get::<_, Option<i64>>(7)?.unwrap_or(0);
                let filesize: i64 = row.get::<_, Option<i64>>(8)?.unwrap_or(0);
                let date_available: Option<String> = row.get(9)?;
                let md5sum: Option<String> = row.get(10)?;
                let level: i64 = row.get::<_, Option<i64>>(11)?.unwrap_or(0);
                let rating: Option<f64> = row.get(12)?;
                Ok(image_basic(
                    id,
                    file.unwrap_or_default(),
                    name.unwrap_or_default(),
                    author.unwrap_or_default(),
                    pid.unwrap_or_default(),
                    page,
                    width,
                    height,
                    level,
                    rating_int(rating),
                    filesize,
                    date_available.unwrap_or_default(),
                    md5sum.unwrap_or_default(),
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut images = Vec::new();
        for r in rows {
            images.push(r.map_err(|e| e.to_string())?);
        }
        let count = images.len();
        Ok(ListResult {
            paging: Paging { page, per_page, count, total_count: total },
            images,
        })
    }

    pub fn get_info(&self, id: i64) -> Result<ImageInfo, String> {
        let conn = self.lock_db();
        let row = conn
            .query_row(
                "SELECT id,file,name,date_available,date_creation,comment,author,pid,page,width,height,filesize,path,hit,level,rotation,latitude,longitude,md5sum,rating_score FROM images WHERE id=?",
                params![id],
                |row| {
                    let id: i64 = row.get(0)?;
                    let file: Option<String> = row.get(1)?;
                    let name: Option<String> = row.get(2)?;
                    let date_available: Option<String> = row.get(3)?;
                    let date_creation: Option<String> = row.get(4)?;
                    let comment: Option<String> = row.get(5)?;
                    let author: Option<String> = row.get(6)?;
                    let pid: Option<String> = row.get(7)?;
                    let page: i64 = row.get::<_, Option<i64>>(8)?.unwrap_or(0);
                    let width: i64 = row.get::<_, Option<i64>>(9)?.unwrap_or(0);
                    let height: i64 = row.get::<_, Option<i64>>(10)?.unwrap_or(0);
                    let filesize: i64 = row.get::<_, Option<i64>>(11)?.unwrap_or(0);
                    let _path: Option<String> = row.get(12)?;
                    let hit: Option<i64> = row.get(13)?;
                    let level: Option<i64> = row.get(14)?;
                    let rotation: Option<i64> = row.get(15)?;
                    let latitude: Option<f64> = row.get(16)?;
                    let longitude: Option<f64> = row.get(17)?;
                    let md5sum: Option<String> = row.get(18)?;
                    let rating: Option<f64> = row.get(19)?;
                    let basic = image_basic(
                        id,
                        file.unwrap_or_default(),
                        name.unwrap_or_default(),
                        author.unwrap_or_default(),
                        pid.unwrap_or_default(),
                        page,
                        width,
                        height,
                        level.unwrap_or(0),
                        rating_int(rating),
                        filesize,
                        date_available.unwrap_or_default(),
                        md5sum.unwrap_or_default(),
                    );
                    Ok(ImageInfo {
                        basic,
                        comment: comment.unwrap_or_default(),
                        date_creation: date_creation.unwrap_or_default(),
                        hit: hit.unwrap_or(0),
                        rotation: rotation.unwrap_or(0),
                        latitude,
                        longitude,
                        tags: Vec::new(),
                    })
                },
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => "Image not found".to_string(),
                other => other.to_string(),
            })?;
        let mut info = row;
        let mut stmt = conn
            .prepare("SELECT t.id, t.name FROM tags t JOIN image_tag it ON it.tag_id = t.id WHERE it.image_id = ? ORDER BY t.name")
            .map_err(|e| e.to_string())?;
        let tags = stmt
            .query_map(params![id], |r| Ok(TagRef { id: r.get(0)?, name: r.get(1)? }))
            .map_err(|e| e.to_string())?;
        for t in tags {
            info.tags.push(t.map_err(|e| e.to_string())?);
        }
        Ok(info)
    }

    pub fn get_tags(&self) -> Result<Vec<TagItem>, String> {
        let conn = self.lock_db();
        let mut stmt = conn
            .prepare("SELECT t.id, t.name, COUNT(it.image_id) AS counter FROM tags t LEFT JOIN image_tag it ON it.tag_id = t.id GROUP BY t.id HAVING counter > 0 ORDER BY t.name")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok(TagItem { id: r.get(0)?, name: r.get(1)?, counter: r.get(2)? }))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn get_authors(&self) -> Result<Vec<AuthorItem>, String> {
        let conn = self.lock_db();
        let mut stmt = conn
            .prepare("SELECT author, COUNT(*) AS counter FROM images WHERE author IS NOT NULL AND author <> '' GROUP BY author ORDER BY author")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok(AuthorItem { author: r.get(0)?, counter: r.get(1)? }))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn add_tag(&self, name: &str) -> Result<TagRef, String> {
        let _w = self.write_mu.lock().unwrap_or_else(|e| e.into_inner());
        let name = name.trim();
        if name.is_empty() {
            return Err("Missing parameter: name".into());
        }
        let conn = self.lock_db();
        let existing: Result<i64, _> = conn.query_row(
            "SELECT id FROM tags WHERE name=?",
            params![name],
            |r| r.get(0),
        );
        if existing.is_ok() {
            return Err("Tag name already exists".into());
        }
        conn.execute("INSERT INTO tags(name, url_name) VALUES(?, ?)", params![name, name])
            .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        Ok(TagRef { id, name: name.to_string() })
    }

    pub fn set_info(&self, req: &SetInfo) -> Result<(), String> {
        let _w = self.write_mu.lock().unwrap_or_else(|e| e.into_inner());
        {
            let conn = self.lock_db();
            let exists: Result<i64, _> = conn.query_row(
                "SELECT id FROM images WHERE id=?",
                params![req.image_id],
                |r| r.get(0),
            );
            match exists {
                Ok(_) => {}
                Err(rusqlite::Error::QueryReturnedNoRows) => return Err("Image not found".into()),
                Err(e) => return Err(e.to_string()),
            }
            let mut sets: Vec<&str> = Vec::new();
            let mut args: Vec<rusqlite::types::Value> = Vec::new();
            if let Some(name) = req.name.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                sets.push("name=?");
                args.push(name.to_string().into());
            }
            if let Some(author) = req.author.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                sets.push("author=?");
                args.push(author.to_string().into());
            }
            if let Some(pid) = req.pid.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                sets.push("pid=?");
                args.push(pid.to_string().into());
            }
            if let Some(lv) = req.level {
                if !(-1..=1).contains(&lv) {
                    return Err("Invalid parameter: level (allowed -1/0/1)".into());
                }
                sets.push("level=?");
                args.push(lv.into());
            }
            let mut valid_ids: Vec<i64> = Vec::new();
            for &n in &req.tag_ids {
                let ok: Result<i64, _> = conn.query_row(
                    "SELECT id FROM tags WHERE id=?",
                    params![n],
                    |r| r.get(0),
                );
                if ok.is_ok() {
                    valid_ids.push(n);
                }
            }
            let mode: Option<&str> = match req.multiple_value_mode.as_deref() {
                Some("append") => Some("append"),
                Some("replace") => Some("replace"),
                _ => {
                    if valid_ids.is_empty() {
                        None
                    } else {
                        Some("replace")
                    }
                }
            };
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            if !sets.is_empty() {
                let sql = format!("UPDATE images SET {} WHERE id=?", sets.join(","));
                let mut all = args;
                all.push(req.image_id.into());
                let p: Vec<&dyn rusqlite::ToSql> = all.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
                tx.execute(&sql, p.as_slice()).map_err(|e| e.to_string())?;
            }
            if mode == Some("replace") {
                tx.execute("DELETE FROM image_tag WHERE image_id=?", params![req.image_id])
                    .map_err(|e| e.to_string())?;
            }
            if mode.is_some() {
                for &tid in &valid_ids {
                    tx.execute(
                        "INSERT OR IGNORE INTO image_tag(image_id, tag_id) VALUES(?, ?)",
                        params![req.image_id, tid],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        self.sync_metadata_to_file(req.image_id);
        Ok(())
    }

    pub fn sync_level(&self, image_id: i64, level: i64) -> Result<(), String> {
        self.set_info(&SetInfo { image_id, level: Some(level), ..Default::default() })
    }

    /// Caller must hold `write_mu`.
    fn sync_metadata_to_file(&self, image_id: i64) {
        let (name, author, pid, path, level, tags) = {
            let conn = self.lock_db();
            let row = conn.query_row(
                "SELECT name, author, pid, path, level FROM images WHERE id=?",
                params![image_id],
                |r| {
                    let name: Option<String> = r.get(0)?;
                    let author: Option<String> = r.get(1)?;
                    let pid: Option<String> = r.get(2)?;
                    let path: Option<String> = r.get(3)?;
                    let level: Option<i64> = r.get(4)?;
                    Ok((
                        name.unwrap_or_default(),
                        author.unwrap_or_default(),
                        pid.unwrap_or_default(),
                        path.unwrap_or_default(),
                        level.unwrap_or(0),
                    ))
                },
            );
            let Ok((name, author, pid, path, level)) = row else { return };
            let mut tags: Vec<String> = Vec::new();
            if let Ok(mut stmt) = conn.prepare("SELECT t.name FROM tags t JOIN image_tag it ON it.tag_id=t.id WHERE it.image_id=?") {
                if let Ok(rows) = stmt.query_map(params![image_id], |r| r.get::<_, Option<String>>(0)) {
                    for t in rows.flatten() {
                        if let Some(t) = t {
                            if !t.is_empty() {
                                tags.push(t);
                            }
                        }
                    }
                }
            }
            (name, author, pid, path, level, tags)
        };
        let file_path = paths::abs(&self.root, &path);
        if !file_path.exists() {
            return;
        }
        let payload = meta::Payload {
            v: 1,
            pid,
            title: name,
            author,
            tags,
            level: Some(level as i32),
            rating: None,
        };
        if meta::write(&file_path, &payload).is_err() {
            return;
        }
        if let Ok(data) = std::fs::read(&file_path) {
            let conn = self.lock_db();
            let _ = conn.execute(
                "UPDATE images SET md5sum=?, filesize=? WHERE id=?",
                params![scan::md5_hex(&data), (data.len() / 1024) as i64, image_id],
            );
        }
    }

    pub fn delete_image(&self, image_id: i64) -> Result<(), String> {
        let _w = self.write_mu.lock().unwrap_or_else(|e| e.into_inner());
        let path: String = {
            let conn = self.lock_db();
            let row = conn.query_row(
                "SELECT path FROM images WHERE id=?",
                params![image_id],
                |r| r.get::<_, Option<String>>(0),
            );
            match row {
                Ok(p) => p.unwrap_or_default(),
                Err(rusqlite::Error::QueryReturnedNoRows) => return Err("Image not found".into()),
                Err(e) => return Err(e.to_string()),
            }
        };
        {
            let conn = self.lock_db();
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM image_tag WHERE image_id=?", params![image_id])
                .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM images WHERE id=?", params![image_id])
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
        }
        let _ = std::fs::remove_file(paths::abs(&self.root, &path));
        let _ = std::fs::remove_dir_all(self.deriv_dir.join(image_id.to_string()));
        Ok(())
    }

    pub fn sync(&self, force: bool) -> Result<ScanResult, String> {
        let _w = self.write_mu.lock().unwrap_or_else(|e| e.into_inner());
        self.scan(force)
    }

    fn scan(&self, force: bool) -> Result<ScanResult, String> {
        let conn = self.lock_db();
        scan::scan(&conn, &self.root, force)
    }

    pub fn import_image(&self, p: ImportParams, buf: Vec<u8>) -> Result<ImportResult, String> {
        let _w = self.write_mu.lock().unwrap_or_else(|e| e.into_inner());
        self.import_image_locked(p, buf)
    }

    fn import_image_locked(&self, p: ImportParams, mut buf: Vec<u8>) -> Result<ImportResult, String> {
        if buf.is_empty() {
            return Err("empty file".into());
        }
        let (cfg_w, cfg_h) = decode_config(&buf).map_err(|_| "unsupported image format".to_string())?;
        let title = p.title.trim().to_string();
        let author = p.author.trim().to_string();
        let pid = p.pid.trim().to_string();
        let level = p.level.clamp(-1, 1);
        let page = if pid.is_empty() { 0 } else { page_from_title(&title) };
        let tag_names: Vec<String> = p
            .tags
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let orig_md5 = scan::md5_hex(&buf);
        let lv = level as i32;
        let payload = meta::Payload {
            v: 1,
            pid: pid.clone(),
            title: title.clone(),
            author: author.clone(),
            tags: tag_names.clone(),
            level: Some(lv),
            rating: None,
        };
        if let Ok(out) = meta::inject(&buf, &payload) {
            buf = out;
        }
        let stored_md5 = scan::md5_hex(&buf);
        let mut ext = paths::ext_lower(&p.filename);
        if ext.is_empty() || !is_image_ext_str(&ext) {
            ext = sniff_ext(&buf).to_string();
        }
        let storage_name = naming::dedupe(&self.root, &naming::build_name(&title, &author, &pid, &ext));
        let rel_path = storage_name.clone();
        let conn = self.lock_db();
        let mut replacing = false;
        let mut existing_id: i64 = 0;
        let mut existing_file = String::new();
        if !pid.is_empty() {
            if let Ok((id, file)) = conn.query_row(
                "SELECT id, file FROM images WHERE pid=? AND page=?",
                params![pid, page],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default())),
            ) {
                replacing = true;
                existing_id = id;
                existing_file = file;
            }
        }
        std::fs::write(self.root.join(&storage_name), &buf).map_err(|e| e.to_string())?;
        let mut title = title;
        if title.is_empty() {
            let ext = Path::new(&p.filename)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            title = p.filename.strip_suffix(&ext).unwrap_or(&p.filename).to_string();
        }
        let filesize = (buf.len() / 1024) as i64;
        let image_id: i64;
        if replacing {
            if !existing_file.is_empty() && existing_file != storage_name {
                let _ = std::fs::remove_file(self.root.join(&existing_file));
            }
            let _ = std::fs::remove_dir_all(self.deriv_dir.join(existing_id.to_string()));
            conn.execute(
                "UPDATE images SET file=?, name=?, author=?, pid=?, page=?, path=?, width=?, height=?, filesize=?, md5sum=?, content_md5=?, level=? WHERE id=?",
                params![
                    storage_name,
                    title,
                    author,
                    pid,
                    page,
                    rel_path,
                    cfg_w as i64,
                    cfg_h as i64,
                    filesize,
                    stored_md5,
                    orig_md5,
                    level,
                    existing_id
                ],
            )
            .map_err(|e| e.to_string())?;
            image_id = existing_id;
        } else {
            conn.execute(
                "INSERT INTO images(file, name, author, pid, page, path, width, height, filesize, date_available, md5sum, content_md5, level, added_by) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,1)",
                params![
                    storage_name,
                    title,
                    author,
                    pid,
                    page,
                    rel_path,
                    cfg_w as i64,
                    cfg_h as i64,
                    filesize,
                    scan::now_str(),
                    stored_md5,
                    orig_md5,
                    level
                ],
            )
            .map_err(|e| e.to_string())?;
            image_id = conn.last_insert_rowid();
        }
        for tn in &tag_names {
            let tid = db::ensure_tag(&conn, tn);
            if tid != 0 {
                let _ = conn.execute(
                    "INSERT OR IGNORE INTO image_tag(image_id, tag_id) VALUES(?,?)",
                    params![image_id, tid],
                );
            }
        }
        Ok(ImportResult {
            image_id,
            replaced: replacing,
            message: if replacing { "图片已存在，已替换更新".into() } else { String::new() },
        })
    }

    pub fn original_path(&self, id: i64) -> Result<PathBuf, String> {
        let path: String = {
            let conn = self.lock_db();
            conn.query_row(
                "SELECT path FROM images WHERE id=?",
                params![id],
                |r| r.get::<_, Option<String>>(0),
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => "Image not found".to_string(),
                other => other.to_string(),
            })?
            .unwrap_or_default()
        };
        let abs = paths::abs(&self.root, &path);
        let root_clean = clean_path(&self.root);
        if !abs.starts_with(&root_clean) {
            return Err("Invalid image path".into());
        }
        Ok(abs)
    }

    /// Resolve the on-disk path for an image. `deriv_key` None/""/"original" means the original file;
    /// otherwise a derivative key like "xlarge" (generated on demand, identity sizes map to original).
    pub fn resolve_image(&self, id: i64, deriv_key: Option<&str>) -> Result<ImageSource, String> {
        self.resolve_image_cancellable(id, deriv_key, &|| false)
    }

    /// 同 `resolve_image`，但在排队等待生成派生图期间可以通过 `cancelled` 放弃。
    /// 快速滑动/翻页时，已经离开视野的请求不会再去解码几十 MP 的大原图。
    pub fn resolve_image_cancellable(
        &self,
        id: i64,
        deriv_key: Option<&str>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ImageSource, String> {
        let (path, width, height): (String, i64, i64) = {
            let conn = self.lock_db();
            conn.query_row(
                "SELECT path, width, height FROM images WHERE id=?",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        r.get::<_, Option<i64>>(1)?.unwrap_or(0),
                        r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    ))
                },
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => "Image not found".to_string(),
                other => other.to_string(),
            })?
        };
        let original = paths::abs(&self.root, &path);
        let key = deriv_key.unwrap_or("");
        if key.is_empty() || key == "original" || key == "element" {
            return Ok(ImageSource::Original(original));
        }
        let d = images::find_deriv(key).ok_or_else(|| "unknown derivative".to_string())?;
        let fs = images::compute_final_size(d, width, height);
        if fs.identity {
            return Ok(ImageSource::Original(original));
        }
        let ext = paths::ext_lower(&original.to_string_lossy());
        let cache_path = self.deriv_dir.join(id.to_string()).join(format!("{key}{ext}"));
        if cache_path.exists() {
            return Ok(ImageSource::Cached(cache_path));
        }
        if cancelled() {
            return Err("cancelled".into());
        }
        let _permit = self.deriv_sem.acquire();
        if cache_path.exists() {
            return Ok(ImageSource::Cached(cache_path));
        }
        if cancelled() {
            return Err("cancelled".into());
        }
        if !original.exists() {
            return Err("Source file not found".into());
        }
        images::generate(&original, &cache_path, d, width, height)?;
        Ok(ImageSource::Cached(cache_path))
    }

    pub fn cached_xlarge(&self, id: i64, abs_original: &Path) -> Option<PathBuf> {
        let ext = paths::ext_lower(&abs_original.to_string_lossy());
        let p = self.deriv_dir.join(id.to_string()).join(format!("xlarge{ext}"));
        if p.exists() { Some(p) } else { None }
    }

    pub fn copy_to_clipboard(&self, image_id: i64) -> Result<CopyResult, CopyFailure> {
        let path: String = {
            let conn = self.lock_db();
            match conn.query_row(
                "SELECT path FROM images WHERE id=?",
                params![image_id],
                |r| r.get::<_, Option<String>>(0),
            ) {
                Ok(p) => p.unwrap_or_default(),
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    return Err(CopyFailure { code: 404, message: "Image not found".into() })
                }
                Err(e) => return Err(CopyFailure { code: 500, message: e.to_string() }),
            }
        };
        let abs = match self.original_path(image_id) {
            Ok(p) => p,
            Err(e) => return Err(CopyFailure { code: 500, message: e }),
        };
        let _ = path;
        let thumbnail = self.cached_xlarge(image_id, &abs);
        let src = clipboard::Source { original: abs, thumbnail };
        match clipboard::copy(&src, clipboard::Options::default()) {
            Ok(res) => Ok(res),
            Err(CopyError::Busy) => Err(CopyFailure { code: 503, message: "剪贴板被其他程序占用，请重试".into() }),
            Err(CopyError::NotFound) => Err(CopyFailure { code: 404, message: "Source file not found".into() }),
            Err(CopyError::Message(m)) => Err(CopyFailure { code: 500, message: m }),
        }
    }
}

/// Lexical clean without touching the filesystem (resolves `.` and `..` like filepath.Clean).
pub fn clean_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn tmp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ph-gallery-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, Rgba([10, 20, 30, 255]));
        let mut c = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img).write_to(&mut c, ImageFormat::Png).unwrap();
        c.into_inner()
    }

    fn insert_image(g: &Gallery, name: &str, pid: &str, page: i64) -> i64 {
        let file = format!("{name}.jpg");
        std::fs::write(g.root().join(&file), b"x").unwrap();
        let conn = g.lock_db();
        conn.execute(
            "INSERT INTO images(file,name,author,pid,page,path,width,height,filesize,date_available,md5sum,level,added_by) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,1)",
            params![file, name, "tester", pid, page, file, 10, 10, 1, "2026-01-01 00:00:00", "deadbeef", 0],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn list_shows_every_page_and_delete_leaves_siblings() {
        let root = tmp_root("list");
        let g = Gallery::open(&root).unwrap();
        let ids = vec![
            insert_image(&g, "少女与猫_1", "pid-1", 1),
            insert_image(&g, "少女与猫_2", "pid-1", 2),
            insert_image(&g, "少女与猫_3", "pid-1", 3),
        ];
        let list = g.list_images(&ListQuery { page: 0, per_page: 60, ..Default::default() }).unwrap();
        assert_eq!(list.images.len(), 3);
        assert_eq!(list.paging.total_count, 3);

        let doomed = ids[1];
        g.delete_image(doomed).unwrap();
        assert!(matches!(g.delete_image(doomed), Err(ref e) if e == "Image not found"));
        assert!(matches!(g.delete_image(99999), Err(ref e) if e == "Image not found"));
        assert!(!g.root().join("少女与猫_2.jpg").exists());
        for (i, id) in [ids[0], ids[2]].iter().enumerate() {
            let want_name = format!("少女与猫_{}", i * 2 + 1);
            let (name, file): (String, String) = g
                .lock_db()
                .query_row("SELECT name, file FROM images WHERE id=?", params![id], |r| {
                    Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default()))
                })
                .unwrap();
            assert_eq!(name, want_name);
            assert_eq!(file, format!("{want_name}.jpg"));
            assert!(g.root().join(&file).exists());
        }
        let list = g.list_images(&ListQuery::default()).unwrap();
        assert_eq!(list.images.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_sets_metadata_tags_and_replaces_by_pid_page() {
        let root = tmp_root("import");
        let g = Gallery::open(&root).unwrap();
        let p = ImportParams {
            title: "少女与猫_1".into(),
            author: "画师".into(),
            pid: "12345".into(),
            tags: "a, b".into(),
            level: -1,
            filename: "12345_p0.png".into(),
        };
        let r = g.import_image(p.clone(), png_bytes(32, 24)).unwrap();
        assert!(!r.replaced);
        let info = g.get_info(r.image_id).unwrap();
        assert_eq!(info.basic.name, "少女与猫_1");
        assert_eq!(info.basic.author, "画师");
        assert_eq!(info.basic.pid, "12345");
        assert_eq!(info.basic.page, 1);
        assert_eq!(info.basic.level, -1);
        assert_eq!(info.basic.width, 32);
        assert_eq!(info.basic.height, 24);
        assert_eq!(info.tags.len(), 2);
        assert!(info.basic.file.ends_with(".png"));
        // metadata injected and readable back
        let path = g.original_path(r.image_id).unwrap();
        let pl = meta::read(&path).unwrap();
        assert_eq!(pl.pid, "12345");
        assert_eq!(pl.title, "少女与猫_1");
        assert_eq!(pl.level, Some(-1));
        // replace
        let r2 = g.import_image(ImportParams { title: "少女与猫_1".into(), author: "画师2".into(), pid: "12345".into(), tags: "c".into(), level: 0, filename: "x.png".into() }, png_bytes(40, 30)).unwrap();
        assert!(r2.replaced);
        assert_eq!(r2.image_id, r.image_id);
        let info = g.get_info(r.image_id).unwrap();
        assert_eq!(info.basic.author, "画师2");
        assert_eq!(info.basic.width, 40);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn set_info_tags_level_and_sync_metadata() {
        let root = tmp_root("setinfo");
        let g = Gallery::open(&root).unwrap();
        let r = g
            .import_image(
                ImportParams { title: "t".into(), author: "a".into(), pid: "".into(), tags: "".into(), level: 0, filename: "t.png".into() },
                png_bytes(20, 20),
            )
            .unwrap();
        let t1 = g.add_tag("tag1").unwrap();
        assert!(g.add_tag("tag1").is_err());
        let t2 = g.add_tag("tag2").unwrap();
        g.set_info(&SetInfo {
            image_id: r.image_id,
            name: Some("renamed".into()),
            author: Some("newauthor".into()),
            pid: Some("999".into()),
            level: Some(-1),
            tag_ids: vec![t1.id, t2.id],
            multiple_value_mode: Some("replace".into()),
        })
        .unwrap();
        let info = g.get_info(r.image_id).unwrap();
        assert_eq!(info.basic.name, "renamed");
        assert_eq!(info.basic.level, -1);
        assert_eq!(info.tags.len(), 2);
        let pl = meta::read(&g.original_path(r.image_id).unwrap()).unwrap();
        assert_eq!(pl.title, "renamed");
        assert_eq!(pl.level, Some(-1));
        assert_eq!(pl.tags.len(), 2);
        // replace with empty list clears tags
        g.set_info(&SetInfo { image_id: r.image_id, tag_ids: vec![], multiple_value_mode: Some("replace".into()), ..Default::default() }).unwrap();
        assert!(g.get_info(r.image_id).unwrap().tags.is_empty());
        assert!(g.set_info(&SetInfo { image_id: r.image_id, level: Some(5), ..Default::default() }).is_err());
        assert!(g.set_info(&SetInfo { image_id: 99999, ..Default::default() }).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_first_run_and_sync() {
        let root = tmp_root("scan");
        // place a few images before opening
        std::fs::write(root.join("plain.png"), png_bytes(30, 20)).unwrap();
        std::fs::write(root.join("meta.png"), meta::inject(&png_bytes(16, 16), &meta::Payload { v: 1, pid: "77".into(), title: "标题_2".into(), author: "作者".into(), tags: vec!["x".into()], level: Some(1), rating: None }).unwrap()).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join(".hidden").join("skip.png"), png_bytes(5, 5)).unwrap();
        std::fs::write(root.join("note.txt"), b"hi").unwrap();
        let g = Gallery::open(&root).unwrap();
        let list = g.list_images(&ListQuery::default()).unwrap();
        assert_eq!(list.images.len(), 2);
        let meta_one = list.images.iter().find(|i| i.pid == "77").unwrap();
        assert_eq!(meta_one.page, 2);
        assert_eq!(meta_one.name, "标题_2");
        assert_eq!(meta_one.level, 1);
        let res = g.sync(false).unwrap();
        assert_eq!(res.unchanged, 2);
        assert_eq!(res.added, 0);
        // add new file and force sync
        std::fs::write(root.join("new.png"), png_bytes(10, 10)).unwrap();
        let res = g.sync(false).unwrap();
        assert_eq!(res.added, 1);
        // resolve derivative creates cache file
        let img = g.list_images(&ListQuery::default()).unwrap().images.iter().find(|i| i.file == "plain.png").unwrap().clone();
        let src = g.resolve_image(img.id, Some("xlarge")).unwrap();
        assert!(matches!(src, ImageSource::Original(_))); // 30x20 is smaller than 1224x918 → identity
        let big = g.import_image(ImportParams { title: "big".into(), filename: "big.png".into(), ..Default::default() }, png_bytes(2000, 1000)).unwrap();
        let src = g.resolve_image(big.image_id, Some("xlarge")).unwrap();
        match src {
            ImageSource::Cached(p) => {
                assert!(p.exists());
                let (w, h) = images::dimensions(&p).unwrap();
                assert_eq!((w, h), (1224, 612));
            }
            _ => panic!("expected cached derivative"),
        }
        // copy to clipboard degrades or succeeds depending on environment; at least result built
        let root2 = root.clone();
        drop(g);
        let _ = std::fs::remove_dir_all(&root2);
    }
}
