use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::slider::{Slider, SliderState, SliderValue};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use gpui_kit::{Context, FontWeight, MouseButton, SharedString, Subscription, Window};

use photohub_core::pixiv::auth;
use photohub_core::pixiv::event::PixivEvent;
use photohub_core::pixiv::follow::{Artist, ListResult};
use photohub_core::pixiv::progress::Entry;
use photohub_core::pixiv::protocol;
use photohub_core::pixiv::service::{open_configured_gallery, resolve_token};
use photohub_core::pixiv::source::{self, Group, Source};
use photohub_core::pixiv::store::{Full, Lite, Snapshot};
use photohub_core::pixiv::PixivService;
use photohub_core::settings::{self, Settings};

use crate::app::{AppView, Page, Restore};
use crate::images::{queue_load, ImgState};
use crate::messages::UiMsg;
use crate::util::*;
use crate::theme::*;
use crate::ui::{code_span as code_span_p, notice_box as notice_box_p, pill};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixivPhase {
    Checking,
    Login,
    Ready,
}

pub struct PvPreview {
    pub items: Vec<Lite>,
    pub index: usize,
    pub page: i32,
    pub scale: f32,
    pub dx: f32,
    pub dy: f32,
    pub drag_start: Option<(f32, f32, f32, f32)>,
    pub moved: bool,
    pub suppress_click: bool,
    pub hover_left: f32,
    pub hover_right: f32,
    pub top_hover: bool,
    pub use_orig: bool,
    pub orig_tried: Option<(i64, i32)>,
    pub orig_pending: Option<(i64, i32)>,
}

impl PvPreview {
    fn new(items: Vec<Lite>, index: usize) -> Self {
        PvPreview {
            items,
            index,
            page: 0,
            scale: 1.0,
            dx: 0.0,
            dy: 0.0,
            drag_start: None,
            moved: false,
            suppress_click: false,
            hover_left: 0.0,
            hover_right: 0.0,
            top_hover: false,
            use_orig: false,
            orig_tried: None,
            orig_pending: None,
        }
    }

    pub fn current(&self) -> Option<&Lite> {
        self.items.get(self.index)
    }
}

pub struct PixivUi {
    pub phase: PixivPhase,
    pub startup_message: String,
    pub svc: Option<Arc<PixivService>>,
    pub sources: Vec<Source>,
    pub current_source: String,
    pub tier: String,
    pub lite: Vec<Lite>,
    pub full: HashMap<i64, Full>,
    pub extra: HashMap<i64, Full>,
    pub extra_order: Vec<i64>,
    pub focus: i32,
    pub error: String,
    pub bookmarkable: bool,
    pub followable: bool,
    pub throttle_text: String,
    pub throttle_until: Option<Instant>,
    pub filter_rate: f64,
    pub filter_min_bookmarks: i64,
    pub filter_max_pages: i32,
    pub artist_id: String,
    pub artist: Entity<InputState>,
    pub artist_err: String,
    pub following: Vec<Artist>,
    pub following_loading: bool,
    pub following_error: String,
    pub following_has_more: bool,
    pub switching: bool,
    pub gen_of: HashMap<String, i32>,
    pub progress_source: String,
    pub progress_by_source: BTreeMap<String, Entry>,
    pub restore_token_counter: u64,
    pub applied_restore_token: u64,
    pub restore_pending: bool,
    pub restore: Option<Restore>,
    pub restore_active: bool,
    pub restore_target: f64,
    pub last_programmatic_top: f32,
    pub last_restore_max: f64,
    pub last_page_reported: i32,
    pub save_pending_at: Option<Instant>,
    pub focus_pending_page: Option<i32>,
    pub focus_timer_at: Option<Instant>,
    pub scroll: gpui_kit::ScrollHandle,
    pub last_scroll_top: f32,
    pub layout: MasonryLayout,
    pub last_layout_height: f32,
    pub last_items_len: usize,
    pub show_filter: bool,
    pub show_artist: bool,
    pub filter_min: Entity<InputState>,
    pub rate_slider: Entity<SliderState>,
    pub rate_sub: Option<Subscription>,
    pub login_text: Entity<TextareaState>,
    pub login_url: String,
    pub login_loading_url: bool,
    pub login_session: Option<(String, Instant)>,
    pub login_busy: bool,
    pub login_error: String,
    pub login_notice: String,
    pub login_warning: String,
    pub capture_enabled: bool,
    pub capture_busy: bool,
    pub capture_error: String,
    pub login_ready_at: Option<Instant>,
    pub pending_rate_val: Option<f32>,
    pub pending_filter_min: Option<String>,
    pub pending_artist_val: Option<String>,
    pub pending_clear_login_text: bool,
    pub preview: Option<PvPreview>,
    pub _artist_sub: Option<Subscription>,
}

impl PixivUi {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        _tx: std::sync::mpsc::Sender<UiMsg>,
        tier: String,
        artist_id: String,
        artist: Entity<InputState>,
        artist_sub: Option<Subscription>,
        filter_min: Entity<InputState>,
        rate_slider: Entity<SliderState>,
        login_text: Entity<TextareaState>,
    ) -> Self {
        PixivUi {
            phase: PixivPhase::Checking,
            startup_message: String::new(),
            svc: None,
            sources: Vec::new(),
            current_source: "day".into(),
            tier,
            lite: Vec::new(),
            full: HashMap::new(),
            extra: HashMap::new(),
            extra_order: Vec::new(),
            focus: 0,
            error: String::new(),
            bookmarkable: true,
            followable: true,
            throttle_text: String::new(),
            throttle_until: None,
            filter_rate: 0.1,
            filter_min_bookmarks: 0,
            filter_max_pages: 3,
            artist_id,
            artist,
            artist_err: String::new(),
            following: Vec::new(),
            following_loading: false,
            following_error: String::new(),
            following_has_more: false,
            switching: false,
            gen_of: HashMap::new(),
            progress_source: String::new(),
            progress_by_source: BTreeMap::new(),
            restore_token_counter: 0,
            applied_restore_token: u64::MAX,
            restore_pending: false,
            restore: None,
            restore_active: false,
            restore_target: 0.0,
            last_programmatic_top: -1.0,
            last_restore_max: -1.0,
            last_page_reported: -1,
            save_pending_at: None,
            focus_pending_page: None,
            focus_timer_at: None,
            scroll: gpui_kit::ScrollHandle::new(),
            last_scroll_top: 0.0,
            layout: MasonryLayout::default(),
            last_layout_height: 0.0,
            last_items_len: 0,
            show_filter: false,
            show_artist: false,
            filter_min,
            rate_slider,
            rate_sub: None,
            login_text,
            login_url: String::new(),
            login_loading_url: false,
            login_session: None,
            login_busy: false,
            login_error: String::new(),
            login_notice: String::new(),
            login_warning: String::new(),
            capture_enabled: false,
            capture_busy: false,
            capture_error: String::new(),
            login_ready_at: None,
            pending_rate_val: None,
            pending_filter_min: None,
            pending_artist_val: None,
            pending_clear_login_text: false,
            preview: None,
            _artist_sub: artist_sub,
        }
    }
}

pub(crate) fn px_key(tier: &str, id: i64, page: i32) -> String {
    format!("px:{tier}:{id}:{page}")
}

fn backup_path() -> std::path::PathBuf {
    settings::config_dir().join("pixiv-protocol-backup.json")
}

fn circle_btn(
    id: impl Into<SharedString>,
    icon: IconName,
    color: u32,
    opacity: f32,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .size(px(26.0))
        .flex_shrink_0()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x0000008c))
        .opacity(opacity)
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0x000000c7)))
        .on_click(on_click)
        .child(Icon::new(icon).with_size(px(14.0)).text_color(rgb(color)))
}

fn glass_pill(
    id: impl Into<SharedString>,
    dim: bool,
    on: bool,
    off: bool,
    on_click: Option<Box<dyn Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static>>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let mut d = div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .text_color(rgb(if on { WARN_AMBER } else if dim { TEXT_FAINT } else { TEXT }))
        .bg(rgb(if on { WARNING_BG } else { BG_SUBTLE }))
        .when(!dim && !off, |d| d.cursor_pointer().hover(|s| s.bg(rgb(BG_HOVER))))
        .when(off, |d| d.opacity(0.45));
    if let Some(h) = on_click {
        d = d.on_click(h);
    }
    d
}

impl AppView {
    pub fn pixiv_update_gallery(&self) {
        if let Some(svc) = &self.pixiv.svc {
            svc.set_gallery(self.gallery.clone());
        }
    }

    // ---------- boot / login ----------

    pub fn boot_pixiv(&mut self, cx: &mut Context<Self>) {
        self.pixiv.phase = PixivPhase::Checking;
        self.pixiv.startup_message.clear();
        self.pixiv.error.clear();
        let tx = self.tx.clone();
        let gallery = self.gallery.clone();
        std::thread::spawn(move || {
            let token = resolve_token();
            let sink_tx = tx.clone();
            let sink: photohub_core::pixiv::EventSink = Arc::new(move |ev| {
                let _ = sink_tx.send(UiMsg::PixivEvent(ev));
            });
            let res = PixivService::start(&token, gallery, sink);
            let _ = tx.send(UiMsg::PixivStarted(res));
        });
        cx.notify();
    }

    pub fn on_pixiv_started(&mut self, res: Result<Arc<PixivService>, String>, cx: &mut Context<Self>) {
        match res {
            Ok(svc) => {
                svc.set_gallery(self.gallery.clone());
                self.pixiv.svc = Some(svc);
                self.pixiv.phase = PixivPhase::Ready;
                self.pixiv.startup_message.clear();
                self.boot_feed(cx);
            }
            Err(e) => {
                self.pixiv.phase = PixivPhase::Login;
                self.pixiv.startup_message = if e == "未配置 PIXIV_REFRESH_TOKEN" {
                    "未检测到 PIXIV_REFRESH_TOKEN 环境变量，请先登录 Pixiv".into()
                } else {
                    e
                };
                self.login_init(cx);
            }
        }
        cx.notify();
    }

    fn login_init(&mut self, cx: &mut Context<Self>) {
        self.pixiv.login_busy = false;
        self.pixiv.login_error.clear();
        self.pixiv.login_notice.clear();
        self.pixiv.login_warning.clear();
        self.pixiv.capture_error.clear();
        self.pixiv.capture_busy = false;
        self.pixiv.login_ready_at = None;
        self.pixiv.capture_enabled = protocol::is_enabled(&exe_path());
        self.load_login_url(cx);
    }

    fn load_login_url(&mut self, cx: &mut Context<Self>) {
        self.pixiv.login_loading_url = true;
        self.pixiv.login_error.clear();
        self.pixiv.login_notice.clear();
        self.pixiv.login_warning.clear();
        match auth::new_session() {
            Ok((verifier, url)) => {
                self.pixiv.login_session = Some((verifier, Instant::now()));
                self.pixiv.login_url = url;
                self.pixiv.login_loading_url = false;
            }
            Err(e) => {
                self.pixiv.login_url.clear();
                self.pixiv.login_loading_url = false;
                self.pixiv.login_error = e;
            }
        }
        cx.notify();
    }

    pub fn submit_login(&mut self, raw: String, cx: &mut Context<Self>) {
        let raw = raw.trim().to_string();
        if raw.is_empty() {
            self.pixiv.login_error = "请先粘贴回调 URL 或 code".into();
            cx.notify();
            return;
        }
        if self.pixiv.login_busy {
            return;
        }
        self.pixiv.login_busy = true;
        self.pixiv.login_error.clear();
        self.pixiv.login_notice.clear();
        self.pixiv.login_warning.clear();
        let sess = self.pixiv.login_session.clone();
        let tx = self.tx.clone();
        let gallery = self.gallery.clone();
        std::thread::spawn(move || {
            let result: Result<(Arc<PixivService>, String), String> = (|| {
                let Some((verifier, started)) = sess else {
                    return Err("登录会话已过期，请重新生成登录链接".into());
                };
                if started.elapsed() > Duration::from_secs(15 * 60) {
                    return Err("登录会话已过期，请重新生成登录链接".into());
                }
                let code = auth::extract_code(&raw)?;
                let token = auth::exchange(&verifier, &code).map_err(|e| e.to_string())?;
                let mut warning = String::new();
                if let Err(e) = auth::persist_token(&token) {
                    warning = format!("写入用户环境变量失败，下次启动需要重新登录: {e}");
                }
                let sink_tx = tx.clone();
                let sink: photohub_core::pixiv::EventSink = Arc::new(move |ev| {
                    let _ = sink_tx.send(UiMsg::PixivEvent(ev));
                });
                let svc = PixivService::start(&token, gallery, sink)
                    .map_err(|e| format!("refresh_token 已保存，但初始化 Pixiv 失败: {e}"))?;
                if let Err(e) = protocol::disable(&backup_path()) {
                    if !warning.is_empty() {
                        warning.push('；');
                    }
                    warning.push_str(&format!("恢复 pixiv:// 协议关联失败: {e}"));
                }
                Ok((svc, warning))
            })();
            let _ = tx.send(UiMsg::LoginDone(result));
        });
        cx.notify();
    }

    pub fn on_login_done(
        &mut self,
        res: Result<(Arc<PixivService>, String), String>,
        cx: &mut Context<Self>,
    ) {
        self.pixiv.login_busy = false;
        match res {
            Ok((svc, warning)) => {
                svc.set_gallery(self.gallery.clone());
                self.pixiv.svc = Some(svc);
                self.pixiv.login_notice = "登录成功，refresh_token 已保存".into();
                self.pixiv.login_warning = warning.clone();
                self.pixiv.login_error.clear();
                self.pixiv.login_ready_at =
                    Some(Instant::now() + if warning.is_empty() { Duration::from_millis(900) } else { Duration::from_millis(2600) });
            }
            Err(e) => {
                self.pixiv.login_error = e;
            }
        }
        cx.notify();
    }

    pub fn pixiv_toggle_capture(&mut self, enable: bool, cx: &mut Context<Self>) {
        if self.pixiv.capture_busy {
            return;
        }
        self.pixiv.capture_busy = true;
        self.pixiv.capture_error.clear();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let exe = exe_path();
            let backup = backup_path();
            let result = if enable { protocol::enable(&exe, &backup) } else { protocol::disable(&backup) };
            let _ = tx.send(UiMsg::CaptureToggleDone { enable, result });
        });
        cx.notify();
    }

    pub fn on_capture_toggle_done(
        &mut self,
        enable: bool,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.pixiv.capture_busy = false;
        match result {
            Ok(()) => {
                self.pixiv.capture_enabled = enable;
                self.pixiv.login_notice = if enable {
                    "已启用自动捕获，请重新打开 Pixiv 登录页".into()
                } else {
                    "已关闭自动捕获，pixiv:// 协议关联已恢复".into()
                };
                self.pixiv.login_error.clear();
            }
            Err(e) => self.pixiv.capture_error = e,
        }
        cx.notify();
    }

    // ---------- feed ----------

    fn boot_feed(&mut self, cx: &mut Context<Self>) {
        if let Some(svc) = self.pixiv.svc.clone() {
            let st = svc.get_progress();
            self.pixiv.progress_source = st.source.clone();
            self.pixiv.progress_by_source = st.by_source;
            if !self.pixiv.progress_source.is_empty() && source::by_key(&self.pixiv.progress_source).is_some() {
                self.pixiv.current_source = self.pixiv.progress_source.clone();
            }
            if self.pixiv.current_source == "artist" {
                if let Some(e) = self.pixiv.progress_by_source.get("artist") {
                    if !e.artist_id.is_empty() {
                        self.pixiv.artist_id = e.artist_id.clone();
                    }
                }
            }
            let f = svc.filter();
            self.pixiv.filter_rate = f.min_bookmark_rate;
            self.pixiv.filter_min_bookmarks = f.min_bookmarks;
            self.pixiv.filter_max_pages = f.max_pages;
            self.pixiv.rate_sub = self.pixiv.rate_sub.take();
            self.pixiv.pending_rate_val = Some((f.min_bookmark_rate * 100.0).round() as f32);
            self.pixiv.pending_filter_min = Some(f.min_bookmarks.to_string());
        }
        self.pixiv.sources = source::ALL.to_vec();
        if !self.pixiv.sources.iter().any(|s| s.key == self.pixiv.current_source) {
            self.pixiv.current_source = "day".into();
        }
        let key = self.pixiv.current_source.clone();
        self.switch_source(key, cx);
    }

    fn entry_of(&self, source: &str) -> Option<Entry> {
        self.pixiv.progress_by_source.get(source).cloned()
    }

    fn request_restore(&mut self, entry: Option<&Entry>) -> Restore {
        self.pixiv.restore_token_counter = self.pixiv.restore_token_counter.wrapping_add(1);
        let token = self.pixiv.restore_token_counter;
        self.pixiv.restore_pending = true;
        let r = Restore {
            page: match entry {
                Some(e) if e.page >= 0 => e.page,
                _ => 0,
            },
            scroll: entry.map(|e| if e.scroll.is_finite() && e.scroll >= 0.0 { e.scroll } else { 0.0 }).unwrap_or(0.0),
            page_top: entry.map(|e| if e.page_top.is_finite() && e.page_top >= 0.0 { e.page_top } else { 0.0 }).unwrap_or(0.0),
            token,
        };
        self.pixiv.restore = Some(r.clone());
        r
    }

    fn schedule_save(&mut self) {
        if self.pixiv.save_pending_at.is_none() {
            self.pixiv.save_pending_at = Some(Instant::now() + Duration::from_millis(700));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_entry(
        &mut self,
        source: &str,
        page: Option<i32>,
        scroll: Option<f64>,
        page_top: Option<f64>,
        artist_id: Option<String>,
    ) {
        if source.is_empty() {
            return;
        }
        let mut e = self.pixiv.progress_by_source.get(source).cloned().unwrap_or_default();
        if let Some(p) = page {
            e.page = p;
        }
        if let Some(s) = scroll {
            e.scroll = s;
        }
        if let Some(t) = page_top {
            e.page_top = t;
        }
        if let Some(a) = artist_id {
            e.artist_id = a;
        }
        if source == "artist" {
            if !self.pixiv.artist_id.is_empty() {
                e.artist_id = self.pixiv.artist_id.clone();
            } else if e.artist_id.is_empty() {
                e.artist_id = self.pixiv.artist_id.clone();
            }
        }
        self.pixiv.progress_by_source.insert(source.to_string(), e);
        self.pixiv.progress_source = source.to_string();
        self.schedule_save();
    }

    pub fn flush_progress(&mut self) {
        self.pixiv.save_pending_at = None;
        let source = if self.pixiv.progress_source.is_empty() {
            self.pixiv.current_source.clone()
        } else {
            self.pixiv.progress_source.clone()
        };
        let Some(e) = self.pixiv.progress_by_source.get(&source).cloned() else {
            return;
        };
        if source.is_empty() {
            return;
        }
        if let Some(svc) = &self.pixiv.svc {
            svc.save_progress(&source, e.page, e.scroll, e.page_top, &e.artist_id);
        }
    }

    pub fn apply_snapshot(&mut self, s: &Snapshot, cx: &mut Context<Self>) -> bool {
        if s.source != self.pixiv.current_source {
            return false;
        }
        let known = self.pixiv.gen_of.get(&s.source).copied().unwrap_or(-1);
        if s.gen < known {
            return false;
        }
        self.pixiv.gen_of.insert(s.source.clone(), s.gen);
        self.pixiv.lite = s.lite.clone();
        let mut m = HashMap::new();
        for f in &s.full {
            m.insert(f.id, f.clone());
        }
        self.pixiv.full = m;
        self.pixiv.focus = s.focus;
        cx.notify();
        true
    }

    pub fn switch_source(&mut self, key: String, cx: &mut Context<Self>) {
        self.flush_progress();
        self.pixiv.current_source = key.clone();
        self.pixiv.gen_of.remove(&key);
        self.pixiv.lite.clear();
        self.pixiv.full.clear();
        self.pixiv.extra.clear();
        self.pixiv.extra_order.clear();
        self.pixiv.error.clear();
        let saved = self.entry_of(&key);
        if key == "artist" {
            if let Some(a) = saved.as_ref().map(|e| e.artist_id.clone()).filter(|a| !a.is_empty()) {
                self.pixiv.artist_id = a;
            }
        }
        if !self.pixiv.progress_by_source.contains_key(&key) {
            self.pixiv.progress_by_source.insert(
                key.clone(),
                Entry {
                    page: 0,
                    scroll: 0.0,
                    page_top: 0.0,
                    artist_id: if key == "artist" { self.pixiv.artist_id.clone() } else { String::new() },
                },
            );
        }
        self.pixiv.progress_source = key.clone();
        let restore = self.request_restore(saved.as_ref());
        if let Some(svc) = self.pixiv.svc.clone() {
            if key == "artist" && !self.pixiv.artist_id.is_empty() {
                match svc.set_artist(&self.pixiv.artist_id.clone()) {
                    Ok(snap) => {
                        self.apply_snapshot(&snap, cx);
                    }
                    Err(e) => {
                        self.pixiv.error = e;
                    }
                }
            } else {
                let snap = svc.snapshot(&key);
                self.apply_snapshot(&snap, cx);
            }
            let snap = svc.set_active(&key, restore.page);
            self.apply_snapshot(&snap, cx);
        }
        self.pixiv.restore_pending = true;
        cx.notify();
    }

    pub fn refresh_source(&mut self, cx: &mut Context<Self>) {
        self.pixiv.error.clear();
        let source = self.pixiv.current_source.clone();
        let entry = Entry {
            page: 0,
            scroll: 0.0,
            page_top: 0.0,
            artist_id: if source == "artist" { self.pixiv.artist_id.clone() } else { String::new() },
        };
        self.pixiv.progress_by_source.insert(source.clone(), entry.clone());
        self.pixiv.progress_source = source.clone();
        let _ = self.request_restore(Some(&Entry { page: 0, ..entry }));
        self.pixiv.restore_pending = true;
        self.flush_progress();
        if let Some(svc) = self.pixiv.svc.clone() {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| svc.reset(&source))) {
                Ok(snap) => {
                    self.apply_snapshot(&snap, cx);
                }
                Err(_) => {
                    self.pixiv.error = "重置数据源失败".into();
                }
            }
        }
        cx.notify();
    }

    pub fn pixiv_on_switch(&mut self, key: String, cx: &mut Context<Self>) {
        if key == self.pixiv.current_source {
            return;
        }
        self.pixiv.switching = true;
        self.switch_source(key, cx);
        self.pixiv.switching = false;
        cx.notify();
    }

    pub fn pixiv_on_refresh(&mut self, cx: &mut Context<Self>) {
        self.pixiv.switching = true;
        self.refresh_source(cx);
        self.pixiv.switching = false;
        cx.notify();
    }

    pub fn pixiv_set_tier(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.pixiv.tier == key {
            return;
        }
        self.pixiv.tier = key.to_string();
        let mut st = settings::load();
        st.tier = key.to_string();
        let _ = settings::save(&st);
        cx.notify();
    }

    pub fn pixiv_on_artist_tab(&mut self, cx: &mut Context<Self>) {
        self.pixiv.show_filter = false;
        self.pixiv.show_artist = !self.pixiv.show_artist;
        if self.pixiv.show_artist {
            self.pixiv.pending_artist_val = Some(self.pixiv.artist_id.clone());
            self.load_following(false, false, cx);
        }
        cx.notify();
    }

    pub fn pixiv_close_popovers(&mut self, cx: &mut Context<Self>) {
        self.pixiv.show_filter = false;
        self.pixiv.show_artist = false;
        cx.notify();
    }

    pub fn pixiv_open_filter(&mut self, cx: &mut Context<Self>) {
        self.pixiv.show_artist = false;
        self.pixiv.show_filter = !self.pixiv.show_filter;
        cx.notify();
    }

    pub fn pixiv_apply_filter(&mut self, cx: &mut Context<Self>) {
        self.pixiv.show_filter = false;
        let pct = match self.pixiv.rate_slider.read(cx).value() {
            SliderValue::Single(v) => v,
            SliderValue::Range(a, _) => a,
        };
        let rate = ((pct.round() as f64) / 100.0).clamp(0.0, 1.0);
        let min_bookmarks = self
            .pixiv
            .filter_min
            .read(cx)
            .value()
            .trim()
            .parse::<i64>()
            .unwrap_or(0)
            .max(0);
        if let Some(svc) = &self.pixiv.svc {
            let f = svc.set_filter(Some(rate), Some(min_bookmarks), None);
            self.pixiv.filter_rate = f.min_bookmark_rate;
            self.pixiv.filter_min_bookmarks = f.min_bookmarks;
            self.pixiv.filter_max_pages = f.max_pages;
        }
        self.pixiv_on_refresh(cx);
    }

    pub fn pixiv_artist_submit(&mut self, cx: &mut Context<Self>) {
        let v = self.pixiv.artist.read(cx).value().trim().to_string();
        if v.is_empty() || !v.chars().all(|c| c.is_ascii_digit()) {
            self.pixiv.artist_err = "必须是纯数字 UID（形如 12345678）".into();
            cx.notify();
            return;
        }
        self.pixiv.artist_err.clear();
        self.pixiv_go_artist(v, cx);
    }

    pub fn pixiv_go_artist(&mut self, id: String, cx: &mut Context<Self>) -> bool {
        let id = id.trim().to_string();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            self.show_toast("画师 ID 必须是纯数字", true, 2600);
            cx.notify();
            return false;
        }
        self.pixiv.show_artist = false;
        self.pixiv.show_filter = false;
        self.pixiv.switching = true;
        self.flush_progress();
        let prev = self.entry_of("artist");
        let mut entry = match &prev {
            Some(p) if p.artist_id == id => p.clone(),
            _ => Entry::default(),
        };
        entry.artist_id = id.clone();
        let restore = self.request_restore(Some(&entry));
        let prev_source = self.pixiv.current_source.clone();
        self.pixiv.current_source = "artist".into();
        self.pixiv.artist_id = id.clone();
        let mut st = settings::load();
        st.artist_id = id.clone();
        let _ = settings::save(&st);
        let Some(svc) = self.pixiv.svc.clone() else {
            self.pixiv.current_source = prev_source;
            self.pixiv.switching = false;
            return false;
        };
        match svc.set_artist(&id) {
            Ok(snap) => {
                self.pixiv.gen_of.remove("artist");
                self.apply_snapshot(&snap, cx);
                if restore.page > 0 {
                    let s2 = svc.set_active("artist", restore.page);
                    self.apply_snapshot(&s2, cx);
                }
                self.pixiv.progress_by_source.insert("artist".into(), entry);
                self.pixiv.progress_source = "artist".into();
                self.pixiv.restore_pending = true;
                self.pixiv.switching = false;
                cx.notify();
                true
            }
            Err(e) => {
                self.pixiv.current_source = prev_source;
                self.pixiv.restore = None;
                self.pixiv.restore_pending = false;
                self.pixiv.switching = false;
                self.show_toast(e, true, 3000);
                cx.notify();
                false
            }
        }
    }

    // ---------- detail / bookmark / follow / import ----------

    pub fn detail_of(&self, id: i64) -> Option<&Full> {
        self.pixiv.full.get(&id).or_else(|| self.pixiv.extra.get(&id))
    }

    pub fn request_detail(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.pixiv.full.contains_key(&id) || self.pixiv.extra.contains_key(&id) {
            return;
        }
        let Some(svc) = self.pixiv.svc.clone() else { return };
        if let Some(d) = svc.detail(id) {
            if self.pixiv.extra.len() >= 400 {
                if !self.pixiv.extra_order.is_empty() {
                    let old = self.pixiv.extra_order.remove(0);
                    self.pixiv.extra.remove(&old);
                }
            }
            self.pixiv.extra_order.push(id);
            self.pixiv.extra.insert(d.id, d);
            cx.notify();
        }
    }

    fn replace_detail(&mut self, id: i64, bookmarked: bool) {
        if let Some(d) = self.pixiv.full.get_mut(&id) {
            d.bookmarked = bookmarked;
        } else if let Some(d) = self.pixiv.extra.get_mut(&id) {
            d.bookmarked = bookmarked;
        }
    }

    pub fn toggle_bookmark(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(d) = self.detail_of(id).cloned() else {
            self.show_toast("该作品不在当前窗口内", true, 2400);
            cx.notify();
            return;
        };
        if !self.pixiv.bookmarkable {
            self.show_toast("当前 refresh_token 无收藏权限", true, 2800);
            cx.notify();
            return;
        }
        let next = !d.bookmarked;
        self.replace_detail(id, next);
        let tx = self.tx.clone();
        let svc = self.pixiv.svc.clone();
        std::thread::spawn(move || {
            let result = match svc {
                Some(svc) => svc.bookmark(id, next),
                None => Err("Pixiv 尚未就绪".into()),
            };
            let _ = tx.send(UiMsg::BookmarkDone { illust_id: id, bookmarked: next, result });
        });
        cx.notify();
    }

    pub fn on_bookmark_done(
        &mut self,
        illust_id: i64,
        bookmarked: bool,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                self.show_toast(if bookmarked { "已收藏（公开）" } else { "已取消收藏" }, false, 1600);
            }
            Err(e) => {
                self.replace_detail(illust_id, !bookmarked);
                if e.contains("权限") {
                    self.pixiv.bookmarkable = false;
                }
                self.show_toast(e, true, 3000);
            }
        }
        cx.notify();
    }

    fn apply_follow_locally(&mut self, uid: i64, name: &str, on: bool) {
        if uid == 0 {
            return;
        }
        if on {
            if !self.pixiv.following.iter().any(|a| a.user_id == uid) {
                self.pixiv.following.insert(
                    0,
                    Artist { user_id: uid, name: name.to_string(), account: String::new(), pending: false },
                );
            }
        } else {
            self.pixiv.following.retain(|a| a.user_id != uid);
        }
        for it in self.pixiv.lite.iter_mut() {
            if it.author_id == uid && it.followed != on {
                it.followed = on;
            }
        }
    }

    pub fn toggle_follow_user(&mut self, uid: i64, name: &str, cx: &mut Context<Self>) {
        if uid == 0 {
            self.show_toast("这条记录还没有画师 UID，刷新一下列表", true, 2800);
            cx.notify();
            return;
        }
        if !self.pixiv.followable {
            self.show_toast("当前 refresh_token 无关注权限", true, 2800);
            cx.notify();
            return;
        }
        let was = self
            .pixiv
            .lite
            .iter()
            .find(|it| it.author_id == uid)
            .map(|it| it.followed)
            .unwrap_or_else(|| self.pixiv.following.iter().any(|a| a.user_id == uid));
        let next = !was;
        self.apply_follow_locally(uid, name, next);
        let nm = name.to_string();
        let tx = self.tx.clone();
        let svc = self.pixiv.svc.clone();
        std::thread::spawn(move || {
            let result = match svc {
                Some(svc) => {
                    if next {
                        svc.follow(uid, &nm)
                    } else {
                        svc.unfollow(uid)
                    }
                }
                None => Err("Pixiv 尚未就绪".into()),
            };
            let _ = tx.send(UiMsg::FollowDone { user_id: uid, name: nm, following: next, result });
        });
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn toggle_follow_card(&mut self, item: &Lite, cx: &mut Context<Self>) {
        let uid = item.author_id;
        let name = item.author.clone();
        self.toggle_follow_user(uid, &name, cx);
    }

    pub fn on_follow_done(
        &mut self,
        user_id: i64,
        name: String,
        following: bool,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                self.show_toast(if following { "已关注该画师" } else { "已取消关注" }, false, 1600);
            }
            Err(e) => {
                self.apply_follow_locally(user_id, &name, !following);
                if e.contains("权限") {
                    self.pixiv.followable = false;
                }
                self.show_toast(e, true, 3000);
            }
        }
        cx.notify();
    }

    pub fn load_following(&mut self, more: bool, force: bool, cx: &mut Context<Self>) {
        if self.pixiv.following_loading {
            return;
        }
        self.pixiv.following_loading = true;
        self.pixiv.following_error.clear();
        let tx = self.tx.clone();
        let svc = self.pixiv.svc.clone();
        std::thread::spawn(move || {
            let result = match svc {
                Some(svc) => {
                    if more {
                        svc.following_more()
                    } else {
                        svc.following_list(force)
                    }
                }
                None => Err("关注列表加载失败: Pixiv 尚未就绪".into()),
            };
            let _ = tx.send(UiMsg::FollowingDone { more, result });
        });
        cx.notify();
    }

    pub fn on_following_done(&mut self, _more: bool, result: Result<ListResult, String>, cx: &mut Context<Self>) {
        self.pixiv.following_loading = false;
        match result {
            Ok(r) => {
                self.pixiv.following = r.artists;
                self.pixiv.following_has_more = r.has_more;
                if r.unavailable {
                    self.pixiv.followable = false;
                }
            }
            Err(e) => {
                self.pixiv.following_error = e;
            }
        }
        cx.notify();
    }

    pub fn import_illust(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(svc) = self.pixiv.svc.clone() else { return };
        match svc.import_illust(id) {
            Ok(pages) => self.show_toast(format!("开始导入 {pages} 张…"), false, 2000),
            Err(e) => self.show_toast(e, true, 3600),
        }
        cx.notify();
    }

    pub fn on_pixiv_event(&mut self, ev: PixivEvent, cx: &mut Context<Self>) {
        match ev {
            PixivEvent::Batch { snapshot } => {
                self.apply_snapshot(&snapshot, cx);
            }
            PixivEvent::Throttle { retry_in_ms } => {
                let secs = ((retry_in_ms.max(0) as f64) / 1000.0).ceil() as i64;
                self.pixiv.throttle_text = format!("被 Pixiv 限流，{secs} 秒后重试");
                self.pixiv.throttle_until =
                    Some(Instant::now() + Duration::from_millis(retry_in_ms.max(0) as u64));
            }
            PixivEvent::FetchError { error, .. } => {
                self.pixiv.error = format!("抓取失败：{error}");
            }
            PixivEvent::Bookmark { illust_id, bookmarked } => {
                self.replace_detail(illust_id, bookmarked);
            }
            PixivEvent::BookmarkUnavailable { message } => {
                self.pixiv.bookmarkable = false;
                let msg = if message.is_empty() { "当前 refresh_token 无收藏权限".to_string() } else { message };
                self.show_toast(msg, true, 4000);
            }
            PixivEvent::Follow { user_id, following } => {
                self.apply_follow_locally(user_id, "", following);
            }
            PixivEvent::FollowUnavailable { message } => {
                self.pixiv.followable = false;
                let msg = if message.is_empty() { "当前 refresh_token 无关注权限".to_string() } else { message };
                self.show_toast(msg, true, 4000);
            }
            PixivEvent::Import { import } => {
                if import.state == "ok" {
                    self.show_toast(import.message, false, 2600);
                    self.import_refresh_pending = true;
                } else if import.state == "fail" {
                    self.show_toast(import.message, true, 5000);
                } else {
                    self.show_toast(import.message, false, 1600);
                }
            }
        }
        cx.notify();
    }

    // ---------- images ----------

    fn ensure_pixiv_image(&mut self, tier: &'static str, id: i64, page: i32) -> String {
        let key = px_key(tier, id, page);
        let Some(svc) = self.pixiv.svc.clone() else { return key };
        if let Some(cancel) = self.images.begin_load(&key) {
            let tx = self.tx.clone();
            let k = key.clone();
            let t = tier.to_string();
            queue_load(tx, k, cancel, move || svc.fetch_image(id, page, &t));
        }
        key
    }

    pub fn pixiv_on_image_loaded(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(p) = self.pixiv.preview.as_ref() else { return };
        let Some(cur) = p.items.get(p.index).cloned() else { return };
        let main_key = px_key("main", cur.id, p.page);
        let orig_key = px_key("orig", cur.id, p.page);
        if key == orig_key && !p.use_orig {
            let (vw, vh) = self.window_size;
            let main_fit = match self.images.peek(&main_key) {
                Some(ImgState::Ready { w, h, .. }) => fit_width(*w, *h, vw, vh),
                _ => 0.0,
            };
            let orig_fit = match self.images.peek(&orig_key) {
                Some(ImgState::Ready { w, h, .. }) => fit_width(*w, *h, vw, vh),
                _ => 0.0,
            };
            let mut reset = false;
            if let Some(p) = self.pixiv.preview.as_mut() {
                p.use_orig = true;
                if main_fit > 0.0 && orig_fit > 0.0 {
                    p.scale = p.scale * main_fit / orig_fit;
                } else {
                    reset = true;
                }
                p.orig_pending = None;
            }
            let _ = reset;
            self.pixiv_preview_clamp_pan();
            cx.notify();
        }
    }

    // ---------- preview ----------

    pub fn pixiv_open_preview(&mut self, item: &Lite, cx: &mut Context<Self>) {
        let list = self.pixiv.lite.clone();
        let Some(index) = list.iter().position(|x| x.id == item.id) else { return };
        self.pixiv.preview = Some(PvPreview::new(list, index));
        self.animate_preview_open(Page::Pixiv, cx);
        self.request_detail(item.id, cx);
        self.enforce_image_memory(cx);
        cx.notify();
    }

    pub fn pixiv_close_preview(&mut self, cx: &mut Context<Self>) {
        self.animate_preview_close(Page::Pixiv, cx);
    }

    pub fn pixiv_preview_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(p) = self.pixiv.preview.as_mut() else { return };
        let n = p.items.len();
        if n == 0 {
            return;
        }
        let next = ((p.index as i32 + delta + n as i32) % n as i32) as usize;
        p.index = next;
        p.page = 0;
        p.scale = 1.0;
        p.dx = 0.0;
        p.dy = 0.0;
        p.drag_start = None;
        p.moved = false;
        p.suppress_click = false;
        p.use_orig = false;
        p.orig_tried = None;
        p.orig_pending = None;
        let Some(id) = p.current().map(|i| i.id) else { return };
        self.request_detail(id, cx);
        // 上一张的原图/邻图立刻出窗口释放，并为新位置预读相邻两张 main。
        self.enforce_image_memory(cx);
        self.pixiv_preview_preload_neighbors();
        cx.notify();
    }

    /// 预取预览位置前后各一张的 main 图（约 1200px，不预取原图）。
    fn pixiv_preview_preload_neighbors(&mut self) {
        let Some(p) = self.pixiv.preview.as_ref() else { return };
        let n = p.items.len();
        if n == 0 {
            return;
        }
        let mut around: Vec<i64> = Vec::new();
        let mut seen = Vec::new();
        for d in -1..=1i32 {
            let idx = (p.index as i32 + d).rem_euclid(n as i32) as usize;
            if seen.contains(&idx) {
                continue;
            }
            seen.push(idx);
            if let Some(it) = p.items.get(idx) {
                around.push(it.id);
            }
        }
        for id in around {
            self.ensure_pixiv_image("main", id, 0);
        }
    }

    fn page_count_of(&self, item: &Lite) -> i32 {
        self.detail_of(item.id).map(|d| d.pages).unwrap_or(item.pages).max(1)
    }

    pub fn pixiv_preview_cycle_page(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(p) = self.pixiv.preview.as_ref() else { return };
        let Some(item) = p.current().cloned() else { return };
        let n = self.page_count_of(&item);
        if n < 2 {
            return;
        }
        let np = ((p.page + delta) % n + n) % n;
        if let Some(p) = self.pixiv.preview.as_mut() {
            p.page = np;
            p.use_orig = false;
            p.orig_tried = None;
            p.orig_pending = None;
        }
        // 翻页后上一页的原图不再需要，立即释放。
        self.enforce_image_memory(cx);
        cx.notify();
    }

    fn pixiv_preview_fit(&self) -> Option<(f32, f32)> {
        let p = self.pixiv.preview.as_ref()?;
        let cur = p.current()?;
        let key = if p.use_orig {
            px_key("orig", cur.id, p.page)
        } else {
            px_key("main", cur.id, p.page)
        };
        if let Some(ImgState::Ready { w, h, .. }) = self.images.peek(&key) {
            if *w > 0 && *h > 0 {
                let (vw, vh) = self.window_size;
                let s = (vw * 0.9 / *w as f32).min(vh / *h as f32).min(1.0);
                return Some((*w as f32 * s, *h as f32 * s));
            }
        }
        None
    }

    fn pixiv_preview_clamp_pan(&mut self) {
        let (vw, vh) = self.window_size;
        let Some((fw, fh)) = self.pixiv_preview_fit() else { return };
        let Some(p) = self.pixiv.preview.as_mut() else { return };
        let w = fw * p.scale;
        let h = fh * p.scale;
        let max_x = ((w - vw) / 2.0 + 24.0).max(0.0);
        let max_y = ((h - vh) / 2.0 + 24.0).max(0.0);
        p.dx = p.dx.clamp(-max_x, max_x);
        p.dy = p.dy.clamp(-max_y, max_y);
    }

    fn pixiv_preview_zoom_at(&mut self, factor: f32, cursor: (f32, f32)) {
        let (vw, vh) = self.window_size;
        let Some((fw, fh)) = self.pixiv_preview_fit() else { return };
        let Some(p) = self.pixiv.preview.as_mut() else { return };
        let ns = (p.scale * factor).clamp(0.25, 20.0);
        let k = ns / p.scale;
        p.dx = p.dx * k + (cursor.0 - vw / 2.0) * (1.0 - k);
        p.dy = p.dy * k + (cursor.1 - vh / 2.0) * (1.0 - k);
        p.scale = ns;
        let (w, h) = (fw * ns, fh * ns);
        let max_x = ((w - vw) / 2.0 + 24.0).max(0.0);
        let max_y = ((h - vh) / 2.0 + 24.0).max(0.0);
        p.dx = p.dx.clamp(-max_x, max_x);
        p.dy = p.dy.clamp(-max_y, max_y);
        self.pixiv_preview_maybe_orig();
    }

    /// 原图按需加载：默认只显示 ~1200px 的 main 图，用户放大查看时才拉取原图，
    /// 且限制在 12MP（解码后约 48MB）以内，避免大图把内存瞬间抬高。
    fn pixiv_preview_maybe_orig(&mut self) {
        let Some(p) = self.pixiv.preview.as_ref() else { return };
        if p.use_orig || p.scale <= 1.0 {
            return;
        }
        let Some(cur) = p.current() else { return };
        let (id, page) = (cur.id, p.page);
        if p.orig_tried == Some((id, page)) {
            return;
        }
        let worth = self
            .detail_of(id)
            .map(|d| {
                d.width > 0
                    && d.height > 0
                    && d.width.max(d.height) >= 1440
                    && (d.width as i64).saturating_mul(d.height as i64) <= 12_000_000
            })
            .unwrap_or(false);
        if !worth {
            return;
        }
        if let Some(p) = self.pixiv.preview.as_mut() {
            p.orig_tried = Some((id, page));
            p.orig_pending = Some((id, page));
        }
        self.ensure_pixiv_image("orig", id, page);
    }

    pub fn pixiv_mouse_move(&mut self, ev: &gpui_kit::MouseMoveEvent, cx: &mut Context<Self>) {
        if self.pixiv.preview.is_none() {
            return;
        }
        let pos = (ev.position.x.as_f32(), ev.position.y.as_f32());
        let (vw, _vh) = self.window_size;
        if let Some(p) = self.pixiv.preview.as_mut() {
            if let Some((sx, sy, sdx, sdy)) = p.drag_start {
                if !p.moved && ((pos.0 - sx).powi(2) + (pos.1 - sy).powi(2)).sqrt() > 4.0 {
                    p.moved = true;
                }
                p.dx = sdx + (pos.0 - sx);
                p.dy = sdy + (pos.1 - sy);
            }
            p.hover_left = ((120.0 - pos.0) / 120.0).clamp(0.0, 1.0);
            p.hover_right = ((vw - pos.0) / 120.0).clamp(0.0, 1.0);
            p.top_hover = pos.1 < 120.0;
        }
        if self.pixiv.preview.as_ref().and_then(|p| p.drag_start).is_some() {
            self.pixiv_preview_clamp_pan();
        }
        cx.notify();
    }

    pub fn pixiv_mouse_up(&mut self, _ev: &gpui_kit::MouseUpEvent, cx: &mut Context<Self>) -> bool {
        if let Some(p) = self.pixiv.preview.as_mut() {
            if p.drag_start.take().is_some() {
                p.suppress_click = p.moved;
                cx.notify();
                return true;
            }
        }
        false
    }

    pub fn pixiv_preview_prepare(&mut self) {
        let Some(p) = self.pixiv.preview.as_ref() else { return };
        let Some(cur) = p.current().cloned() else { return };
        let page = p.page;
        // 默认只加载 main（约 1200px）；原图在放大时按需加载（见 pixiv_preview_maybe_orig）。
        self.ensure_pixiv_image("main", cur.id, page);
        self.pixiv_preview_maybe_orig();
        // 只为相邻项预读 main（不预读原图）。
        self.pixiv_preview_preload_neighbors();
    }

    pub fn pixiv_on_shown(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    // ---------- tick ----------

    fn pixiv_apply_restore(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.pixiv.restore.clone() else { return };
        if self.pixiv.layout.cells.is_empty() {
            return;
        }
        self.pixiv.applied_restore_token = r.token;
        let start = page_start_y(&self.pixiv.layout.cells, r.page);
        let target = if let Some(start) = start {
            if r.page_top > 0.0 {
                start as f64 + (r.scroll - r.page_top)
            } else if r.scroll > 0.0 {
                r.scroll
            } else {
                start as f64 - 8.0
            }
        } else {
            r.scroll
        };
        self.pixiv.restore_target = target.max(0.0);
        self.pixiv.restore_active = true;
        self.pixiv.restore_pending = true;
        self.pixiv.last_restore_max = -1.0;
        self.pixiv_write_restore(cx);
    }

    fn pixiv_write_restore(&mut self, cx: &mut Context<Self>) {
        if !self.pixiv.restore_active {
            return;
        }
        let max = self.pixiv.scroll.max_offset().y.as_f32().max(0.0) as f64;
        let target = self.pixiv.restore_target.min(max);
        self.pixiv.last_restore_max = max;
        self.pixiv.scroll.set_offset(gpui_kit::point(px(0.0), px(-(target as f32))));
        self.pixiv.last_programmatic_top = target as f32;
        self.pixiv.last_scroll_top = target as f32;
        self.pixiv.last_page_reported = -1;
        let vh = (self.content_h() - 85.0).max(100.0);
        self.pixiv_report_page(target as f32, vh, cx);
        if self.pixiv.restore_target <= max + 1.0 {
            self.pixiv.restore_pending = false;
            self.pixiv_on_restored();
        }
    }

    fn pixiv_on_restored(&mut self) {
        self.pixiv.restore_pending = false;
        self.pixiv.progress_source = self.pixiv.current_source.clone();
        self.schedule_save();
    }

    fn pixiv_report_page(&mut self, top: f32, vh: f32, cx: &mut Context<Self>) {
        let p = page_at_scroll(&self.pixiv.layout.cells, top, vh);
        let Some(p) = p else { return };
        if p == self.pixiv.last_page_reported {
            return;
        }
        self.pixiv.last_page_reported = p;
        if p == self.pixiv.focus {
            return;
        }
        let source = self.pixiv.current_source.clone();
        self.update_entry(&source, Some(p), None, None, None);
        self.pixiv.focus_pending_page = Some(p);
        self.pixiv.focus_timer_at = Some(Instant::now() + Duration::from_millis(250));
        let _ = cx;
    }

    fn handle_pixiv_scroll(&mut self, top: f32, vh: f32, cx: &mut Context<Self>) {
        if self.pixiv.restore_pending && (top - self.pixiv.last_programmatic_top).abs() > 2.0 {
            self.pixiv.restore_pending = false;
            self.pixiv.restore_active = false;
            self.pixiv_on_restored();
        }
        self.pixiv_report_page(top, vh, cx);
        let page = page_at_scroll(&self.pixiv.layout.cells, top, vh);
        let page_top = page.and_then(|p| page_start_y(&self.pixiv.layout.cells, p)).map(|y| y as f64);
        if self.pixiv.restore_pending {
            return;
        }
        let source = self.pixiv.current_source.clone();
        self.update_entry(&source, page, Some(top as f64), page_top, None);
    }

    pub fn pixiv_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let now = Instant::now();
        if let Some(t) = self.pixiv.throttle_until {
            if now >= t {
                self.pixiv.throttle_until = None;
                self.pixiv.throttle_text.clear();
                changed = true;
            }
        }
        if self.pixiv.phase == PixivPhase::Login {
            if let Some(t) = self.pixiv.login_ready_at {
                if now >= t && self.pixiv.svc.is_some() {
                    self.pixiv.login_ready_at = None;
                    self.pixiv.phase = PixivPhase::Ready;
                    self.boot_feed(cx);
                    changed = true;
                }
            }
            let path = settings::config_dir().join("pixiv-callback.txt");
            if path.exists() {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    let _ = std::fs::remove_file(&path);
                    let text = text.trim().to_string();
                    if !text.is_empty() && !self.pixiv.login_busy && self.pixiv.login_ready_at.is_none() {
                        self.submit_login(text, cx);
                        changed = true;
                    }
                }
            }
        }
        if self.pixiv.phase != PixivPhase::Ready {
            return changed;
        }

        let h = self.pixiv.layout.height;
        let n = self.pixiv.lite.len();
        if (h - self.pixiv.last_layout_height).abs() > 0.01 || n != self.pixiv.last_items_len {
            self.pixiv.last_layout_height = h;
            self.pixiv.last_items_len = n;
            changed = true;
            if let Some(r) = self.pixiv.restore.clone() {
                if r.token != self.pixiv.applied_restore_token {
                    self.pixiv_apply_restore(cx);
                } else if self.pixiv.restore_active && self.pixiv.restore_pending {
                    self.pixiv_write_restore(cx);
                }
            }
        }
        if self.pixiv.restore_active && self.pixiv.restore_pending {
            let max = self.pixiv.scroll.max_offset().y.as_f32().max(0.0) as f64;
            if max > self.pixiv.last_restore_max + 0.5 {
                self.pixiv_write_restore(cx);
                changed = true;
            }
        }

        let vh = (self.content_h() - 85.0).max(100.0);
        let top = -(self.pixiv.scroll.offset().y.as_f32());
        if (top - self.pixiv.last_scroll_top).abs() > 0.5 {
            self.pixiv.last_scroll_top = top;
            changed = true;
            self.handle_pixiv_scroll(top, vh, cx);
        }

        if let Some(at) = self.pixiv.focus_timer_at {
            if now >= at {
                self.pixiv.focus_timer_at = None;
                if let Some(p) = self.pixiv.focus_pending_page.take() {
                    if p != self.pixiv.focus {
                        if let Some(svc) = self.pixiv.svc.clone() {
                            let src = self.pixiv.current_source.clone();
                            let snap = svc.set_active(&src, p);
                            self.apply_snapshot(&snap, cx);
                            changed = true;
                        }
                    }
                }
            }
        }

        if let Some(at) = self.pixiv.save_pending_at {
            if now >= at {
                self.flush_progress();
            }
        }

        // orig failure clears pending
        if let Some(p) = self.pixiv.preview.as_mut() {
            if let Some((id, page)) = p.orig_pending {
                if matches!(self.images.peek(&px_key("orig", id, page)), Some(ImgState::Failed)) {
                    p.orig_pending = None;
                    changed = true;
                }
            }
        }
        changed
    }

    // ---------- rendering ----------

    pub fn render_pixiv(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        if let Some(v) = self.pixiv.pending_rate_val.take() {
            let s = self.pixiv.rate_slider.clone();
            s.update(cx, |st, cx| st.set_value(v, window, cx));
        }
        if let Some(v) = self.pixiv.pending_filter_min.take() {
            let i = self.pixiv.filter_min.clone();
            i.update(cx, |st, cx| st.set_value(v, window, cx));
        }
        if let Some(v) = self.pixiv.pending_artist_val.take() {
            let i = self.pixiv.artist.clone();
            i.update(cx, |st, cx| st.set_value(v, window, cx));
        }
        if self.pixiv.pending_clear_login_text {
            self.pixiv.pending_clear_login_text = false;
            let i = self.pixiv.login_text.clone();
            i.update(cx, |st, cx| st.set_value("", window, cx));
        }
        match self.pixiv.phase {
            PixivPhase::Checking => self.render_pixiv_boot(cx),
            PixivPhase::Login => self.render_pixiv_login(window, cx),
            PixivPhase::Ready => self.render_pixiv_ready(window, cx),
        }
    }

    fn render_pixiv_boot(&self, _cx: &mut Context<Self>) -> gpui_kit::Div {
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(14.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_size(px(13.0))
                    .child(Spinner::new())
                    .child("正在连接 Pixiv…"),
            )
    }

    fn step_row(num: i32, title: &'static str, body: AnyElement) -> gpui_kit::Div {
        div()
            .flex()
            .gap(px(10.0))
            .child(
                div()
                    .size(px(22.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .bg(rgb(BG_SUBTLE))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(num.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(body),
            )
    }

    fn render_pixiv_login(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let card_w = 760.0f32.min(self.content_w() - 48.0);
        let busy = self.pixiv.login_busy;
        let input_empty = self.pixiv.login_text.read(cx).value().trim().is_empty();
        let loading_url = self.pixiv.login_loading_url;
        let login_url = self.pixiv.login_url.clone();
        let capture_enabled = self.pixiv.capture_enabled;
        let capture_busy = self.pixiv.capture_busy;

        let mut card = crate::ui::setup_panel(card_w, gpui_kit::assets::IconName::Palette, "连接 Pixiv")
            .child(
                div()
                    .mt(px(10.0))
                    .text_size(px(13.0))
                    .line_height(px(22.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("没有检测到 ")
                    .child(code_span_p("PIXIV_REFRESH_TOKEN"))
                    .child(" 环境变量。按下面步骤登录，程序会从回调 URL 里提取授权码、换取 refresh_token，并写入当前用户的 Windows 环境变量。"),
            );
        if !self.pixiv.startup_message.is_empty() {
            card = card.child(notice_box_p(self.pixiv.startup_message.clone(), "warn"));
        }

        let s1_body: AnyElement = div()
            .text_size(px(13.0))
            .line_height(px(22.0))
            .text_color(rgb(TEXT_SECONDARY))
            .child("没有登录的话，先在 ")
            .child(
                div()
                    .id("login-open-pixiv-net")
                    .text_color(rgb(ACCENT))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(TEXT)))
                    .on_click(|_, _, _| open_url("https://www.pixiv.net/"))
                    .child("pixiv.net"),
            )
            .child(" 登录。")
            .into_any_element();

        let inline_row: AnyElement = {
            let mut row = div().flex().items_center().flex_wrap().gap(px(10.0));
            if !login_url.is_empty() {
                let u = login_url.clone();
                row = row.child(
                    Button::new("pixiv-open-login")
                        .primary()
                        .label("打开 Pixiv 登录页")
                        .on_click(cx.listener(move |_, _, _, _| open_url(&u))),
                );
            } else {
                row = row.child(
                    Button::new("pixiv-gen-login")
                        .secondary()
                        .label(if loading_url { "生成中…" } else { "生成登录链接" })
                        .disabled(loading_url)
                        .on_click(cx.listener(|this, _, _, cx| this.load_login_url(cx))),
                );
            }
            row = row.child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_FAINT))
                    .child("授权完成后会跳转到 ")
                    .child(code_span_p("pixiv://account/login?code=...")),
            );
            row.into_any_element()
        };

        let s3_body: AnyElement = div()
            .text_size(px(13.0))
            .line_height(px(22.0))
            .text_color(rgb(TEXT_SECONDARY))
            .child("浏览器提示「无法打开 pixiv://」是正常的，回调 URL 会留在地址栏里，直接复制。也可以按 ")
            .child(kbd_span("F12"))
            .child(" → Network，勾选 Preserve log，在 Filter 里输入 ")
            .child(code_span_p("pixiv://"))
            .child("，复制那条请求的完整 URL。")
            .into_any_element();

        let s4_body: AnyElement = div()
            .mt(px(4.0))
            .w_full()
            .child(Textarea::new(&self.pixiv.login_text).h(px(76.0)))
            .into_any_element();

        let steps = div()
            .mt(px(22.0))
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(Self::step_row(1, "确认浏览器已登录 pixiv.net", s1_body))
            .child(Self::step_row(2, "打开 Pixiv 登录页并完成授权", inline_row))
            .child(Self::step_row(3, "截取回调 URL", s3_body))
            .child(Self::step_row(4, "粘贴并提取", s4_body));
        card = card.child(steps);

        // capture box
        let mut capture = div()
            .mt(px(22.0))
            .p(px(16.0))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(8.0))
            .bg(rgb(BG_SUBTLE))
            .text_size(px(12.0))
            .line_height(px(21.0))
            .text_color(rgb(TEXT_SECONDARY))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(13.0))
                    .text_color(rgb(TEXT))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("自动捕获（可选）"))
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .border_1()
                            .rounded_full()
                            .text_size(px(11.0))
                            .when(capture_enabled, |d| {
                                d.border_color(rgb(SUCCESS_BORDER))
                                    .bg(rgb(SUCCESS_BG))
                                    .text_color(rgb(OK_GREEN))
                            })
                            .when(!capture_enabled, |d| {
                                d.border_color(rgb(BORDER_STRONG)).text_color(rgb(TEXT_FAINT))
                            })
                            .child(if capture_enabled { "已启用" } else { "未启用" }),
                    ),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .child("登录后浏览器白屏或不跳转时，启用它：浏览器会把 ")
                    .child(code_span_p("pixiv://"))
                    .child(format!(" 回调直接交给 {}，页面会自动完成登录。会临时接管当前用户的 ", crate::APP_NAME))
                    .child(code_span_p("pixiv://"))
                    .child(" 协议关联，登录成功后自动恢复。"),
            )
            .child(
                div()
                    .mt(px(10.0))
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(if !capture_enabled {
                        let label = if capture_busy { "启用中…" } else { "启用自动捕获" };
                        Button::new("capture-enable")
                            .secondary()
                            .small()
                            .label(label)
                            .disabled(capture_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.pixiv_toggle_capture(true, cx)))
                    } else {
                        let label = if capture_busy { "关闭中…" } else { "关闭自动捕获" };
                        Button::new("capture-disable")
                            .secondary()
                            .small()
                            .label(label)
                            .disabled(capture_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.pixiv_toggle_capture(false, cx)))
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_FAINT))
                            .child("启用后请重新打开上面的 Pixiv 登录页"),
                    ),
            );
        if !self.pixiv.capture_error.is_empty() {
            capture = capture.child(notice_box_p(self.pixiv.capture_error.clone(), "error"));
        }
        card = card.child(capture);

        card = card.child(
            div()
                .mt(px(22.0))
                .flex()
                .flex_wrap()
                .gap(px(10.0))
                .child(
                    Button::new("login-submit")
                        .primary()
                        .label(if busy { "提取中…" } else { "提取并保存 refresh_token" })
                        .disabled(busy || input_empty)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let raw = this.pixiv.login_text.read(cx).value().to_string();
                            this.submit_login(raw, cx);
                        })),
                )
                .child(
                    Button::new("login-regenerate")
                        .secondary()
                        .label("重新生成登录链接")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pixiv.pending_clear_login_text = true;
                            this.load_login_url(cx);
                        })),
                )
                .child(
                    Button::new("login-retry")
                        .ghost()
                        .label("重新检测状态")
                        .on_click(cx.listener(|this, _, _, cx| this.boot_pixiv(cx))),
                ),
        );
        if !self.pixiv.login_error.is_empty() {
            card = card.child(notice_box_p(self.pixiv.login_error.clone(), "error"));
        }
        if !self.pixiv.login_warning.is_empty() {
            card = card.child(notice_box_p(self.pixiv.login_warning.clone(), "warn"));
        }
        if !self.pixiv.login_notice.is_empty() {
            card = card.child(notice_box_p(self.pixiv.login_notice.clone(), "ok"));
        }

        card = card.child(
            div()
                .mt(px(24.0))
                .pt(px(16.0))
                .border_t_1()
                .border_color(rgb(BORDER))
                .text_size(px(12.0))
                .line_height(px(21.0))
                .text_color(rgb(TEXT_SECONDARY))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(div().font_weight(FontWeight::MEDIUM).child("找不到 code？或想手动设置"))
                .child(
                    div()
                        .child("回调地址里的 ")
                        .child(code_span_p("code="))
                        .child(" 后面那一段就是授权码，一次性有效。登录会话超过 15 分钟会失效，点「重新生成登录链接」重来即可。"),
                )
                .child(
                    div()
                        .child("也可以继续使用工程根目录的 ")
                        .child(code_span_p("pixiv_auth.py"))
                        .child("，把得到的 refresh_token 手动设置为用户环境变量 ")
                        .child(code_span_p("PIXIV_REFRESH_TOKEN"))
                        .child(" 后重启。"),
                ),
        );

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("pixiv-login-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .flex()
                    .items_start()
                    .justify_center()
                    .px(px(24.0))
                    .pt(px(64.0))
                    .pb(px(56.0))
                    .child(card),
            )
    }

    fn tier_pill(&self, key: &'static str, label: &'static str, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        pill(
            format!("pixiv-tier-{key}"),
            label,
            self.pixiv.tier == key,
            cx.listener(move |this, _, _, cx| this.pixiv_set_tier(key, cx)),
        )
    }

    fn source_btn(&self, s: Source, active: bool, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let key = s.key;
        let (active_bg, active_border, active_fg) = match s.group {
            Group::R18 => (ERROR_BG, ERROR_BORDER, DANGER),
            Group::Sfw | Group::Other => (ACCENT_SOFT, ACCENT_BORDER, ACCENT),
        };
        div()
            .id(SharedString::from(format!("pixiv-src-{key}")))
            .px(px(10.0))
            .py(px(4.0))
            .border_1()
            .border_color(rgb(if active { active_border } else { BG }))
            .rounded(px(6.0))
            .text_size(px(12.0))
            .text_color(if active { rgb(active_fg) } else { rgb(TEXT_SECONDARY) })
            .when(active, |d| d.bg(rgb(active_bg)).font_weight(FontWeight::SEMIBOLD))
            .when(!active, |d| {
                d.cursor_pointer()
                    .hover(move |st| st.bg(rgb(BG_SUBTLE)).text_color(rgb(active_fg)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if key == "artist" {
                            this.pixiv_on_artist_tab(cx);
                        } else {
                            this.pixiv_on_switch(key.to_string(), cx);
                        }
                    }))
            })
            .child(s.label)
    }

    fn render_pixiv_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let lite_len = self.pixiv.lite.len();
        let throttle_text = self.pixiv.throttle_text.clone();
        let switching = self.pixiv.switching;
        let active = self.pixiv.current_source.clone();
        let sources = self.pixiv.sources.clone();

        let filter_active = self.pixiv.show_filter;
        let row1 = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Pixiv 阅读器")
                    .child(crate::ui::image_count(lite_len))
                    .when(!throttle_text.is_empty(), |d| {
                        d.child(
                            div()
                                .ml(px(12.0))
                                .text_size(px(12.0))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(DANGER))
                                .child(throttle_text.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        crate::ui::segmented_control()
                            .child(self.tier_pill("medium", "medium", cx))
                            .child(self.tier_pill("large", "large", cx))
                            .child(self.tier_pill("main", "主图", cx)),
                    )
                    .child(
                        div()
                            .id("pixiv-filter-btn")
                            .size(px(28.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(if filter_active { rgb(ACCENT) } else { rgb(BORDER_STRONG) })
                            .text_color(if filter_active { rgb(ACCENT) } else { rgb(TEXT_SECONDARY) })
                            .bg(if filter_active { rgb(ACCENT_SOFT) } else { rgb(BG) })
                            .cursor_pointer()
                            .hover(|s| s.border_color(rgb(ACCENT)).text_color(rgb(ACCENT)).bg(rgb(ACCENT_SOFT)))
                            .on_click(cx.listener(|this, _, _, cx| this.pixiv_open_filter(cx)))
                            .child(Icon::new(IconName::Settings).with_size(px(15.0))),
                    )
                    .child(
                        Button::new("pixiv-refresh")
                            .secondary()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label(if switching { "刷新中…" } else { "刷新" })
                            .disabled(switching)
                            .on_click(cx.listener(|this, _, _, cx| this.pixiv_on_refresh(cx))),
                    ),
            );

        let mut row2 = div().flex().flex_wrap().gap(px(5.0));
        for s in &sources {
            let sb = self.source_btn(s.clone(), active == s.key, cx);
            row2 = row2.child(sb);
        }
        let topbar = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(24.0))
            .pt(px(10.0))
            .pb(px(12.0))
            .border_b_1()
            .border_color(rgb(BORDER))
            .flex_shrink_0()
            .child(row1)
            .child(row2);

        // masonry
        let content_w = (self.content_w() - 48.0 - 8.0).max(100.0);
        let items: Vec<MasonryItem> = self
            .pixiv
            .lite
            .iter()
            .map(|x| MasonryItem { id: x.id, w: x.w as f64, h: x.h as f64, page: x.p })
            .collect();
        let layout = compute_masonry(&items, content_w);
        let scroll_top = -(self.pixiv.scroll.offset().y.as_f32());
        let viewport_h = (self.content_h() - 85.0).max(100.0);
        let visible: Vec<Cell> = visible_cells(&layout, scroll_top, viewport_h).into_iter().cloned().collect();
        self.pixiv.layout = layout.clone();

        let mut grid = div()
            .id("pixiv-grid")
            .flex_1()
            .min_h(px(0.0))
            .relative()
            .overflow_y_scroll()
            .track_scroll(&self.pixiv.scroll)
            .px(px(24.0))
            .pt(px(16.0))
            .pb(px(24.0));
        if self.pixiv.lite.is_empty() {
            grid = grid.child(
                div()
                    .py(px(80.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(div().text_size(px(14.0)).child("正在抓取…"))
                    .child(
                        div()
                            .mt(px(6.0))
                            .text_size(px(13.0))
                            .text_color(rgb(TEXT_FAINT))
                            .child("首次加载受 Pixiv 限速，每秒最多一个请求"),
                    ),
            );
        } else {
            let mut canvas = div().relative().w_full().h(px(layout.height));
            for cell in &visible {
                if let Some(item) = self.pixiv.lite.get(cell.index).cloned() {
                    let card = self.render_pixiv_card(&item, cx);
                    canvas = canvas.child(
                        div()
                            .absolute()
                            .left(px(cell.x))
                            .top(px(cell.y))
                            .w(px(cell.w))
                            .h(px(cell.h))
                            .child(card),
                    );
                }
            }
            grid = grid.child(canvas);
        }

        let mut root = div().relative().size_full().flex().flex_col().child(topbar);
        if !self.pixiv.error.is_empty() {
            root = root.child(
                div()
                    .mx(px(24.0))
                    .mt(px(12.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_1()
                    .border_color(rgb(ERROR_BORDER))
                    .bg(rgb(ERROR_BG))
                    .text_color(rgb(DANGER))
                    .rounded(px(8.0))
                    .text_size(px(13.0))
                    .child(self.pixiv.error.clone()),
            );
        }
        root = root.child(grid);

        if self.pixiv.show_filter || self.pixiv.show_artist {
            root = root.child(
                div()
                    .id("pixiv-scrim")
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .size_full()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.pixiv_close_popovers(cx);
                    })),
            );
            if self.pixiv.show_filter {
                root = root.child(self.render_filter_popover(window, cx));
            }
            if self.pixiv.show_artist {
                root = root.child(self.render_artist_popover(cx));
            }
        }
        // 预览灯箱挂在窗口根节点（见 AppView::render），这里不再内嵌。
        root
    }

    fn render_pixiv_card(&mut self, item: &Lite, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let tier_key: &'static str = match self.pixiv.tier.as_str() {
            "medium" => "medium",
            "main" => "main",
            _ => "large",
        };
        // 灯箱打开时网格被遮住，不再加载/触碰缩略图，让它们可以被内存预算回收.
        let key = if self.preview_covers_grid(Page::Pixiv) {
            String::new()
        } else {
            self.ensure_pixiv_image(tier_key, item.id, 0)
        };
        let ready = if key.is_empty() {
            None
        } else {
            match self.images.get(&key) {
                Some(ImgState::Ready { image, .. }) => Some(image.clone()),
                _ => None,
            }
        };
        let failed = !key.is_empty() && matches!(self.images.peek(&key), Some(ImgState::Failed));
        let id = item.id;
        let bookmarked = self.detail_of(id).map(|d| d.bookmarked).unwrap_or(false);
        let bookmarkable = self.pixiv.bookmarkable;
        let followable = self.pixiv.followable;
        let is_multi = item.pages >= 2;
        let followed = item.followed;
        let author_id = item.author_id;
        let author_name = item.author.clone();
        let group = SharedString::from(format!("px-card-{id}"));

        let overlay = div()
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .px(px(10.0))
            .pr(px(42.0))
            .pt(px(20.0))
            .pb(px(8.0))
            .bg(rgba(0x000000a6))
            .opacity(0.0)
            .group_hover(group.clone(), |s| s.opacity(1.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(0xffffff))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(item.title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgba(0xffffffb8))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(item.author.clone()),
            );

        let thumb = div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .overflow_hidden()
            .when(ready.is_none() && !failed, |d| {
                d.child(div().absolute().inset_0().bg(rgb(BG_SUBTLE)))
            })
            .when_some(ready, |d, image| {
                d.child(img(image).size_full().object_fit(gpui_kit::ObjectFit::Cover))
            })
            .when(failed, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .right(px(0.0))
                        .bottom(px(0.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(rgb(TEXT_FAINT))
                        .child("加载失败"),
                )
            })
            .child(overlay);

        let bm_icon = if bookmarked { IconName::StarFill } else { IconName::Star };
        let bm_color = if bookmarked { 0xfbbf24 } else { 0xffffff };
        let bm_opacity = if bookmarkable { 1.0 } else { 0.45 };

        let mut card = div()
            .id(SharedString::from(format!("px-card-el-{id}")))
            .group(group.clone())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(BORDER))
            .overflow_hidden()
            .bg(rgb(BG_SUBTLE))
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(ACCENT)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let item = this.pixiv.lite.iter().find(|x| x.id == id).cloned();
                if let Some(it) = item {
                    this.pixiv_open_preview(&it, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| this.switch_page(Page::Gallery, cx)),
            )
            .child(thumb)
            .when(is_multi, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(6.0))
                        .left(px(6.0))
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(rgba(0x000000a6))
                        .text_size(px(11.0))
                        .text_color(rgb(0xffffff))
                        .child(format!("{}P", item.pages)),
                )
            })
            .child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(6.0))
                    .flex()
                    .gap(px(4.0))
                    .opacity(0.0)
                    .group_hover(group.clone(), |s| s.opacity(1.0))
                    .child(circle_btn(
                        SharedString::from(format!("px-bm-{id}")),
                        bm_icon,
                        bm_color,
                        bm_opacity,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if !this.pixiv.bookmarkable {
                                return;
                            }
                            this.toggle_bookmark(id, cx);
                        }),
                    ))
                    .child(circle_btn(
                        SharedString::from(format!("px-imp-{id}")),
                        IconName::ArrowDown,
                        0xffffff,
                        1.0,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.import_illust(id, cx);
                        }),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(6.0))
                    .right(px(6.0))
                    .opacity(0.0)
                    .group_hover(group, |s| s.opacity(1.0))
                    .child(circle_btn(
                        SharedString::from(format!("px-fol-{id}")),
                        if followed { IconName::CircleCheck } else { IconName::User },
                        if followed { 0x60a5fa } else { 0xffffff },
                        if !followable || author_id == 0 { 0.45 } else { 1.0 },
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if !this.pixiv.followable || author_id == 0 {
                                return;
                            }
                            this.toggle_follow_user(author_id, &author_name, cx);
                        }),
                    )),
            );
        let _ = &mut card;
        card
    }

    fn render_filter_popover(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let pct = match self.pixiv.rate_slider.read(cx).value() {
            SliderValue::Single(v) => v.round() as i32,
            SliderValue::Range(a, _) => a.round() as i32,
        };
        div()
            .id("pixiv-filter-popover")
            .on_mouse_down(MouseButton::Left, |_: &gpui_kit::MouseDownEvent, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .absolute()
            .top(px(46.0))
            .right(px(24.0))
            .w(px(300.0))
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(BG))
            .shadow_md()
            .flex()
            .flex_col()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(6.0))
                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("推荐源过滤"))
                    .child(
                        div()
                            .id("pixiv-filter-close")
                            .cursor_pointer()
                            .text_color(rgb(TEXT_FAINT))
                            .hover(|s| s.text_color(rgb(TEXT)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.pixiv.show_filter = false;
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::Close).with_size(px(14.0))),
                    ),
            )
            .child(
                div()
                    .mb(px(12.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(rgb(TEXT_FAINT))
                    .child("只作用于「推荐」源；其它源本来就是按排行/关注给的，不做二次筛选。"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .mb(px(12.0))
                    .child(
                        div()
                            .w(px(72.0))
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("最低收藏率"),
                    )
                    .child(
                        div()
                            .w(px(38.0))
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .text_color(rgb(ACCENT))
                            .child(format!("{pct}%")),
                    )
                    .child(div().flex_1().min_w(px(0.0)).child(Slider::new(&self.pixiv.rate_slider))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .mb(px(12.0))
                    .child(
                        div()
                            .w(px(72.0))
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("最低收藏数"),
                    )
                    .child(div().w(px(90.0)).child(Input::new(&self.pixiv.filter_min))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .mt(px(4.0))
                    .child(
                        Button::new("filter-clear")
                            .secondary()
                            .small()
                            .label("清零")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                let s = this.pixiv.rate_slider.clone();
                                s.update(cx, |st, cx| st.set_value(0.0f32, window, cx));
                                let i = this.pixiv.filter_min.clone();
                                i.update(cx, |st, cx| st.set_value("0", window, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("filter-apply")
                            .primary()
                            .small()
                            .label("应用并刷新")
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.pixiv_apply_filter(cx);
                            })),
                    ),
            )
    }

    fn render_artist_popover(&mut self, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let mut list = div()
            .id("px-follow-list")
            .max_h(px(240.0))
            .min_h(px(32.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .flex_shrink_0();
        if !self.pixiv.following.is_empty() {
            let current = self.pixiv.artist_id.clone();
            for a in self.pixiv.following.clone() {
                let is_cur = a.user_id.to_string() == current;
                let uid = a.user_id;
                let mut meta = div().ml_auto().flex().items_center().gap(px(6.0)).flex_shrink_0();
                if !a.account.is_empty() {
                    meta = meta.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_FAINT))
                            .child(format!("@{}", a.account)),
                    );
                }
                meta = meta.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(uid.to_string()),
                );
                if a.pending {
                    meta = meta.child(
                        div()
                            .px(px(5.0))
                            .rounded_full()
                            .bg(rgb(BG_HOVER))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_size(px(10.0))
                            .child("待通过"),
                    );
                }
                let name = if a.name.is_empty() { "（未命名）".to_string() } else { a.name.clone() };
                list = list.child(
                    div()
                        .id(SharedString::from(format!("px-artist-{uid}")))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .w_full()
                        .px(px(7.0))
                        .py(px(5.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .when(is_cur, |d| d.bg(rgb(ACCENT_SOFT)))
                        .hover(|s| s.bg(rgb(BG_HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.pixiv_go_artist(uid.to_string(), cx);
                        }))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(rgb(TEXT))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name),
                        )
                        .child(meta),
                );
            }
        } else if self.pixiv.following_loading {
            list = list.child(
                div()
                    .px(px(7.0))
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_FAINT))
                    .child("加载中…"),
            );
        } else if !self.pixiv.following_error.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(7.0))
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .text_color(rgb(DANGER))
                    .child("关注列表加载失败")
                    .child(
                        div()
                            .id("px-follow-retry")
                            .flex_shrink_0()
                            .text_color(rgb(ACCENT))
                            .cursor_pointer()
                            .hover(|s| s.text_decoration_1())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.load_following(false, true, cx);
                            }))
                            .child("重试"),
                    ),
            );
        } else if !self.pixiv.followable {
            list = list.child(
                div()
                    .px(px(7.0))
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .text_color(rgb(TEXT_FAINT))
                    .child("当前 refresh_token 无关注权限，列表读不出来。下面仍可直接输入 UID。"),
            );
        } else {
            list = list.child(
                div()
                    .px(px(7.0))
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .text_color(rgb(TEXT_FAINT))
                    .child("还没有关注画师。在卡片右下角点「关注」，或在下面输入 UID。"),
            );
        }
        if self.pixiv.following_has_more && !self.pixiv.following_loading && self.pixiv.following_error.is_empty() {
            list = list.child(
                div()
                    .id("px-follow-more")
                    .w_full()
                    .mt(px(4.0))
                    .py(px(4.0))
                    .flex()
                    .justify_center()
                    .rounded(px(8.0))
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(ACCENT)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.load_following(true, false, cx);
                    }))
                    .child("加载更多"),
            );
        }

        let mut custom = div()
            .mt(px(10.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(rgb(BORDER))
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(8.0))
                    .text_size(px(12.0))
                    .line_height(px(19.0))
                    .text_color(rgb(TEXT_FAINT))
                    .child("从画师主页地址取 UID，例如 ")
                    .child(code_span_p("pixiv.net/users/12345678"))
                    .child(" 里的那串数字。"),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(div().flex_1().min_w(px(0.0)).child(Input::new(&self.pixiv.artist)))
                    .child(
                        Button::new("px-artist-go")
                            .primary()
                            .small()
                            .label("进入")
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.pixiv_artist_submit(cx);
                            })),
                    ),
            );
        if !self.pixiv.artist_err.is_empty() {
            custom = custom.child(
                div()
                    .mt(px(6.0))
                    .text_size(px(12.0))
                    .text_color(rgb(DANGER))
                    .child(self.pixiv.artist_err.clone()),
            );
        }

        div()
            .id("pixiv-artist-popover")
            .on_mouse_down(MouseButton::Left, |_: &gpui_kit::MouseDownEvent, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .absolute()
            .top(px(46.0))
            .right(px(24.0))
            .w(px(320.0))
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(BG))
            .shadow_md()
            .flex()
            .flex_col()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(8.0))
                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("画师"))
                    .child(
                        div()
                            .id("pixiv-artist-close")
                            .cursor_pointer()
                            .text_color(rgb(TEXT_FAINT))
                            .hover(|s| s.text_color(rgb(TEXT)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.pixiv.show_artist = false;
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::Close).with_size(px(14.0))),
                    ),
            )
            .child(list)
            .child(custom)
    }

    pub(crate) fn render_pixiv_preview(&mut self, image_scale: f32, cx: &mut Context<Self>) -> AnyElement {
        self.pixiv_preview_prepare();
        let Some(p) = self.pixiv.preview.as_ref() else {
            return div().into_any_element();
        };
        let Some(item) = p.current().cloned() else {
            return div().into_any_element();
        };
        let detail = self.detail_of(item.id).cloned();
        let page_count = detail.as_ref().map(|d| d.pages).unwrap_or(item.pages).max(1);
        let page = p.page;
        let use_orig = p.use_orig;
        let main_key = px_key("main", item.id, page);
        let orig_key = px_key("orig", item.id, page);
        let shown_key = if use_orig { &orig_key } else { &main_key };
        let (img_ready, is_failed) = match self.images.get(shown_key) {
            Some(ImgState::Ready { image, w, h }) => (Some((image.clone(), *w, *h)), false),
            Some(ImgState::Failed) => (None, true),
            _ => (None, false),
        };
        let orig_tried = p.orig_tried == Some((item.id, page));
        let orig_failed = matches!(self.images.peek(&orig_key), Some(ImgState::Failed));
        let orig_ready = matches!(self.images.peek(&orig_key), Some(ImgState::Ready { .. }));
        let show_error = if use_orig {
            is_failed
        } else if is_failed {
            !(orig_tried && !orig_failed && !orig_ready) && !orig_ready
        } else {
            false
        };
        let show_loader = img_ready.is_none() && !show_error;

        let (vw, vh) = self.window_size;
        let p = self.pixiv.preview.as_ref().unwrap();
        let count = p.items.len();
        let idx = p.index;
        let title = detail.as_ref().map(|d| d.title.clone()).filter(|t| !t.is_empty()).unwrap_or(item.title.clone());

        let mut stage = div()
            .id("px-preview")
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgb(BG))
            .on_scroll(cx.listener(|this, ev: &gpui_kit::ScrollEvent, _, cx| {
                if this.pixiv.preview.is_none() {
                    return;
                }
                let dy = match ev.delta {
                    gpui_kit::ScrollDelta::Pixels(p) => p.y.as_f32(),
                    gpui_kit::ScrollDelta::Lines(p) => p.y * 20.0,
                };
                let factor = if dy > 0.0 { 1.15 } else { 1.0 / 1.15 };
                let cursor = (ev.position.x.as_f32(), ev.position.y.as_f32());
                this.pixiv_preview_zoom_at(factor, cursor);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(p) = this.pixiv.preview.as_mut() {
                        p.drag_start = Some((ev.position.x.as_f32(), ev.position.y.as_f32(), p.dx, p.dy));
                        p.moved = false;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let multi = this
                        .pixiv
                        .preview
                        .as_ref()
                        .and_then(|p| p.current().cloned())
                        .map(|it| this.page_count_of(&it) >= 2)
                        .unwrap_or(false);
                    if multi {
                        this.pixiv_preview_cycle_page(1, cx);
                    } else {
                        this.pixiv_close_preview(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.pixiv_close_preview(cx);
                    this.switch_page(Page::Gallery, cx);
                }),
            )
            .on_click(cx.listener(|this, ev: &gpui_kit::ClickEvent, _, cx| {
                cx.stop_propagation();
                let Some(p) = this.pixiv.preview.as_mut() else { return };
                if p.suppress_click {
                    p.suppress_click = false;
                    return;
                }
                if p.moved {
                    p.moved = false;
                    return;
                }
                if ev.modifiers().control {
                    return;
                }
                this.pixiv_close_preview(cx);
            }));

        if let Some((image, w, h)) = img_ready {
            let s = (vw * 0.9 / w as f32).min(vh / h as f32).min(1.0);
            let fit_w = w as f32 * s;
            let fit_h = h as f32 * s;
            let draw_w = fit_w * p.scale * image_scale;
            let draw_h = fit_h * p.scale * image_scale;
            let left = vw / 2.0 - draw_w / 2.0 + p.dx;
            let top = vh / 2.0 - draw_h / 2.0 + p.dy;
            stage = stage.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(draw_w))
                    .h(px(draw_h))
                    .child(img(image).size_full().object_fit(gpui_kit::ObjectFit::Fill)),
            );
        }
        if show_loader {
            stage = stage.child(Spinner::new().color(rgb(PRIMARY).into()));
        }
        if show_error {
            stage = stage.child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("图片加载失败"),
            );
        }

        // nav zones
        if count > 1 {
            if p.hover_left > 0.01 {
                stage = stage.child(
                    crate::ui::preview_nav("px-prev", true, p.hover_left)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.pixiv_preview_step(-1, cx);
                        })),
                );
            }
            if p.hover_right > 0.01 {
                stage = stage.child(
                    crate::ui::preview_nav("px-next", false, p.hover_right)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.pixiv_preview_step(1, cx);
                        })),
                );
            }
        }

        // page indicator
        if page_count >= 2 {
            stage = stage.child(
                div()
                    .absolute()
                    .bottom(px(20.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("px-page-ind")
                            .px(px(12.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .bg(rgb(BG))
                            .shadow_sm()
                            .hover(|s| s.bg(rgb(BG_SUBTLE)))
                            .text_color(rgb(TEXT))
                            .text_size(px(12.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.pixiv_preview_cycle_page(1, cx);
                            }))
                            .child(format!("{} / {}P", page + 1, page_count)),
                    ),
            );
        }

        // info glass
        let glass_w = 760.0f32.min(vw - 48.0);
        let open = p.top_hover;
        let detail_dims = match (&detail, ()) {
            (Some(d), _) if d.width > 0 && d.height > 0 => format!("{} × {}", d.width, d.height),
            _ => "—".into(),
        };
        let collapsed_dims = if page_count > 1 {
            format!("{detail_dims} · {page_count}P")
        } else {
            detail_dims.clone()
        };
        let raw_title = detail.as_ref().map(|d| d.title.clone()).filter(|t| !t.is_empty()).unwrap_or(item.title.clone());
        let author = detail.as_ref().map(|d| d.author.clone()).filter(|a| !a.is_empty()).unwrap_or(item.author.clone());
        let account = detail.as_ref().map(|d| d.author_account.clone()).unwrap_or_default();
        let show_id = detail.as_ref().map(|d| d.id).unwrap_or(0);
        let stat_line = {
            let pages = page_count.max(1);
            let view = detail.as_ref().map(|d| d.total_view);
            let marks = detail.as_ref().map(|d| d.total_bookmarks);
            let ratio = match &detail {
                Some(d) => format!("{:.1}%", d.ratio * 100.0),
                None => "—".into(),
            };
            format!(
                "{detail_dims} · {pages} 页 · 浏览 {} · 收藏 {} · 收藏率 {ratio}",
                num_wan(view),
                num_wan(marks)
            )
        };
        let level_label = match detail.as_ref().map(|d| d.restrict) {
            Some(1) => Some("R-18"),
            Some(2) => Some("R-18G"),
            _ => None,
        };
        let glass_bookmarked = detail.as_ref().map(|d| d.bookmarked).unwrap_or(false);
        let web_url = detail.as_ref().map(|d| d.web_url.clone()).unwrap_or_default();
        let glass_bookmarkable = self.pixiv.bookmarkable;
        let _ = (title, );

        let collapsed = div()
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .when(open, |d| d.opacity(0.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(TEXT))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(raw_title.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(collapsed_dims),
            );

        let mut foot_actions = div().flex().items_center().gap(px(6.0)).flex_shrink_0();
        if !web_url.is_empty() {
            let u = web_url.clone();
            foot_actions = foot_actions.child(
                glass_pill(
                    SharedString::from("px-g-open"),
                    false,
                    false,
                    false,
                    Some(Box::new(move |_, _, cx| {
                        cx.stop_propagation();
                        open_url(&u);
                    })),
                )
                .child(format!("pixiv #{show_id}")),
            );
        } else {
            foot_actions = foot_actions.child(
                glass_pill(SharedString::from("px-g-open"), true, false, false, None).child(format!("#{show_id}")),
            );
        }
        let _ = &mut foot_actions;
        let content = div()
            .id("px-glass-content")
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .px(px(20.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(9.0))
            .when(!open, |d| d.opacity(0.0))
            .when(open, |d| {
                d.on_click(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_: &gpui_kit::MouseDownEvent, _, cx| cx.stop_propagation())
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(13.0))
                    .text_color(rgb(TEXT))
                    .child(div().text_color(rgb(TEXT_SECONDARY)).child(format!("{} / {}", idx + 1, count)))
                    .child(div().w(px(1.0)).h(px(14.0)).bg(rgb(BORDER_STRONG)))
                    .child(
                        div()
                            .text_size(px(17.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .max_w(px(glass_w * 0.55))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(raw_title.clone()),
                    )
                    .when_some(level_label, |d, lbl| {
                        d.child(
                            div()
                                .px(px(7.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(rgb(ERROR_BG))
                                .text_color(rgb(DANGER))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(lbl),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(author)
                    .when(!account.is_empty(), |d| {
                        d.child(div().text_color(rgb(TEXT_SECONDARY)).child(format!("@{account}")))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(stat_line),
                    )
                    .child(
                        div()
                            .id("px-glass-foot")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(foot_actions)
                            .child(
                                glass_pill(
                                    SharedString::from("px-g-bm"),
                                    false,
                                    glass_bookmarked,
                                    !glass_bookmarkable,
                                    Some(Box::new(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !this.pixiv.bookmarkable {
                                            return;
                                        }
                                        this.toggle_bookmark(show_id, cx);
                                    }))),
                                )
                                .child(
                                    Icon::new(if glass_bookmarked { IconName::StarFill } else { IconName::Star })
                                        .with_size(px(12.0)),
                                )
                                .child(if glass_bookmarked { "已收藏" } else { "收藏" }),
                            )
                            .child(
                                glass_pill(
                                    SharedString::from("px-g-imp"),
                                    false,
                                    false,
                                    false,
                                    Some(Box::new(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.import_illust(show_id, cx);
                                    }))),
                                )
                                .child(Icon::new(IconName::ArrowDown).with_size(px(12.0)))
                                .child("导入图库"),
                            ),
                    ),
            );

        let glass = div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .flex()
            .justify_center()
            .child(
                crate::ui::preview_info(glass_w, if open { 124.0 } else { 30.0 })
                    .child(collapsed)
                    .child(content),
            );
        stage = stage.child(glass);

        // actions
        let zoomed = p.scale != 1.0 || p.dx != 0.0 || p.dy != 0.0;
        if zoomed {
            stage = stage.child(
                crate::ui::preview_action("px-reset-zoom")
                    .absolute()
                    .top(px(16.0))
                    .right(px(16.0))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(p) = this.pixiv.preview.as_mut() {
                            p.scale = 1.0;
                            p.dx = 0.0;
                            p.dy = 0.0;
                        }
                        cx.notify();
                    }))
                    .child(Icon::new(IconName::Maximize).with_size(px(16.0))),
            );
        }
        stage.into_any_element()
    }
}

fn fit_width(w: u32, h: u32, vw: f32, vh: f32) -> f32 {
    if w == 0 || h == 0 {
        return 0.0;
    }
    let s = (vw * 0.9 / w as f32).min(vh / h as f32).min(1.0);
    w as f32 * s
}

fn kbd_span(text: &'static str) -> gpui_kit::Div {
    div()
        .px(px(5.0))
        .py(px(1.0))
        .border_1()
        .border_b_2()
        .border_color(rgb(BORDER_STRONG))
        .rounded(px(4.0))
        .bg(rgb(BG_SUBTLE))
        .font_family("Consolas")
        .text_size(px(11.0))
        .child(text)
}

#[allow(dead_code)]
fn _unused() {
    let _ = open_configured_gallery;
    let _ = Settings::default();
    let _ = Group::Sfw;
    let _ = source::default_source;
}
