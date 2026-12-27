use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::*;
use gpui_kit::{Context, Subscription, Window};

use photohub_core::gallery::ImageInfo;
use photohub_core::pixiv::{PixivService, Snapshot};
use photohub_core::{settings, Gallery};

use crate::gallery::{GalPhase, GalleryUi, PreviewState as GalPreview};
use crate::images::{release_assets, ImageCache, IMAGE_CACHE_BUDGET};
use crate::messages::UiMsg;
use crate::pixiv::{PixivPhase, PixivUi};
use crate::util::*;
use crate::theme::*;
use crate::ui::Motion;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Gallery,
    Pixiv,
}

pub struct Toast {
    pub msg: String,
    pub error: bool,
    pub until: Instant,
}

#[derive(Clone, Debug)]
pub struct Restore {
    pub page: i32,
    pub scroll: f64,
    pub page_top: f64,
    pub token: u64,
}

pub struct AppView {
    pub page: Page,
    pub tx: Sender<UiMsg>,
    pub rx: Receiver<UiMsg>,
    pub images: ImageCache,
    pub gallery: Option<std::sync::Arc<Gallery>>,
    pub gal: GalleryUi,
    pub pixiv: PixivUi,
    pub toast: Option<Toast>,
    pub window_size: (f32, f32),
    pub window_handle: Option<gpui_kit::WindowHandle<gpui_kit::component::Root>>,
    pub _key_sub: Option<Subscription>,
    pub _activation_sub: Option<Subscription>,
    pub _bounds_sub: Option<Subscription>,
    pub sidebar_expanded: bool,
    pub sidebar_progress: f32,
    sidebar_motion: Motion,
    workspace_motion: Motion,
    preview_motion: [Motion; 2],
    pub clock: String,
    pub started: bool,
    pub import_refresh_pending: bool,
    pub last_release: Option<Instant>,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<UiMsg>();
        let st = settings::load();

        let setup_default = settings::library_from_env_or_settings(&st).unwrap_or_default();
        let setup_path = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 D:\\Pictures")
                .default_value(setup_default)
        });
        let detail_tag = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入标签，回车添加")
        });
        let artist = cx.new(|cx| InputState::new(window, cx).placeholder("画师 UID"));
        let filter_min = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        let rate_slider = cx.new(|_| {
            SliderState::new().min(0.0).max(60.0).step(1.0).default_value(10.0f32)
        });
        let login_text = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("pixiv://account/login?code=...")
        });

        let tag_enter = cx.subscribe(&detail_tag, |this, _input, ev: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(ev, gpui_kit::component::input::InputEvent::PressEnter { .. }) {
                this.gal_add_draft_tag(cx);
            }
        });
        let artist_enter = cx.subscribe(&artist, |this, _input, ev: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(ev, gpui_kit::component::input::InputEvent::PressEnter { .. }) {
                this.pixiv_artist_submit(cx);
            }
        });

        let tier = if st.tier == "medium" || st.tier == "main" {
            st.tier.clone()
        } else {
            "large".to_string()
        };

        let mut view = AppView {
            page: Page::Gallery,
            tx: tx.clone(),
            rx,
            images: ImageCache::new(),
            gallery: None,
            gal: GalleryUi::new(setup_path.clone(), detail_tag.clone(), Some(tag_enter)),
            pixiv: PixivUi::new(
                tx,
                tier,
                st.artist_id.trim().to_string(),
                artist.clone(),
                Some(artist_enter),
                filter_min,
                rate_slider,
                login_text,
            ),
            toast: None,
            window_size: (1440.0, 900.0),
            window_handle: None,
            _key_sub: None,
            _activation_sub: None,
            _bounds_sub: None,
            sidebar_expanded: true,
            sidebar_progress: 1.0,
            sidebar_motion: Motion::new(1.0, 1.0, 0, cx),
            workspace_motion: Motion::new(1.0, 1.0, 0, cx),
            preview_motion: std::array::from_fn(|_| Motion::new(1.0, 1.0, 0, cx)),
            clock: local_hhmm(),
            started: false,
            import_refresh_pending: false,
            last_release: None,
        };
        let slider_entity = view.pixiv.rate_slider.clone();
        let rate_sub = cx.subscribe(&slider_entity, |_this: &mut AppView, _s, _ev: &SliderEvent, cx| {
            cx.notify();
        });
        view.pixiv.rate_sub = Some(rate_sub);
        view
    }

    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.started {
            return;
        }
        self.started = true;
        self.window_handle = window.window_handle().downcast::<gpui_kit::component::Root>();
        apply_window_chrome(window);

        // 标题栏红绿灯需要感知窗口激活状态（失焦时变灰、隐藏符号）。
        let activation = cx.observe_window_activation(window, |_this, _window, cx| {
            cx.notify();
        });
        self._activation_sub = Some(activation);

        // 最大化/全屏/还原时同步窗口逻辑尺寸，并触发布局重新计算。
        let bounds = cx.observe_window_bounds(window, |this, window, cx| {
            let size = window.viewport_size();
            this.window_size = (size.width.as_f32(), size.height.as_f32());
            cx.notify();
        });
        self._bounds_sub = Some(bounds);

        let weak = cx.weak_entity();
        let sub = cx.intercept_keystrokes(move |ev, window, cx| {
            if window.has_focused_input(cx) {
                return;
            }
            let key = ev.keystroke.key.to_ascii_lowercase();
            if key == "f11" {
                window.toggle_fullscreen();
                cx.stop_propagation();
                return;
            }
            if !matches!(key.as_str(), "escape" | "left" | "right" | "delete" | "backspace") {
                return;
            }
            let handled = weak
                .update(cx, |view, cx| view.on_key(&key, cx))
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        self._key_sub = Some(sub);

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                if this.update(cx, |view, cx| view.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        self.boot_gallery(cx);
        self.boot_pixiv(cx);
        cx.notify();
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, error: bool, ms: u64) {
        self.toast = Some(Toast {
            msg: msg.into(),
            error,
            until: Instant::now() + Duration::from_millis(ms),
        });
    }

    pub fn on_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.preview_exit_in_progress() {
            return true;
        }
        match self.page {
            Page::Gallery => {
                if key == "escape" {
                    if self.gal.preview.is_some() {
                        self.gal_close_preview(cx);
                        return true;
                    }
                    return false;
                }
                if let Some(p) = self.gal.preview.as_mut() {
                    match key {
                        "left" => {
                            self.gal_preview_step(-1, cx);
                            return true;
                        }
                        "right" => {
                            self.gal_preview_step(1, cx);
                            return true;
                        }
                        "delete" | "backspace" => {
                            if let Some(img) = p.items.get(p.index).cloned() {
                                self.gal_preview_delete(img, cx);
                            }
                            return true;
                        }
                        _ => return false,
                    }
                }
                if matches!(key, "delete" | "backspace") {
                    if let Some(id) = self.gal.hovered {
                        if let Some(img) = self.gal.images.iter().find(|i| i.id == id).cloned() {
                            self.gal_delete_image(img, cx);
                            return true;
                        }
                    }
                }
                false
            }
            Page::Pixiv => {
                if let Some(_p) = self.pixiv.preview.as_mut() {
                    match key {
                        "escape" => {
                            self.pixiv_close_preview(cx);
                            true
                        }
                        "left" => {
                            self.pixiv_preview_step(-1, cx);
                            true
                        }
                        "right" => {
                            self.pixiv_preview_step(1, cx);
                            true
                        }
                        _ => false,
                    }
                } else {
                    false
                }
            }
        }
    }

    pub fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        loop {
            match self.rx.try_recv() {
                Ok(msg) => {
                    self.handle_msg(msg, cx);
                    changed = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }
        let now = Instant::now();
        if let Some(t) = &self.toast {
            if now >= t.until {
                self.toast = None;
                changed = true;
            }
        }
        let clock = local_hhmm();
        if clock != self.clock {
            self.clock = clock;
            changed = true;
        }
        if self.gal_tick(cx) {
            changed = true;
        }
        if self.pixiv_tick(cx) {
            changed = true;
        }
        // 预览/滚动都会让“最近可见”的集合变化，每帧检查一次缓存预算。
        self.images.cancel_stale_loading();
        if self.enforce_image_memory(cx) {
            // 释放后需要再渲染一帧，GPUI 才会回收已无引用的 GPU 纹理瓦片。
            changed = true;
        }
        // 滚动/翻页停止且加载队列清空后，把进程堆里已释放的大块内存归还系统。
        if let Some(t) = self.last_release {
            if now.duration_since(t) >= Duration::from_millis(400) && !self.images.has_loading() {
                self.last_release = None;
                trim_process_heap();
            }
        }
        if changed {
            cx.notify();
        }
        changed
    }

    /// Eagle 式内存管理：
    /// - 预览模式下只保留当前窗口（当前 ± 1 张）的预览大图，窗口外的立即释放；
    ///   关闭预览后释放全部预览大图（网格缩略图另行保留）。
    /// - 其余图片走 IMAGE_CACHE_BUDGET（64MB 估算）的 LRU，淘汰时同步清掉 GPUI 解码缓存。
    pub fn enforce_image_memory(&mut self, cx: &mut Context<Self>) -> bool {
        let gal_keep: Vec<String> = if self.page == Page::Gallery || self.preview_is_closing(Page::Gallery) {
            match self.gal.preview.as_ref() {
                Some(p) if !p.items.is_empty() => {
                    let n = p.items.len() as i32;
                    (-1..=1i32)
                        .filter_map(|d| {
                            let idx = (p.index as i32 + d).rem_euclid(n) as usize;
                            p.items.get(idx).map(|it| format!("gal:xx:{}:{}", it.id, it.md5sum))
                        })
                        .collect()
                }
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let pixiv_orig_keep: Option<String> = if self.page == Page::Pixiv || self.preview_is_closing(Page::Pixiv) {
            self.pixiv
                .preview
                .as_ref()
                .and_then(|p| p.current().map(|it| crate::pixiv::px_key("orig", it.id, p.page)))
        } else {
            None
        };

        for k in &gal_keep {
            self.images.touch(k);
        }
        if let Some(k) = &pixiv_orig_keep {
            self.images.touch(k);
        }

        let mut release = self.images.drop_where(|k| {
            if k.starts_with("gal:xx:") {
                return !gal_keep.iter().any(|g| g == k);
            }
            if k.starts_with("px:orig:") {
                return pixiv_orig_keep.as_deref() != Some(k);
            }
            false
        });
        release.extend(self.images.evict_over(IMAGE_CACHE_BUDGET));
        let released = !release.is_empty();
        release_assets(release, cx);
        if released {
            self.last_release = Some(Instant::now());
        }
        released
    }

    pub fn handle_msg(&mut self, msg: UiMsg, cx: &mut Context<Self>) {
        match msg {
            UiMsg::GalleryBoot(res) => self.on_gallery_boot(res, cx),
            UiMsg::SetupDone(res) => self.on_setup_done(res, cx),
            UiMsg::GalleryList { reset, epoch, result } => self.on_gallery_list(reset, epoch, result, cx),
            UiMsg::GalleryTags(tags) => {
                self.gal.tags = tags;
                cx.notify();
            }
            UiMsg::GallerySyncDone(res) => {
                self.gal.syncing = false;
                match res {
                    Ok(()) => {
                        self.gal_reload_all(cx);
                    }
                    Err(e) => {
                        self.gal.error = Some(e);
                    }
                }
                cx.notify();
            }
            UiMsg::ImageLoaded { key, image, w, h } => {
                if self.images.set_loaded(&key, image, w, h) {
                    self.on_image_loaded(&key, cx);
                    self.enforce_image_memory(cx);
                    cx.notify();
                }
            }
            UiMsg::ImageFailed { key } => {
                self.images.set_failed(&key);
                cx.notify();
            }
            UiMsg::FoldersPicked(res) => self.on_folder_picked(res, cx),
            UiMsg::CopyDone { result, elapsed_ms } => self.on_copy_done(result, elapsed_ms, cx),
            UiMsg::PixivStarted(res) => self.on_pixiv_started(res, cx),
            UiMsg::PixivEvent(ev) => self.on_pixiv_event(ev, cx),
            UiMsg::LoginDone(res) => self.on_login_done(res, cx),
            UiMsg::BookmarkDone { illust_id, bookmarked, result } => {
                self.on_bookmark_done(illust_id, bookmarked, result, cx)
            }
            UiMsg::FollowDone { user_id, name, following, result } => {
                self.on_follow_done(user_id, name, following, result, cx)
            }
            UiMsg::FollowingDone { more, result } => self.on_following_done(more, result, cx),
            UiMsg::CaptureToggleDone { enable, result } => self.on_capture_toggle_done(enable, result, cx),
            UiMsg::TagsSaved { image_id, result } => self.on_tags_saved(image_id, result, cx),
        }
    }

    pub fn switch_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.workspace_motion = Motion::new(0.0, 1.0, 180, cx);
        if page == Page::Pixiv {
            self.pixiv_on_shown(cx);
        } else if self.import_refresh_pending {
            self.import_refresh_pending = false;
            self.gal_reload_all(cx);
        }
        self.enforce_image_memory(cx);
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_expanded = !self.sidebar_expanded;
        let target = if self.sidebar_expanded { 1.0 } else { 0.0 };
        self.sidebar_motion = Motion::new(self.sidebar_motion.value(Instant::now()), target, 220, cx);
        cx.notify();
    }

    pub fn sidebar_w(&self) -> f32 {
        SIDEBAR_W_COLLAPSED + (SIDEBAR_W - SIDEBAR_W_COLLAPSED) * self.sidebar_progress
    }

    fn has_preview(&self, page: Page) -> bool {
        match page {
            Page::Gallery => self.gal.preview.is_some(),
            Page::Pixiv => self.pixiv.preview.is_some(),
        }
    }

    fn preview_is_closing(&self, page: Page) -> bool {
        self.has_preview(page) && self.preview_motion[page as usize].target == 0.0
    }

    pub fn preview_exit_in_progress(&self) -> bool {
        self.preview_is_closing(Page::Gallery) || self.preview_is_closing(Page::Pixiv)
    }

    pub fn preview_covers_grid(&self, page: Page) -> bool {
        let motion = &self.preview_motion[page as usize];
        self.has_preview(page) && motion.target == 1.0 && !motion.is_running(Instant::now())
    }

    pub fn animate_preview_open(&mut self, page: Page, cx: &App) {
        self.preview_motion[page as usize] = Motion::new(0.0, 1.0, 190, cx);
    }

    pub fn animate_preview_close(&mut self, page: Page, cx: &mut Context<Self>) {
        if !self.has_preview(page) || self.preview_is_closing(page) {
            return;
        }
        let motion = &mut self.preview_motion[page as usize];
        *motion = Motion::new(motion.value(Instant::now()), 0.0, 145, cx);
        cx.notify();
    }

    fn finish_preview_exits(&mut self, now: Instant, cx: &mut Context<Self>) {
        let mut closed = false;
        for page in [Page::Gallery, Page::Pixiv] {
            if self.preview_is_closing(page) && !self.preview_motion[page as usize].is_running(now) {
                match page {
                    Page::Gallery => self.gal.preview = None,
                    Page::Pixiv => self.pixiv.preview = None,
                }
                closed = true;
            }
        }
        if closed {
            self.enforce_image_memory(cx);
        }
    }

    /// 主内容卡片（圆角面板）的宽度。
    pub fn content_w(&self) -> f32 {
        (self.window_size.0 - BODY_PAD * 3.0 - self.sidebar_w()).max(120.0)
    }

    /// 主内容卡片（圆角面板）的高度。
    pub fn content_h(&self) -> f32 {
        (self.window_size.1 - TITLEBAR_H - STATUSBAR_H - BODY_PAD * 2.0).max(120.0)
    }

    /// 主内容卡片在窗口坐标中的水平中心，用于拖拽分区的左右判定。
    pub fn content_center_x(&self) -> f32 {
        BODY_PAD + self.sidebar_w() + BODY_PAD + self.content_w() * 0.5
    }

    fn render_toast(&self) -> impl IntoElement {
        let Some(t) = &self.toast else {
            return div().into_any_element();
        };
        let bg = if t.error { ERROR_BG } else { BG };
        div()
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(48.0))
            .flex()
            .justify_center()
            .child(
                div()
                    .max_w(px(560.0))
                    .px(px(18.0))
                    .py(px(10.0))
                    .rounded(px(8.0))
                    .shadow_md()
                    .border_1()
                    .border_color(rgb(if t.error { ERROR_BORDER } else { BORDER }))
                    .bg(rgb(bg))
                    .text_color(rgb(if t.error { DANGER } else { TEXT }))
                    .text_sm()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(t.msg.clone())
                    .with_animation("toast-in", Animation::new(Duration::from_millis(160)), |view, progress| {
                        view.relative().top(px(7.0 * (1.0 - progress).powi(2))).opacity(progress)
                    }),
            )
            .into_any_element()
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        self.window_size = (size.width.as_f32() as f32, size.height.as_f32() as f32);
        let now = Instant::now();
        self.sidebar_progress = self.sidebar_motion.value(now);
        self.finish_preview_exits(now, cx);
        self.images.frame_begin();

        let content = match self.page {
            Page::Gallery => self.render_gallery(window, cx),
            Page::Pixiv => self.render_pixiv(window, cx),
        };
        let workspace_progress = self.workspace_motion.value(now);
        let direction = if self.page == Page::Gallery { -1.0 } else { 1.0 };
        let content = div()
            .relative()
            .left(px(direction * 14.0 * (1.0 - workspace_progress)))
            .size_full()
            .flex()
            .opacity(0.25 + 0.75 * workspace_progress)
            .child(content);
        let toast = self.render_toast();

        let titlebar = self.render_titlebar(window, cx);
        let sidebar = self.render_sidebar(cx);
        let statusbar = self.render_statusbar();

        let mut root = div()
            .id("app-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CHROME_BG))
            .text_color(rgb(TEXT))
            .text_sm()
            .overflow_hidden()
            .on_mouse_move(cx.listener(|this, ev: &gpui_kit::MouseMoveEvent, _window, cx| {
                this.on_root_mouse_move(ev, cx);
            }))
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, ev: &gpui_kit::MouseUpEvent, _window, cx| {
                    this.on_root_mouse_up(ev, cx);
                }),
            )
            .child(titlebar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap(px(BODY_PAD))
                    .px(px(BODY_PAD))
                    .child(sidebar)
                    .child(
                        div()
                            .id("content-card")
                            .relative()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .flex()
                            .rounded(px(10.0))
                            .shadow_sm()
                            .border_1()
                            .border_color(rgb(BORDER))
                            .bg(rgb(BG))
                            .overflow_hidden()
                            .child(content),
                    ),
            )
            .child(statusbar)
            .child(toast);

        let mut animating = self.sidebar_motion.is_running(now) || self.workspace_motion.is_running(now);
        for page in [Page::Gallery, Page::Pixiv] {
            if !self.has_preview(page) || (page != self.page && !self.preview_is_closing(page)) {
                continue;
            }
            let motion = &self.preview_motion[page as usize];
            let progress = motion.value(now);
            animating |= motion.is_running(now);
            let image_scale = 0.96 + 0.04 * progress;
            let preview = match page {
                Page::Gallery => self.render_gallery_preview(image_scale, cx),
                Page::Pixiv => self.render_pixiv_preview(image_scale, cx),
            };
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .opacity(progress)
                    .child(preview)
                    .when(self.preview_is_closing(page), |view| {
                        view.child(div().absolute().inset_0().occlude())
                    }),
            );
        }
        if animating {
            window.request_animation_frame();
        }
        root
    }
}

#[allow(dead_code)]
pub fn _types(_: &PixivService, _: &Snapshot, _: &ImageInfo, _: &GalPhase, _: &PixivPhase, _: &GalPreview) {}
