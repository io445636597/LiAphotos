use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::gallery::{Gallery, ImportParams};
use crate::settings;

use super::client::{Client, PixivError};
use super::event::{EventSink, ImportProgress, PixivEvent};
use super::follow::{self, FollowService, ListResult as FollowList};
use super::netx;
use super::progress::{Entry, ProgressStore, State as ProgressState};
use super::sched::{Config as SchedConfig, Scheduler};
use super::store::{Filter, Full, Snapshot, Store};
use super::urls::{self, Tier};
use super::{source, types};

pub struct PixivService {
    client: Arc<Client>,
    store: Arc<Store>,
    sched: Arc<Scheduler>,
    follow: Arc<FollowService>,
    progress: ProgressStore,
    gallery: Mutex<Option<Arc<Gallery>>>,
    events: EventSink,
    self_id: String,
    stopped: AtomicBool,
    job_seq: AtomicU64,
}

fn same_filter(a: &Filter, b: &Filter) -> bool {
    a.min_bookmark_rate == b.min_bookmark_rate
        && a.min_bookmarks == b.min_bookmarks
        && a.max_pages == b.max_pages
}

impl PixivService {
    pub fn start(
        token: &str,
        gallery: Option<Arc<Gallery>>,
        events: EventSink,
    ) -> Result<Arc<PixivService>, String> {
        let token = token.trim();
        if token.is_empty() {
            return Err("未配置 PIXIV_REFRESH_TOKEN".into());
        }
        netx::init();
        netx::preflight_check().map_err(|e| format!("{e}（请确认代理软件（如 Clash）已启动）"))?;
        let client = Arc::new(Client::new(token));
        client.ensure_token().map_err(|e| format!("Pixiv 认证失败: {e}"))?;
        let self_id = client.user_id();
        let store = Arc::new(Store::new());
        let sched = Arc::new(Scheduler::new(
            client.clone(),
            store.clone(),
            events.clone(),
            SchedConfig::default(),
        ));
        if !self_id.is_empty() {
            sched.set_self(&self_id);
        }
        let follow = Arc::new(FollowService::new(client.clone(), sched.clone(), self_id.clone()));
        let svc = Arc::new(PixivService {
            client,
            store,
            sched,
            follow,
            progress: ProgressStore::new_loaded(),
            gallery: Mutex::new(gallery),
            events,
            self_id,
            stopped: AtomicBool::new(false),
            job_seq: AtomicU64::new(0),
        });
        let runner = svc.clone();
        std::thread::Builder::new()
            .name("pixiv-sched".into())
            .spawn(move || runner.sched.run())
            .map_err(|e| format!("启动 Pixiv 调度线程失败: {e}"))?;
        svc.sched.set_active(source::default_source().key, 0);
        Ok(svc)
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.sched.stop();
    }

    pub fn self_id(&self) -> &str {
        &self.self_id
    }

    pub fn set_gallery(&self, g: Option<Arc<Gallery>>) {
        *self.gallery.lock().unwrap_or_else(|e| e.into_inner()) = g;
    }

    fn gallery(&self) -> Option<Arc<Gallery>> {
        self.gallery.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn sources() -> &'static [source::Source] {
        &source::ALL
    }

    pub fn snapshot(&self, key: &str) -> Snapshot {
        self.store.snapshot(key)
    }

    pub fn set_active(&self, key: &str, page: i32) -> Snapshot {
        self.sched.set_active(key, page);
        self.store.snapshot(key)
    }

    pub fn reset(&self, key: &str) -> Snapshot {
        self.sched.reset(key);
        self.store.snapshot(key)
    }

    pub fn filter(&self) -> Filter {
        self.sched.filter()
    }

    pub fn set_filter(
        &self,
        min_bookmark_rate: Option<f64>,
        min_bookmarks: Option<i64>,
        max_pages: Option<i32>,
    ) -> Filter {
        let mut f = self.sched.filter();
        let mut changed = false;
        if let Some(r) = min_bookmark_rate {
            let r = if r.is_nan() { 0.0 } else { r.clamp(0.0, 1.0) };
            if r != f.min_bookmark_rate {
                f.min_bookmark_rate = r;
                changed = true;
            }
        }
        if let Some(b) = min_bookmarks {
            let b = b.max(0);
            if b != f.min_bookmarks {
                f.min_bookmarks = b;
                changed = true;
            }
        }
        if let Some(p) = max_pages {
            let p = p.max(1);
            if p != f.max_pages {
                f.max_pages = p;
                changed = true;
            }
        }
        if changed || !same_filter(&f, &self.sched.filter()) {
            self.sched.set_filter(f);
            for s in source::ALL.iter() {
                if s.kind == source::Kind::Artist || s.key == "bookmarks" {
                    continue;
                }
                self.reset(s.key);
            }
        }
        f
    }

    pub fn set_artist(&self, id: &str) -> Result<Snapshot, String> {
        let id = id.trim();
        if id.is_empty() {
            return Err("画师 ID 不能为空".into());
        }
        if !id.chars().all(|c| c.is_ascii_digit()) {
            return Err("画师 ID 必须是纯数字".into());
        }
        let id: u64 = id.parse().map_err(|_| "画师 ID 必须是纯数字".to_string())?;
        if id == 0 {
            return Err("画师 ID 必须是正整数".into());
        }
        self.sched.set_artist(&id.to_string());
        Ok(self.reset("artist"))
    }

    pub fn artist_id(&self) -> String {
        settings::load().artist_id.trim().to_string()
    }

    pub fn detail(&self, id: i64) -> Option<Full> {
        self.store.find_by_id(id).map(|(_, f)| f)
    }

    pub fn bookmark(&self, illust_id: i64, bookmarked: bool) -> Result<(), String> {
        let err_emit = |msg: &str| {
            (self.events)(PixivEvent::BookmarkUnavailable { message: msg.to_string() });
        };
        if !self.sched.acquire() {
            return Err("已停止".into());
        }
        let res = if bookmarked {
            self.client.bookmark_add(illust_id, "public")
        } else {
            self.client.bookmark_delete(illust_id)
        };
        match res {
            Ok(()) => {
                self.store.mark_bookmarked(illust_id, bookmarked);
                (self.events)(PixivEvent::Bookmark { illust_id, bookmarked });
                Ok(())
            }
            Err(e) => {
                self.sched.penalize(&e);
                if e.is_denied() {
                    let msg = "当前 refresh_token 无收藏权限";
                    err_emit(msg);
                    Err(msg.into())
                } else if e.is_rate_limited() {
                    Err("被 Pixiv 限流，请稍后再试".into())
                } else {
                    Err(e.to_string())
                }
            }
        }
    }

    pub fn follow(&self, user_id: i64, name: &str) -> Result<(), String> {
        if !self.self_id.is_empty() && self.self_id == user_id.to_string() {
            return Err("不能关注自己".into());
        }
        if !self.sched.acquire() {
            return Err("已停止".into());
        }
        match self.client.follow_add(user_id, "public") {
            Ok(()) => {
                self.store.mark_followed(user_id, true);
                self.follow.note_followed(user_id, name);
                (self.events)(PixivEvent::Follow { user_id, following: true });
                Ok(())
            }
            Err(e) => {
                self.sched.penalize(&e);
                if e.is_denied() {
                    let msg = "当前 refresh_token 无关注权限";
                    (self.events)(PixivEvent::FollowUnavailable { message: msg.to_string() });
                    Err(msg.into())
                } else if e.is_rate_limited() {
                    Err("被 Pixiv 限流，请稍后再试".into())
                } else {
                    Err(e.to_string())
                }
            }
        }
    }

    pub fn unfollow(&self, user_id: i64) -> Result<(), String> {
        if !self.sched.acquire() {
            return Err("已停止".into());
        }
        match self.client.follow_delete(user_id) {
            Ok(()) => {
                self.store.mark_followed(user_id, false);
                self.follow.note_unfollowed(user_id);
                (self.events)(PixivEvent::Follow { user_id, following: false });
                Ok(())
            }
            Err(e) => {
                self.sched.penalize(&e);
                if e.is_denied() {
                    let msg = "当前 refresh_token 无关注权限";
                    (self.events)(PixivEvent::FollowUnavailable { message: msg.to_string() });
                    Err(msg.into())
                } else if e.is_rate_limited() {
                    Err("被 Pixiv 限流，请稍后再试".into())
                } else {
                    Err(e.to_string())
                }
            }
        }
    }

    pub fn following_list(&self, force: bool) -> Result<FollowList, String> {
        self.follow
            .list(force)
            .map_err(|e| format!("关注列表加载失败: {e}"))
    }

    pub fn following_more(&self) -> Result<FollowList, String> {
        self.follow
            .load_more()
            .map_err(|e| format!("关注列表加载失败: {e}"))
    }

    pub fn import_illust(self: &Arc<Self>, id: i64) -> Result<i32, String> {
        let Some((_, full)) = self.store.find_by_id(id) else {
            return Err(format!("未找到作品 {id}（可能已切换数据源）"));
        };
        let pages = full.pages.max(1);
        let svc = self.clone();
        let job_id = format!("imp_{id}_{}", self.job_seq.fetch_add(1, Ordering::SeqCst) + 1);
        std::thread::Builder::new()
            .name(format!("pixiv-import-{id}"))
            .spawn(move || svc.import_worker(job_id, full, pages))
            .map_err(|e| format!("启动导入线程失败: {e}"))?;
        Ok(pages)
    }

    fn emit_import(&self, job_id: &str, illust_id: i64, title: &str, state: &str, done: i32, total: i32, message: &str) {
        (self.events)(PixivEvent::Import {
            import: ImportProgress {
                job_id: job_id.to_string(),
                illust_id,
                title: title.to_string(),
                state: state.to_string(),
                done,
                total,
                message: message.to_string(),
            },
        });
    }

    fn import_worker(self: Arc<Self>, job_id: String, full: Full, pages: i32) {
        let id = full.id;
        let title = full.title.clone();
        let mut ok = 0i32;
        for p in 0..pages {
            if self.stopped.load(Ordering::SeqCst) {
                return;
            }
            self.emit_import(&job_id, id, &title, "running", p, pages, &format!("导入中 {}/{}…", p + 1, pages));
            let replaced = match self.import_page(&full, p) {
                Ok(r) => r,
                Err(e) => {
                    self.emit_import(&job_id, id, &title, "fail", p, pages, &format!("第 {} 页失败：{e}", p + 1));
                    return;
                }
            };
            ok += 1;
            if replaced {
                self.emit_import(
                    &job_id,
                    id,
                    &title,
                    "running",
                    ok,
                    pages,
                    &format!("第 {} 页已更新（库中已有）", p + 1),
                );
            }
        }
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let msg = if ok == 1 { "已导入 1 张".to_string() } else { format!("已导入 {ok} 张") };
        self.emit_import(&job_id, id, &title, "ok", ok, pages, &msg);
    }

    fn import_page(&self, full: &Full, p: i32) -> Result<bool, String> {
        let id = full.id;
        let url = self
            .store
            .resolve_url_by_id(id, p, Tier::Orig)
            .ok_or_else(|| format!("拿不到第 {} 页的原图地址", p + 1))?;
        let resp = netx::request(
            "GET",
            &url,
            &[("Referer", urls::IMAGE_REFERER), ("User-Agent", urls::IMAGE_UA)],
            None,
            Duration::from_secs(600),
        )
        .map_err(|e| format!("下载失败: {e}"))?;
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(format!("下载返回 {status}"));
        }
        let data = resp.bytes().map(|b| b.to_vec()).map_err(|e| format!("读取下载内容失败: {e}"))?;
        let mut ext = std::path::Path::new(&url)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_default();
        if ext.is_empty() || ext.len() > 5 {
            ext = ".jpg".into();
        }
        let Some(gallery) = self.gallery() else {
            return Err("图库导入器未初始化".into());
        };
        let params = ImportParams {
            title: urls::page_title(&full.title, p),
            author: full.author.clone(),
            pid: id.to_string(),
            tags: full.tags.join(","),
            level: urls::level_from_restrict(full.restrict) as i64,
            filename: format!("{id}_p{p}{ext}"),
        };
        match gallery.import_image(params, data) {
            Ok(r) => Ok(r.replaced),
            Err(e) => Err(e),
        }
    }

    pub fn fetch_image(&self, id: i64, page: i32, tier_key: &str) -> Result<Vec<u8>, String> {
        let tier = urls::parse_tier(tier_key);
        let url = self
            .store
            .resolve_url_by_id(id, page, tier)
            .ok_or_else(|| "未找到图片地址".to_string())?;
        let parsed = url::Url::parse(&url).map_err(|_| "非法的图片来源".to_string())?;
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if !matches!(host.as_str(), "i.pximg.net" | "i.pixiv.cat" | "i.pixiv.re") {
            return Err("非法的图片来源".into());
        }
        let timeout = if tier == Tier::Orig { 300 } else { 30 };
        let resp = netx::request(
            "GET",
            &url,
            &[("Referer", urls::IMAGE_REFERER), ("User-Agent", urls::IMAGE_UA)],
            None,
            Duration::from_secs(timeout),
        )
        .map_err(|e| format!("图片请求失败: {e}"))?;
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(format!("图片服务返回 {status}"));
        }
        resp.bytes().map(|b| b.to_vec()).map_err(|e| format!("读取图片失败: {e}"))
    }

    pub fn get_progress(&self) -> ProgressState {
        self.progress.get()
    }

    pub fn save_progress(&self, source: &str, page: i32, scroll: f64, page_top: f64, artist_id: &str) -> ProgressState {
        self.progress.set(
            source,
            Entry { page, scroll, page_top, artist_id: artist_id.to_string() },
        )
    }
}

/// Load the configured gallery (if PHOTOHUB_LIBRARY points at an existing library root).
pub fn open_configured_gallery() -> Option<Arc<Gallery>> {
    let s = settings::load();
    let root = settings::library_from_env_or_settings(&s)?;
    let path = PathBuf::from(root);
    if !path.join(".photohub").is_dir() {
        return None;
    }
    Gallery::open(&path).ok()
}

pub fn resolve_token() -> String {
    std::env::var("PIXIV_REFRESH_TOKEN").unwrap_or_default().trim().to_string()
}

pub fn fmt_err(e: PixivError) -> String {
    e.to_string()
}

pub fn source_by_key(key: &str) -> Option<&'static source::Source> {
    source::by_key(key)
}

pub fn illust_ratio(i: &types::Illust) -> f64 {
    i.recommend_ratio()
}

pub const FOLLOW_PAGE_SIZE: i32 = follow::PAGE_SIZE;
