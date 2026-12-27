use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use gpui_kit::{Context, FontWeight, MouseButton, SharedString, Subscription, Window};

use photohub_core::gallery::{ImageBasic, ImageInfo, ListQuery, SetInfo, TagRef, TagItem};
use photohub_core::{settings, Gallery};

use crate::app::{AppView, Page};
use crate::images::{queue_load, ImgState};
use crate::messages::UiMsg;
use crate::util::*;
use crate::theme::*;
use crate::ui::{code_span, notice_box, pill};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GalPhase {
    Boot,
    Setup,
    Ready,
}

#[derive(Clone, Debug)]
pub struct DraftTag {
    pub id: Option<i64>,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DragHover {
    None,
    Delete,
    LevelLeft,
    LevelRight,
}

#[derive(Clone, Debug)]
pub struct DragState {
    pub id: i64,
    #[allow(dead_code)]
    pub name: String,
    pub start: (f32, f32),
    pub pos: (f32, f32),
    pub active: bool,
    pub hover: DragHover,
}

pub struct PreviewState {
    pub items: Vec<ImageBasic>,
    pub index: usize,
    pub scale: f32,
    pub dx: f32,
    pub dy: f32,
    pub drag_start: Option<(f32, f32, f32, f32)>,
    pub moved: bool,
    pub suppress_click: bool,
    pub hover_left: f32,
    pub hover_right: f32,
    pub top_hover: bool,
    pub tags: Vec<TagRef>,
    pub tags_loading: bool,
    #[allow(dead_code)]
    pub info_cache: HashMap<i64, Vec<TagRef>>,
}

impl PreviewState {
    fn new(items: Vec<ImageBasic>, index: usize, info_cache: HashMap<i64, Vec<TagRef>>) -> Self {
        PreviewState {
            items,
            index,
            scale: 1.0,
            dx: 0.0,
            dy: 0.0,
            drag_start: None,
            moved: false,
            suppress_click: false,
            hover_left: 0.0,
            hover_right: 0.0,
            top_hover: false,
            tags: Vec::new(),
            tags_loading: true,
            info_cache,
        }
    }

    pub fn current(&self) -> Option<&ImageBasic> {
        self.items.get(self.index)
    }
}

pub struct GalleryUi {
    pub phase: GalPhase,
    pub setup_path: Entity<InputState>,
    pub setup_busy: bool,
    pub setup_picking: bool,
    pub setup_started_at: Option<Instant>,
    pub setup_elapsed: u64,
    pub setup_error: String,
    pub setup_notice: String,
    pub setup_message: String,
    pub pending_setup_path: Option<String>,
    pub images: Vec<ImageBasic>,
    pub total: usize,
    pub page: usize,
    pub loading: bool,
    pub list_epoch: u64,
    pub level: i64,
    pub sort: String,
    pub order: String,
    pub tags: Vec<TagItem>,
    pub detail: Option<ImageInfo>,
    pub detail_editing: bool,
    pub draft_tags: Vec<DraftTag>,
    pub detail_error: Option<String>,
    pub detail_saving: bool,
    pub detail_tag_input: Entity<InputState>,
    pub preview: Option<PreviewState>,
    pub info_cache: HashMap<i64, Vec<TagRef>>,
    pub hovered: Option<i64>,
    pub syncing: bool,
    pub error: Option<String>,
    pub scroll: gpui_kit::ScrollHandle,
    pub last_scroll_top: f32,
    pub layout: MasonryLayout,
    pub grid_order: Vec<i64>,
    pub drag: Option<DragState>,
    pub suppress_card_click: bool,
    pub deleted_until: Option<Instant>,
    pub pending_clear_tag_input: bool,
    pub _tag_sub: Option<Subscription>,
}

impl GalleryUi {
    pub fn new(setup_path: Entity<InputState>, detail_tag_input: Entity<InputState>, tag_sub: Option<Subscription>) -> Self {
        GalleryUi {
            phase: GalPhase::Boot,
            setup_path,
            setup_busy: false,
            setup_picking: false,
            setup_started_at: None,
            setup_elapsed: 0,
            setup_error: String::new(),
            setup_notice: String::new(),
            setup_message: String::new(),
            pending_setup_path: None,
            images: Vec::new(),
            total: 0,
            page: 0,
            loading: false,
            list_epoch: 0,
            level: 1,
            sort: "size".into(),
            order: "desc".into(),
            tags: Vec::new(),
            detail: None,
            detail_editing: false,
            draft_tags: Vec::new(),
            detail_error: None,
            detail_saving: false,
            detail_tag_input,
            preview: None,
            info_cache: HashMap::new(),
            hovered: None,
            syncing: false,
            error: None,
            scroll: gpui_kit::ScrollHandle::new(),
            last_scroll_top: 0.0,
            layout: MasonryLayout::default(),
            grid_order: Vec::new(),
            drag: None,
            suppress_card_click: false,
            deleted_until: None,
            pending_clear_tag_input: false,
            _tag_sub: tag_sub,
        }
    }
}

impl AppView {
    // ---------- boot / setup ----------

    pub fn boot_gallery(&mut self, cx: &mut Context<Self>) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let st = settings::load();
            let Some(root) = settings::library_from_env_or_settings(&st) else {
                let _ = tx.send(UiMsg::GalleryBoot(Err(String::new())));
                return;
            };
            let path = std::path::PathBuf::from(root);
            let res = Gallery::open(&path);
            let _ = tx.send(UiMsg::GalleryBoot(res));
        });
        let _ = cx;
    }

    pub fn on_gallery_boot(&mut self, res: Result<Arc<Gallery>, String>, cx: &mut Context<Self>) {
        match res {
            Ok(g) => {
                self.gallery = Some(g);
                self.gal.phase = GalPhase::Ready;
                self.gal.setup_message.clear();
                self.pixiv_update_gallery();
                self.reset_gallery_lists(cx);
            }
            Err(msg) => {
                self.gal.phase = GalPhase::Setup;
                self.gal.setup_message = msg;
            }
        }
        cx.notify();
    }

    pub fn reset_gallery_lists(&mut self, cx: &mut Context<Self>) {
        self.gal.images.clear();
        self.gal.total = 0;
        self.gal.page = 0;
        self.gal.loading = false;
        self.gal.error = None;
        self.gal.detail = None;
        self.gal.preview = None;
        self.gal.hovered = None;
        self.gal.drag = None;
        self.gal.scroll.set_offset(gpui_kit::point(px(0.0), px(0.0)));
        self.gal.last_scroll_top = 0.0;
        self.gal_refresh_tags(cx);
        self.gal_load_images(true, cx);
    }

    pub fn gal_refresh_tags(&mut self, cx: &mut Context<Self>) {
        let Some(g) = self.gallery.clone() else { return };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            if let Ok(tags) = g.get_tags() {
                let _ = tx.send(UiMsg::GalleryTags(tags));
            }
        });
        let _ = cx;
    }

    pub fn gal_reload_all(&mut self, cx: &mut Context<Self>) {
        self.gal_refresh_tags(cx);
        self.gal_load_images(true, cx);
    }

    pub fn gal_load_images(&mut self, reset: bool, cx: &mut Context<Self>) {
        let Some(g) = self.gallery.clone() else { return };
        if self.gal.loading && !reset {
            return;
        }
        if reset && self.gal.loading {
            // Allow a reset load to supersede an in-flight one via the epoch.
        }
        if reset {
            self.gal.list_epoch = self.gal.list_epoch.wrapping_add(1);
            self.gal.scroll.set_offset(gpui_kit::point(px(0.0), px(0.0)));
            self.gal.last_scroll_top = 0.0;
        }
        let pg = if reset { 0usize } else { self.gal.page + 1 };
        let epoch = self.gal.list_epoch;
        self.gal.loading = true;
        self.gal.error = None;
        let q = ListQuery {
            page: pg as i64,
            per_page: 60,
            level: Some(self.gal.level),
            author: None,
            sort: Some(self.gal.sort.clone()),
            order: Some(self.gal.order.clone()),
            tag_id: None,
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = g
                .list_images(&q)
                .map(|r| (r.images, r.paging.total_count.max(0) as usize));
            let _ = tx.send(UiMsg::GalleryList { reset, epoch, result: res });
        });
        let _ = cx;
    }

    pub fn on_gallery_list(
        &mut self,
        reset: bool,
        epoch: u64,
        result: Result<(Vec<ImageBasic>, usize), String>,
        cx: &mut Context<Self>,
    ) {
        if epoch != self.gal.list_epoch {
            return;
        }
        self.gal.loading = false;
        match result {
            Ok((imgs, total)) => {
                if reset {
                    self.gal.images = imgs;
                    self.gal.total = total;
                    self.gal.page = 0;
                } else {
                    self.gal.images.extend(imgs);
                    self.gal.total = total;
                    self.gal.page += 1;
                }
            }
            Err(e) => {
                self.gal.error = Some(e);
            }
        }
        cx.notify();
    }

    pub fn pick_folder(&mut self, cx: &mut Context<Self>) {
        if self.gal.setup_picking || self.gal.setup_busy {
            return;
        }
        self.gal.setup_picking = true;
        self.gal.setup_error.clear();
        self.gal.setup_notice.clear();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new().set_title("选择图片文件夹").pick_folder();
            let res = match picked {
                Some(p) => Ok(Some(p.to_string_lossy().to_string())),
                None => Ok(None),
            };
            let _ = tx.send(UiMsg::FoldersPicked(res));
        });
        cx.notify();
    }

    pub fn on_folder_picked(&mut self, res: Result<Option<String>, String>, cx: &mut Context<Self>) {
        self.gal.setup_picking = false;
        match res {
            Ok(Some(path)) => {
                self.gal.pending_setup_path = Some(path);
                self.gal.setup_notice = "已选择文件夹，点击下方按钮开始初始化".into();
                self.gal.setup_error.clear();
            }
            Ok(None) => {
                self.gal.setup_notice = "已取消选择".into();
            }
            Err(e) => {
                self.gal.setup_error = e;
            }
        }
        cx.notify();
    }

    pub fn submit_setup(&mut self, cx: &mut Context<Self>) {
        let p = self.gal.setup_path.read(cx).value().trim().to_string();
        if p.is_empty() {
            self.gal.setup_error = "请选择或输入图片文件夹路径".into();
            cx.notify();
            return;
        }
        if self.gal.setup_busy {
            return;
        }
        self.gal.setup_busy = true;
        self.gal.setup_error.clear();
        self.gal.setup_notice = "正在初始化图库…".into();
        self.gal.setup_started_at = Some(Instant::now());
        self.gal.setup_elapsed = 0;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = Gallery::prepare_library_path(&p).and_then(|prepared| Gallery::open(&prepared));
            let _ = tx.send(UiMsg::SetupDone(res));
        });
        cx.notify();
    }

    pub fn on_setup_done(&mut self, res: Result<Arc<Gallery>, String>, cx: &mut Context<Self>) {
        self.gal.setup_busy = false;
        self.gal.setup_started_at = None;
        match res {
            Ok(g) => {
                self.gal.setup_notice = "图库已就绪，正在刷新…".into();
                self.gallery = Some(g);
                self.gal.phase = GalPhase::Ready;
                self.pixiv_update_gallery();
                self.reset_gallery_lists(cx);
            }
            Err(e) => {
                self.gal.setup_notice.clear();
                self.gal.setup_error = e;
            }
        }
        cx.notify();
    }

    // ---------- topbar actions ----------

    pub fn gal_set_level(&mut self, v: i64, cx: &mut Context<Self>) {
        if self.gal.level == v {
            return;
        }
        self.gal.level = v;
        self.gal_load_images(true, cx);
        cx.notify();
    }

    pub fn gal_set_sort(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.gal.sort == key {
            self.gal.order = if self.gal.order == "asc" { "desc".into() } else { "asc".into() };
        } else {
            self.gal.sort = key.to_string();
            self.gal.order = if key == "author" { "asc".into() } else { "desc".into() };
        }
        self.gal_load_images(true, cx);
        cx.notify();
    }

    pub fn gal_sync(&mut self, cx: &mut Context<Self>) {
        if self.gal.syncing {
            return;
        }
        let Some(g) = self.gallery.clone() else { return };
        self.gal.syncing = true;
        self.gal.error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = g.sync(false).map(|_| ()).map_err(|e| e);
            let _ = tx.send(UiMsg::GallerySyncDone(res));
        });
        cx.notify();
    }

    pub fn gal_reload(&mut self, cx: &mut Context<Self>) {
        self.gal_reload_all(cx);
        cx.notify();
    }

    // ---------- copy / delete / level ----------

    pub fn gal_copy(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(g) = self.gallery.clone() else { return };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let result = g.copy_to_clipboard(id).map_err(|f| f.message);
            let elapsed_ms = t0.elapsed().as_millis();
            let _ = tx.send(UiMsg::CopyDone { result, elapsed_ms });
        });
        let _ = cx;
    }

    pub fn on_copy_done(
        &mut self,
        result: Result<photohub_core::clipboard::CopyResult, String>,
        elapsed_ms: u128,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(r) => {
                let cost = format!("耗时 {}ms", elapsed_ms);
                if r.dib_omitted {
                    self.show_toast(format!("已复制文件（未生成位图，{cost}）"), false, 2600);
                } else if r.downscaled {
                    self.show_toast(format!("已复制（位图压缩至 {}px，{cost}）", r.dib_width), false, 2200);
                } else {
                    self.show_toast(format!("已复制（{cost}）"), false, 2000);
                }
            }
            Err(e) => self.show_toast(e, true, 3000),
        }
        cx.notify();
    }

    pub fn gal_delete_one(&mut self, id: i64) -> Result<(), String> {
        let Some(g) = self.gallery.clone() else { return Err("图库尚未就绪".into()) };
        g.delete_image(id)?;
        self.gal.images.retain(|i| i.id != id);
        self.gal.total = self.gal.total.saturating_sub(1);
        if self.gal.hovered == Some(id) {
            self.gal.hovered = None;
        }
        Ok(())
    }

    pub fn gal_delete_image(&mut self, img: ImageBasic, cx: &mut Context<Self>) {
        match self.gal_delete_one(img.id) {
            Ok(()) => {}
            Err(e) => self.gal.error = Some(e),
        }
        cx.notify();
    }

    pub fn gal_preview_delete(&mut self, img: ImageBasic, cx: &mut Context<Self>) {
        match self.gal_delete_one(img.id) {
            Ok(()) => {
                if let Some(p) = self.gal.preview.as_mut() {
                    if p.items.len() == 1 {
                        self.gal_close_preview(cx);
                        return;
                    }
                    p.items.retain(|i| i.id != img.id);
                    p.index = p.index.min(p.items.len() - 1);
                    p.scale = 1.0;
                    p.dx = 0.0;
                    p.dy = 0.0;
                    self.gal_preview_apply_info(cx);
                }
            }
            Err(e) => self.gal.error = Some(e),
        }
        cx.notify();
    }

    pub fn gal_set_level_drop(&mut self, id: i64, level: i64, cx: &mut Context<Self>) {
        let Some(g) = self.gallery.clone() else { return };
        match g.sync_level(id, level) {
            Ok(()) => {
                self.gal.images.retain(|i| i.id != id);
                self.gal.total = self.gal.total.saturating_sub(1);
                if self.gal.hovered == Some(id) {
                    self.gal.hovered = None;
                }
            }
            Err(e) => self.show_toast(e, true, 3000),
        }
        cx.notify();
    }

    // ---------- detail ----------

    pub fn gal_open_detail(&mut self, img: &ImageBasic, cx: &mut Context<Self>) {
        let Some(g) = self.gallery.clone() else { return };
        match g.get_info(img.id) {
            Ok(info) => {
                self.gal.detail = Some(info);
                self.gal.detail_editing = false;
                self.gal.detail_error = None;
                self.gal.draft_tags.clear();
            }
            Err(e) => self.gal.error = Some(e),
        }
        cx.notify();
    }

    pub fn gal_close_detail(&mut self, cx: &mut Context<Self>) {
        self.gal.detail = None;
        self.gal.detail_editing = false;
        self.gal.detail_error = None;
        cx.notify();
    }

    pub fn gal_start_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.gal.detail.as_ref() else { return };
        self.gal.draft_tags = d
            .tags
            .iter()
            .map(|t| DraftTag { id: Some(t.id), name: t.name.clone() })
            .collect();
        self.gal.detail_error = None;
        self.gal.detail_editing = true;
        let inp = self.gal.detail_tag_input.clone();
        inp.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub fn gal_add_draft_tag(&mut self, cx: &mut Context<Self>) {
        let inp = self.gal.detail_tag_input.clone();
        let name = inp.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        if !self.gal.draft_tags.iter().any(|t| t.name == name) {
            self.gal.draft_tags.push(DraftTag { id: None, name });
        }
        self.gal.pending_clear_tag_input = true;
        cx.notify();
    }

    pub fn gal_remove_draft_tag(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.gal.draft_tags.len() {
            self.gal.draft_tags.remove(index);
            cx.notify();
        }
    }

    pub fn gal_save_tags(&mut self, cx: &mut Context<Self>) {
        if self.gal.detail_saving {
            return;
        }
        let Some(d) = self.gal.detail.clone() else { return };
        let Some(g) = self.gallery.clone() else { return };
        let drafts = self.gal.draft_tags.clone();
        self.gal.detail_saving = true;
        self.gal.detail_error = None;
        let image_id = d.basic.id;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res: Result<Vec<TagRef>, String> = (|| {
                let all = g.get_tags()?;
                let mut ids: Vec<i64> = Vec::new();
                let mut out: Vec<TagRef> = Vec::new();
                for t in drafts {
                    if let Some(id) = t.id {
                        ids.push(id);
                        out.push(TagRef { id, name: t.name });
                    } else if let Some(existing) = all.iter().find(|x| x.name == t.name) {
                        ids.push(existing.id);
                        out.push(TagRef { id: existing.id, name: existing.name.clone() });
                    } else {
                        let created = g.add_tag(&t.name)?;
                        ids.push(created.id);
                        out.push(created);
                    }
                }
                g.set_info(&SetInfo {
                    image_id,
                    tag_ids: ids,
                    multiple_value_mode: Some("replace".into()),
                    ..Default::default()
                })?;
                Ok(out)
            })();
            let _ = tx.send(UiMsg::TagsSaved { image_id, result: res });
        });
        cx.notify();
    }

    pub fn on_tags_saved(
        &mut self,
        image_id: i64,
        result: Result<Vec<TagRef>, String>,
        cx: &mut Context<Self>,
    ) {
        self.gal.detail_saving = false;
        match result {
            Ok(tags) => {
                if let Some(d) = self.gal.detail.as_mut() {
                    if d.basic.id == image_id {
                        d.tags = tags.clone();
                    }
                }
                self.gal.detail_editing = false;
                self.gal.detail_error = None;
                self.gal.info_cache.insert(image_id, tags);
                self.gal_refresh_tags(cx);
            }
            Err(e) => {
                self.gal.detail_error = Some(e);
            }
        }
        cx.notify();
    }

    // ---------- preview ----------

    fn gal_preview_info(&mut self, id: i64, cx: &mut Context<Self>) -> Vec<TagRef> {
        if let Some(t) = self.gal.info_cache.get(&id) {
            return t.clone();
        }
        if let Some(g) = self.gallery.clone() {
            if let Ok(info) = g.get_info(id) {
                let tags = info.tags;
                self.gal.info_cache.insert(id, tags.clone());
                return tags;
            }
        }
        let _ = cx;
        Vec::new()
    }

    pub fn gal_open_preview(&mut self, img: &ImageBasic, ctrl: bool, cx: &mut Context<Self>) {
        if ctrl {
            self.gal_copy(img.id, cx);
            return;
        }
        let by_id: HashMap<i64, ImageBasic> = self.gal.images.iter().map(|i| (i.id, i.clone())).collect();
        let mut items: Vec<ImageBasic> = Vec::new();
        for id in &self.gal.grid_order {
            if let Some(i) = by_id.get(id) {
                items.push(i.clone());
            }
        }
        if items.is_empty() {
            items = self.gal.images.clone();
        }
        let Some(index) = items.iter().position(|i| i.id == img.id) else { return };
        self.gal.preview = Some(PreviewState::new(items, index, self.gal.info_cache.clone()));
        self.animate_preview_open(Page::Gallery, cx);
        self.gal_preview_apply_info(cx);
        self.enforce_image_memory(cx);
        self.gal_preview_preload_neighbors();
        cx.notify();
    }

    fn gal_preview_apply_info(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.gal.preview.as_ref().and_then(|p| p.current().map(|i| i.id)) else {
            return;
        };
        let tags = self.gal_preview_info(id, cx);
        if let Some(p) = self.gal.preview.as_mut() {
            p.tags = tags;
            p.tags_loading = false;
        }
    }

    pub fn gal_preview_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(p) = self.gal.preview.as_mut() else { return };
        let n = p.items.len();
        if n == 0 {
            return;
        }
        let next = ((p.index as i32 + delta + n as i32) % n as i32) as usize;
        p.index = next;
        p.scale = 1.0;
        p.dx = 0.0;
        p.dy = 0.0;
        p.drag_start = None;
        p.moved = false;
        p.suppress_click = false;
        self.gal_preview_apply_info(cx);
        // 立刻丢掉滑出窗口的图片，并预取新窗口里的左右邻居。
        self.enforce_image_memory(cx);
        self.gal_preview_preload_neighbors();
        self.enforce_image_memory(cx);
        cx.notify();
    }

    /// 预取当前预览图的前后各一张（Eagle 式小窗口预读）。
    fn gal_preview_preload_neighbors(&mut self) {
        let Some(p) = self.gal.preview.as_ref() else { return };
        let n = p.items.len();
        if n == 0 {
            return;
        }
        let mut around: Vec<ImageBasic> = Vec::new();
        let mut seen = Vec::new();
        for d in -1..=1i32 {
            let idx = (p.index as i32 + d).rem_euclid(n as i32) as usize;
            if seen.contains(&idx) {
                continue;
            }
            seen.push(idx);
            if let Some(it) = p.items.get(idx) {
                around.push(it.clone());
            }
        }
        for it in around {
            self.ensure_gallery_image("xxlarge", &it);
        }
    }

    pub fn gal_close_preview(&mut self, cx: &mut Context<Self>) {
        self.animate_preview_close(Page::Gallery, cx);
    }

    pub fn on_image_loaded(&mut self, key: &str, cx: &mut Context<Self>) {
        // Gallery preview: once the current image is ready, preload both neighbors.
        let is_current = self.gal.preview.as_ref().map_or(false, |p| {
            p.current()
                .map(|cur| format!("gal:xx:{}:{}", cur.id, cur.md5sum) == key)
                .unwrap_or(false)
        });
        if is_current {
            self.gal_preview_preload_neighbors();
        }
        self.pixiv_on_image_loaded(key, cx);
    }

    fn ensure_gallery_image(&mut self, deriv: &'static str, img: &ImageBasic) -> String {
        let short = match deriv {
            "medium" => "md",
            "xlarge" => "xl",
            "large" => "lg",
            "xxlarge" => "xx",
            other => other,
        };
        let key = format!("gal:{}:{}:{}", short, img.id, img.md5sum);
        if !self.gallery.is_some() {
            return key;
        }
        if let Some(cancel) = self.images.begin_load(&key) {
            let Some(g) = self.gallery.clone() else { return key };
            let tx = self.tx.clone();
            let k = key.clone();
            let id = img.id;
            let c = cancel.clone();
            queue_load(tx, k, cancel, move || {
                let src = g.resolve_image_cancellable(id, Some(deriv), &|| {
                    c.load(std::sync::atomic::Ordering::Relaxed)
                })?;
                std::fs::read(src.path()).map_err(|e| e.to_string())
            });
        }
        key
    }

    // ---------- drag / mouse ----------

    pub fn gal_on_card_down(&mut self, id: i64, name: String, pos: (f32, f32), cx: &mut Context<Self>) {
        self.gal.drag = Some(DragState {
            id,
            name,
            start: pos,
            pos,
            active: false,
            hover: DragHover::None,
        });
        cx.notify();
    }

    fn gal_mouse_move(&mut self, ev: &gpui_kit::MouseMoveEvent, cx: &mut Context<Self>) {
        let pos = (ev.position.x.as_f32(), ev.position.y.as_f32());
        let (vw, vh) = self.window_size;
        let center_x = self.content_center_x();

        if let Some(p) = self.gal.preview.as_mut() {
            if let Some((sx, sy, sdx, sdy)) = p.drag_start {
                let (cur_x, cur_y) = pos;
                if !p.moved && ((cur_x - sx).powi(2) + (cur_y - sy).powi(2)).sqrt() > 4.0 {
                    p.moved = true;
                }
                p.dx = sdx + (cur_x - sx);
                p.dy = sdy + (cur_y - sy);
                self.gal_clamp_preview_pan();
            }
            let p = self.gal.preview.as_mut().unwrap();
            p.hover_left = ((120.0 - pos.0) / 120.0).clamp(0.0, 1.0);
            p.hover_right = (((vw - pos.0)) / 120.0).clamp(0.0, 1.0);
            p.top_hover = pos.1 < 120.0;
            cx.notify();
            return;
        }

        if let Some(d) = self.gal.drag.as_mut() {
            d.pos = pos;
            if !d.active && ev.pressed_button == Some(MouseButton::Left) {
                let dist = ((pos.0 - d.start.0).powi(2) + (pos.1 - d.start.1).powi(2)).sqrt();
                if dist > 6.0 {
                    d.active = true;
                }
            }
            if d.active {
                let card_top = TITLEBAR_H + BODY_PAD;
                let card_bottom = vh - STATUSBAR_H - BODY_PAD;
                let hover = if pos.1 >= card_bottom - 96.0 {
                    DragHover::Delete
                } else if pos.1 <= card_top + 96.0 {
                    if pos.0 < center_x {
                        DragHover::LevelLeft
                    } else {
                        DragHover::LevelRight
                    }
                } else {
                    DragHover::None
                };
                if d.hover != hover {
                    d.hover = hover;
                    cx.notify();
                }
            }
        }
    }

    fn gal_clamp_preview_pan(&mut self) {
        let (vw, vh) = self.window_size;
        let fit = self.gal_preview_fit();
        let Some(p) = self.gal.preview.as_mut() else { return };
        let Some((fw, fh)) = fit else { return };
        let w = fw * p.scale;
        let h = fh * p.scale;
        let max_x = ((w - vw) / 2.0 + 24.0).max(0.0);
        let max_y = ((h - vh) / 2.0 + 24.0).max(0.0);
        p.dx = p.dx.clamp(-max_x, max_x);
        p.dy = p.dy.clamp(-max_y, max_y);
    }

    pub fn gal_preview_fit(&self) -> Option<(f32, f32)> {
        let p = self.gal.preview.as_ref()?;
        let img = p.current()?;
        let key = format!("gal:xx:{}:{}", img.id, img.md5sum);
        if let Some(ImgState::Ready { w, h, .. }) = self.images.peek(&key) {
            if *w > 0 && *h > 0 {
                let (vw, vh) = self.window_size;
                let s = (vw * 0.9 / *w as f32).min(vh / *h as f32).min(1.0);
                return Some((*w as f32 * s, *h as f32 * s));
            }
        }
        None
    }

    fn gal_preview_zoom_at(&mut self, factor: f32, cursor: (f32, f32)) {
        let (vw, vh) = self.window_size;
        let Some((fw, fh)) = self.gal_preview_fit() else { return };
        let Some(p) = self.gal.preview.as_mut() else { return };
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
    }

    pub fn on_root_mouse_move(&mut self, ev: &gpui_kit::MouseMoveEvent, cx: &mut Context<Self>) {
        if self.preview_exit_in_progress() {
            return;
        }
        match self.page {
            Page::Gallery => self.gal_mouse_move(ev, cx),
            Page::Pixiv => self.pixiv_mouse_move(ev, cx),
        }
    }

    pub fn on_root_mouse_up(&mut self, ev: &gpui_kit::MouseUpEvent, cx: &mut Context<Self>) {
        if self.preview_exit_in_progress() {
            return;
        }
        let handled = match self.page {
            Page::Gallery => self.gal_mouse_up(ev, cx),
            Page::Pixiv => self.pixiv_mouse_up(ev, cx),
        };
        if handled {
            cx.notify();
        }
    }

    pub fn gal_mouse_up(&mut self, _ev: &gpui_kit::MouseUpEvent, cx: &mut Context<Self>) -> bool {
        if let Some(p) = self.gal.preview.as_mut() {
            if p.drag_start.take().is_some() {
                p.suppress_click = p.moved;
                cx.notify();
                return true;
            }
            return false;
        }
        let Some(d) = self.gal.drag.take() else { return false };
        if !d.active {
            return false;
        }
        self.gal.suppress_card_click = true;
        match d.hover {
            DragHover::Delete => {
                if let Some(img) = self.gal.images.iter().find(|i| i.id == d.id).cloned() {
                    self.gal_delete_image(img, cx);
                }
                self.gal.deleted_until = Some(Instant::now() + Duration::from_millis(1300));
            }
            DragHover::LevelLeft | DragHover::LevelRight => {
                let others = other_levels(self.gal.level);
                let level = if d.hover == DragHover::LevelLeft { others[0].0 } else { others[1].0 };
                self.gal_set_level_drop(d.id, level, cx);
            }
            DragHover::None => {}
        }
        self.gal.drag = None;
        cx.notify();
        true
    }

    pub fn gal_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if self.gal.phase == GalPhase::Setup && self.gal.setup_busy {
            if let Some(t0) = self.gal.setup_started_at {
                let el = t0.elapsed().as_secs();
                if el != self.gal.setup_elapsed {
                    self.gal.setup_elapsed = el;
                    changed = true;
                }
            }
        }
        if let Some(until) = self.gal.deleted_until {
            if Instant::now() >= until {
                self.gal.deleted_until = None;
                changed = true;
            }
        }
        if self.gal.phase == GalPhase::Ready {
            let top = -(self.gal.scroll.offset().y.as_f32());
            if (top - self.gal.last_scroll_top).abs() > 0.5 {
                self.gal.last_scroll_top = top;
                changed = true;
            }
            let vh = (self.content_h() - 57.0).max(100.0);
            if !self.gal.loading
                && self.gal.images.len() < self.gal.total
                && self.gal.layout.height + 92.0 - (top + vh) < 600.0
                && !self.gal.images.is_empty()
            {
                self.gal_load_images(false, cx);
            }
        }
        changed
    }
}

pub fn other_levels(current: i64) -> [(i64, &'static str, &'static str); 2] {
    if current == 1 {
        [(0, "R-13", ""), (-1, "R-18", "更暴露")]
    } else if current == 0 {
        [(1, "G", "更安全"), (-1, "R-18", "更暴露")]
    } else {
        [(1, "G", "更安全"), (0, "R-13", "")]
    }
}

impl AppView {
    // ---------- rendering ----------

    pub fn render_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        if self.gal.pending_clear_tag_input {
            self.gal.pending_clear_tag_input = false;
            let inp = self.gal.detail_tag_input.clone();
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        match self.gal.phase {
            GalPhase::Boot => self.render_gallery_boot(cx),
            GalPhase::Setup => self.render_gallery_setup(window, cx),
            GalPhase::Ready => self.render_gallery_ready(window, cx),
        }
    }

    fn render_gallery_boot(&self, _cx: &mut Context<Self>) -> gpui_kit::Div {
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
                    .child("正在准备图库…"),
            )
    }

    fn render_gallery_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        if let Some(p) = self.gal.pending_setup_path.take() {
            let inp = self.gal.setup_path.clone();
            inp.update(cx, |s, cx| s.set_value(p, window, cx));
        }
        let path_empty = self.gal.setup_path.read(cx).value().trim().is_empty();
        let busy = self.gal.setup_busy;
        let picking = self.gal.setup_picking;
        let card_w = 760.0f32.min(self.content_w() - 48.0);

        let mut card = crate::ui::setup_panel(card_w, gpui_kit::assets::IconName::Images, "连接本地图库")
            .child(
                div()
                    .mt(px(10.0))
                    .text_size(px(13.0))
                    .line_height(px(22.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(format!("选择图片文件夹后，{} 会将索引和缩略图存入 ", crate::APP_NAME))
                    .child(code_span(".photohub/"))
                    .child("，原图保持不变。"),
            )
            .child(
                div()
                    .mt(px(10.0))
                    .text_size(px(13.0))
                    .line_height(px(22.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("首次连接会扫描所有子文件夹。若已有 ")
                    .child(code_span(".photohub/photomanager.db"))
                    .child("，将直接打开已有图库。"),
            );

        if !self.gal.setup_message.is_empty() {
            card = card.child(notice_box(self.gal.setup_message.clone(), "warn"));
        }

        card = card.child(
            div()
                .mt(px(22.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .mb(px(8.0))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child("图片文件夹"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(div().flex_1().child(Input::new(&self.gal.setup_path)))
                        .child(
                            Button::new("pick-folder")
                                .secondary()
                                .label(if picking { "选择中…" } else { "选择文件夹" })
                                .disabled(picking || busy)
                                .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))),
                        ),
                ),
        );

        card = card.child(
            div()
                .mt(px(20.0))
                .flex()
                .flex_wrap()
                .gap(px(10.0))
                .child(
                    Button::new("setup-submit")
                        .primary()
                        .label(if busy { "初始化中…" } else { "使用此文件夹并初始化" })
                        .disabled(busy || path_empty)
                        .on_click(cx.listener(|this, _, _, cx| this.submit_setup(cx))),
                )
                .child(
                    Button::new("setup-retry")
                        .ghost()
                        .label("重新检测状态")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.gal.phase = GalPhase::Boot;
                            this.boot_gallery(cx);
                            cx.notify();
                        })),
                ),
        );

        if busy {
            card = card.child(
                div()
                    .mt(px(18.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded(px(6.0))
                    .bg(rgb(BG_SUBTLE))
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(Spinner::new().with_size(px(16.0)))
                    .child(format!(
                        "正在扫描图片…已等待 {} 秒（图片较多时可能需要几分钟）",
                        self.gal.setup_elapsed
                    )),
            );
        }

        if !self.gal.setup_notice.is_empty() && !busy {
            card = card.child(notice_box(self.gal.setup_notice.clone(), "ok"));
        }
        if !self.gal.setup_error.is_empty() {
            card = card.child(notice_box(self.gal.setup_error.clone(), "error"));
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
                .gap(px(6.0))
                .child(
                    div()
                        .text_color(rgb(TEXT_SECONDARY))
                        .font_weight(FontWeight::MEDIUM)
                        .child("说明"),
                )
                .child(
                    div()
                        .child("以 ")
                        .child(code_span("."))
                        .child(" 开头的隐藏文件夹（包括 ")
                        .child(code_span(".photohub"))
                        .child("）会被跳过。"),
                )
                .child(
                    div()
                        .child("数据库位置：")
                        .child(code_span("<所选文件夹>\\.photohub\\photomanager.db"))
                        .child("；整个文件夹可以连同数据库一起移动，下次重新选择即可。"),
                )
                .child(
                    div()
                        .child("配置会写入当前用户的 ")
                        .child(code_span("PHOTOHUB_LIBRARY"))
                        .child(" 环境变量，下次启动直接打开。"),
                ),
        );

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("gal-setup-scroll")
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

    fn render_gallery_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let pixel_scale = window.scale_factor();
        let content_w = (self.content_w() - 48.0 - 8.0).max(100.0);
        let items: Vec<MasonryItem> = self
            .gal
            .images
            .iter()
            .map(|i| MasonryItem { id: i.id, w: i.width as f64, h: i.height as f64, page: 0 })
            .collect();
        let layout = compute_masonry(&items, content_w);
        self.gal.grid_order = layout.order.clone();
        let scroll_top = -(self.gal.scroll.offset().y.as_f32());
        let viewport_h = (self.content_h() - 57.0).max(100.0);
        let visible: Vec<Cell> = visible_cells(&layout, scroll_top, viewport_h).into_iter().cloned().collect();
        self.gal.layout = layout.clone();

        // topbar
        let sort_mark = |key: &str, default_order: &str| -> String {
            if self.gal.sort != key {
                String::new()
            } else if self.gal.order == default_order {
                " ↑".into()
            } else {
                " ↓".into()
            }
        };
        let sort_size_label = format!("大小{}", sort_mark("size", "desc"));
        let sort_author_label = format!("作者{}", sort_mark("author", "asc"));

        let topbar = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(24.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(rgb(BORDER))
            .flex_shrink_0()
            .when(self.gal.drag.as_ref().map(|d| d.active).unwrap_or(false), |d| d.invisible())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("全部图片"),
                    )
                    .child(crate::ui::image_count(self.gal.total)),
            )
            .child(
                crate::ui::segmented_control()
                    .child(pill(
                        "lv-g",
                        "G",
                        self.gal.level == 1,
                        cx.listener(|this, _, _, cx| this.gal_set_level(1, cx)),
                    ))
                    .child(pill(
                        "lv-r13",
                        "R-13",
                        self.gal.level == 0,
                        cx.listener(|this, _, _, cx| this.gal_set_level(0, cx)),
                    ))
                    .child(pill(
                        "lv-r18",
                        "R-18",
                        self.gal.level == -1,
                        cx.listener(|this, _, _, cx| this.gal_set_level(-1, cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        crate::ui::segmented_control()
                            .child(pill(
                                "sort-size",
                                sort_size_label,
                                self.gal.sort == "size",
                                cx.listener(|this, _, _, cx| this.gal_set_sort("size", cx)),
                            ))
                            .child(pill(
                                "sort-author",
                                sort_author_label,
                                self.gal.sort == "author",
                                cx.listener(|this, _, _, cx| this.gal_set_sort("author", cx)),
                            )),
                    )
                    .child(
                        Button::new("gallery-sync")
                            .secondary()
                            .small()
                            .label(if self.gal.syncing { "同步中…" } else { "同步" })
                            .disabled(self.gal.syncing)
                            .on_click(cx.listener(|this, _, _, cx| this.gal_sync(cx))),
                    )
                    .child(
                        Button::new("gallery-reload")
                            .secondary()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label("刷新")
                            .on_click(cx.listener(|this, _, _, cx| this.gal_reload(cx))),
                    ),
            );

        // grid
        let mut canvas = div().relative().w_full().h(px(layout.height));
        for cell in &visible {
            let img = self.gal.images[cell.index].clone();
            let card = self.render_photo_card(&img, cell, pixel_scale, cx);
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

        let empty = self.gal.images.is_empty() && !self.gal.loading;
        let mut grid = div()
            .id("gal-grid")
            .flex_1()
            .min_h(px(0.0))
            .relative()
            .overflow_y_scroll()
            .track_scroll(&self.gal.scroll)
            .px(px(24.0))
            .pt(px(16.0))
            .pb(px(76.0))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.gal.hovered.is_some() {
                    this.gal.hovered = None;
                    cx.notify();
                }
            }));
        if empty {
            grid = grid.child(
                div()
                    .py(px(80.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("暂无图片")
                    .child(
                        div()
                            .mt(px(6.0))
                            .text_size(px(13.0))
                            .text_color(rgb(TEXT_FAINT))
                            .child("试试切换文件夹或标签"),
                    ),
            );
        } else {
            grid = grid.child(canvas);
        }
        if self.gal.loading {
            grid = grid.child(
                div()
                    .py(px(16.0))
                    .flex()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_FAINT))
                    .child("加载中…"),
            );
        }

        let mut root = div().relative().size_full().flex().flex_col().child(topbar);
        if let Some(e) = &self.gal.error {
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
                    .rounded(px(6.0))
                    .text_size(px(13.0))
                    .child(e.clone()),
            );
        }
        root = root.child(grid);

        // drag overlays
        if let Some(d) = self.gal.drag.clone() {
            if d.active {
                root = root.child(self.render_level_zone(&d, cx));
                root = root.child(self.render_delete_zone(&d, cx));
            }
        } else if let Some(until) = self.gal.deleted_until {
            if Instant::now() < until {
                root = root.child(self.render_delete_done_zone());
            }
        }

        // detail panel
        if let Some(detail) = self.gal.detail.clone() {
            root = root.child(self.render_detail(&detail, cx));
        }

        // 预览灯箱挂在窗口根节点（见 AppView::render），这里不再内嵌。
        root
    }

    /// 选能覆盖卡片物理像素的最小派生图：派生图缩放后的宽度不小于卡片实际像素宽度，
    /// 因此任何 DPI 下缩略图都是 1:1 或缩小显示，不会被放大发糊。
    fn grid_deriv_for(img: &ImageBasic, cell: &Cell, pixel_scale: f32) -> &'static str {
        let sw = img.width.max(1) as f64;
        let sh = img.height.max(1) as f64;
        let need_w = cell.w as f64 * pixel_scale as f64;
        for (key, w, h) in [
            ("medium", 792.0, 594.0),
            ("large", 1008.0, 756.0),
            ("xlarge", 1224.0, 918.0),
            ("xxlarge", 1656.0, 1242.0),
        ] {
            let f = (w / sw).min(h / sh);
            // f >= 1 时派生图就是原图本身（identity），同样清晰。
            if f >= 1.0 || f * sw >= need_w {
                return key;
            }
        }
        "xxlarge"
    }

    fn render_photo_card(
        &mut self,
        img: &ImageBasic,
        cell: &Cell,
        pixel_scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        // 灯箱打开时网格被遮住，不再加载/触碰缩略图，让它们可以被内存预算回收。
        let thumb: AnyElement = if self.preview_covers_grid(Page::Gallery) {
            div().size_full().bg(rgb(BG_SUBTLE)).into_any_element()
        } else {
            let key = self.ensure_gallery_image(Self::grid_deriv_for(img, cell, pixel_scale), img);
            let ready_image = match self.images.get(&key) {
                Some(ImgState::Ready { image, .. }) => Some(image.clone()),
                _ => None,
            };
            match ready_image {
                Some(image) => div()
                    .size_full()
                    .overflow_hidden()
                    .child(gpui_kit::img(image).size_full().object_fit(gpui_kit::ObjectFit::Cover))
                    .into_any_element(),
                None => div().size_full().bg(rgb(BG_SUBTLE)).into_any_element(),
            }
        };
        let display_name = if img.name.is_empty() { img.file.clone() } else { img.name.clone() };

        let group = SharedString::from(format!("gal-card-{}", img.id));
        let id_click = img.id;
        let ctrl_suppress = self.gal.suppress_card_click;
        let _ = ctrl_suppress;
        let _ = cell;

        div()
            .id(SharedString::from(format!("gal-card-el-{}", img.id)))
            .group(group.clone())
            .relative()
            .size_full()
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(BG_SUBTLE))
            .overflow_hidden()
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(ACCENT)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.gal.hovered = Some(id_click);
                } else if this.gal.hovered == Some(id_click) {
                    this.gal.hovered = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    let name = this
                        .gal
                        .images
                        .iter()
                        .find(|i| i.id == id_click)
                        .map(|i| if i.name.is_empty() { i.file.clone() } else { i.name.clone() })
                        .unwrap_or_default();
                    this.gal_on_card_down(id_click, name, (ev.position.x.as_f32(), ev.position.y.as_f32()), cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.switch_page(Page::Pixiv, cx);
                }),
            )
            .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                if this.gal.suppress_card_click {
                    this.gal.suppress_card_click = false;
                    return;
                }
                let ctrl = ev.modifiers().control;
                let img = this.gal.images.iter().find(|i| i.id == id_click).cloned();
                if let Some(img) = img {
                    this.gal_open_preview(&img, ctrl, cx);
                }
            }))
            .child(thumb)
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .bottom(px(0.0))
                    .px(px(10.0))
                    .pt(px(20.0))
                    .pb(px(8.0))
                    .bg(rgba(0x0000008c))
                    .opacity(0.0)
                    .group_hover(group, |s| s.opacity(1.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0xffffff))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(display_name),
                    ),
            )
    }

    fn render_level_zone(&self, drag: &DragState, cx: &mut Context<Self>) -> gpui_kit::Div {
        let others = other_levels(self.gal.level);
        let left = others[0];
        let right = others[1];
        let (vw, vh) = self.window_size;
        let hovered = drag.hover;
        let zone_opacity = if hovered == DragHover::LevelLeft || hovered == DragHover::LevelRight {
            1.0
        } else {
            let dist = (drag.pos.1 - (TITLEBAR_H + BODY_PAD)).max(0.0);
            let prox = ((96.0 - dist) / 96.0).clamp(0.0, 1.0);
            0.35 + 0.55 * prox
        };
        let _ = vh;
        let _ = vw;

        let half = |lv: (i64, &'static str, &'static str), active: bool| -> AnyElement {
            let _ = cx;
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .when(active, |d| d.bg(rgb(ACCENT_SOFT)).text_color(rgb(ACCENT)))
                .when(!active, |d| d.text_color(rgb(TEXT_SECONDARY)))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(lv.1),
                )
                .when(!lv.2.is_empty(), |d| {
                    d.child(div().text_size(px(12.0)).text_color(rgb(TEXT_FAINT)).child(lv.2))
                })
                .into_any_element()
        };

        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .h(px(96.0))
            .opacity(zone_opacity)
            .flex()
            .border_b_1()
            .border_color(rgb(BORDER_STRONG))
            .bg(rgb(BG_SUBTLE))
            .child(half(left, hovered == DragHover::LevelLeft))
            .child(div().w(px(1.0)).flex_shrink_0().bg(rgb(BORDER_STRONG)))
            .child(half(right, hovered == DragHover::LevelRight))
    }

    fn render_delete_zone(&self, drag: &DragState, cx: &mut Context<Self>) -> gpui_kit::Div {
        let _ = cx;
        let hover = drag.hover == DragHover::Delete;
        let (_, vh) = self.window_size;
        let opacity = if hover {
            1.0
        } else {
            let card_bottom = vh - STATUSBAR_H - BODY_PAD;
            let dist = (card_bottom - drag.pos.1).max(0.0);
            let prox = ((96.0 - dist) / 96.0).clamp(0.0, 1.0);
            0.35 + 0.55 * prox
        };
        let text = if hover { "释放以删除" } else { "拖入此处删除" };
        div()
            .absolute()
            .bottom(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .h(px(96.0))
            .opacity(opacity)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .border_t_1()
            .border_color(rgb(if hover { ERROR_BORDER } else { BORDER_STRONG }))
            .bg(rgb(if hover { ERROR_BG } else { BG_SUBTLE }))
            .text_color(if hover { rgb(DANGER) } else { rgb(TEXT_SECONDARY) })
            .child(
                Icon::new(IconName::Delete)
                    .with_size(px(24.0))
                    .text_color(if hover { rgb(DANGER) } else { rgb(TEXT_SECONDARY) }),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(text),
            )
    }

    fn render_delete_done_zone(&self) -> gpui_kit::Div {
        div()
            .absolute()
            .bottom(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .h(px(96.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .border_t_1()
            .border_color(rgb(ERROR_BORDER))
            .bg(rgb(ERROR_BG))
            .text_color(rgb(DANGER))
            .child(Icon::new(IconName::Check).with_size(px(24.0)).text_color(rgb(DANGER)))
            .child(div().text_size(px(14.0)).font_weight(FontWeight::MEDIUM).child("已删除"))
    }

    fn render_detail(&mut self, detail: &ImageInfo, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let b = detail.basic.clone();
        let title = if b.name.is_empty() { b.file.clone() } else { b.name.clone() };
        let key = self.ensure_gallery_image("large", &b);
        let image = match self.images.peek(&key) {
            Some(ImgState::Ready { image, .. }) => Some(image.clone()),
            _ => None,
        };
        let img_area: AnyElement = match image {
            Some(im) => div()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(im)
                        .max_w(px(366.0))
                        .max_h(px((self.content_h() * 0.6).max(150.0)))
                        .object_fit(gpui_kit::ObjectFit::Contain),
                )
                .into_any_element(),
            None => div().py(px(60.0)).flex().justify_center().child(Spinner::new()).into_any_element(),
        };

        let meta_row = |label: &'static str, value: String, first: bool| -> AnyElement {
            div()
                .flex()
                .px(px(12.0))
                .py(px(8.0))
                .text_size(px(13.0))
                .when(!first, |d| d.border_t_1().border_color(rgb(BORDER)))
                .child(div().w(px(72.0)).flex_shrink_0().text_color(rgb(TEXT_SECONDARY)).child(label))
                .child(div().flex_1().child(value))
                .into_any_element()
        };

        let meta = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(6.0))
            .overflow_hidden()
            .child(meta_row("文件", b.file.clone(), true))
            .child(meta_row("作者", if b.author.is_empty() { "—".into() } else { b.author.clone() }, false))
            .child(meta_row("PID", if b.pid.is_empty() { "—".into() } else { b.pid.clone() }, false))
            .child(meta_row("上传时间", format_date(&b.date_available), false))
            .child(meta_row("尺寸", format!("{} × {}", b.width, b.height), false))
            .child(meta_row("大小", format_size(b.filesize), false));

        let mut tags_box = div().flex().flex_col().gap(px(8.0)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(13.0)).text_color(rgb(TEXT_SECONDARY)).child("标签")),
        );

        if !self.gal.detail_editing {
            let mut list = div().flex().flex_wrap().gap(px(6.0));
            if detail.tags.is_empty() {
                list = list.child(div().text_size(px(12.0)).text_color(rgb(TEXT_FAINT)).child("暂无标签"));
            } else {
                for t in &detail.tags {
                    list = list.child(
                        Tag::secondary()
                            .rounded_full()
                            .child(t.name.clone()),
                    );
                }
            }
            tags_box = tags_box
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            Button::new("detail-edit-tags")
                                .ghost()
                                .small()
                                .label("+ 编辑标签")
                                .on_click(cx.listener(|this, _, window, cx| this.gal_start_edit(window, cx))),
                        ),
                )
                .child(list);
        } else {
            tags_box = tags_box.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Button::new("detail-save-tags")
                            .primary()
                            .small()
                            .label(if self.gal.detail_saving { "保存中…" } else { "保存" })
                            .disabled(self.gal.detail_saving)
                            .on_click(cx.listener(|this, _, _, cx| this.gal_save_tags(cx))),
                    )
                    .child(
                        Button::new("detail-cancel-tags")
                            .secondary()
                            .small()
                            .label("取消")
                            .disabled(self.gal.detail_saving)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.gal.detail_editing = false;
                                this.gal.detail_error = None;
                                cx.notify();
                            })),
                    ),
            );
            let mut list = div().flex().flex_wrap().gap(px(6.0)).min_h(px(24.0));
            if self.gal.draft_tags.is_empty() {
                list = list.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(TEXT_FAINT))
                        .child("还没有标签，输入下方添加"),
                );
            } else {
                for (i, t) in self.gal.draft_tags.iter().enumerate() {
                    list = list.child(
                        Tag::secondary().rounded_full().child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(t.name.clone())
                                .child(
                                    div()
                                        .id(SharedString::from(format!("draft-remove-{i}")))
                                        .cursor_pointer()
                                        .text_color(rgb(TEXT_FAINT))
                                        .hover(|s| s.text_color(rgb(DANGER)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.gal_remove_draft_tag(i, cx);
                                        }))
                                        .child("×"),
                                ),
                        ),
                    );
                }
            }
            tags_box = tags_box.child(list).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().flex_1().child(Input::new(&self.gal.detail_tag_input).small()))
                    .child(
                        Button::new("detail-add-tag")
                            .secondary()
                            .small()
                            .label("添加")
                            .on_click(cx.listener(|this, _, _, cx| this.gal_add_draft_tag(cx))),
                    ),
            );
            if let Some(e) = &self.gal.detail_error {
                tags_box = tags_box.child(div().text_size(px(12.0)).text_color(rgb(DANGER)).child(e.clone()));
            }
        }

        let body = div()
            .id("gal-detail-body")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_h(px(200.0))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded(px(6.0))
                    .bg(rgb(BG_SUBTLE))
                    .overflow_hidden()
                    .child(img_area),
            )
            .child(meta)
            .child(tags_box);

        let panel_w = 400.0f32.min(self.content_w() * 0.9);
        div()
            .id("detail-mask")
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .size_full()
            .bg(rgba(0x20222a29))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.gal_close_detail(cx);
            }))
            .child(
                div()
                    .id("detail-panel")
                    .absolute()
                    .top(px(0.0))
                    .right(px(0.0))
                    .bottom(px(0.0))
                    .w(px(panel_w))
                    .bg(rgb(BG))
                    .shadow_md()
                    .border_l_1()
                    .border_color(rgb(BORDER))
                    .flex()
                    .flex_col()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_: &gpui_kit::MouseDownEvent, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(16.0))
                            .py(px(12.0))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(title),
                            )
                            .child(
                                Button::new("detail-close")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Close)
                                    .on_click(cx.listener(|this, _, _, cx| this.gal_close_detail(cx))),
                            ),
                    )
                    .child(body),
            )
    }

    pub(crate) fn render_gallery_preview(&mut self, image_scale: f32, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = self.gal.preview.as_ref() else {
            return div().into_any_element();
        };
        let Some(img) = p.current().cloned() else {
            return div().into_any_element();
        };
        let key = self.ensure_gallery_image("xxlarge", &img);
        let state = self.images.get(&key).map(|s| match s {
            ImgState::Ready { image, w, h } => Ok((image.clone(), *w, *h)),
            ImgState::Loading => Err(0),
            ImgState::Failed => Err(1),
        });
        let failed_state = matches!(state, Some(Err(1)));
        let ready = match state {
            Some(Ok(v)) => Some(v),
            _ => None,
        };
        let (vw, vh) = self.window_size;
        let p = self.gal.preview.as_ref().unwrap();
        let count = p.items.len();
        let mut stage = div()
            .id("gal-preview")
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
                if this.gal.preview.is_none() {
                    return;
                }
                let dy = match ev.delta {
                    gpui_kit::ScrollDelta::Pixels(p) => p.y.as_f32(),
                    gpui_kit::ScrollDelta::Lines(p) => p.y * 20.0,
                };
                let factor = if dy > 0.0 { 1.15 } else { 1.0 / 1.15 };
                let cursor = (ev.position.x.as_f32(), ev.position.y.as_f32());
                this.gal_preview_zoom_at(factor, cursor);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(p) = this.gal.preview.as_mut() {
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
                    this.gal_close_preview(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.switch_page(Page::Pixiv, cx);
                }),
            )
            .on_click(cx.listener(|this, ev: &gpui_kit::ClickEvent, _, cx| {
                cx.stop_propagation();
                let Some(p) = this.gal.preview.as_mut() else { return };
                if p.suppress_click {
                    p.suppress_click = false;
                    return;
                }
                if p.moved {
                    p.moved = false;
                    return;
                }
                if ev.modifiers().control {
                    if let Some(img) = p.current().cloned() {
                        this.gal_copy(img.id, cx);
                    }
                    return;
                }
                this.gal_close_preview(cx);
            }));

        // image or loader/error
        if let Some((image, w, h)) = ready {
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
                    .child(gpui_kit::img(image).size_full().object_fit(gpui_kit::ObjectFit::Fill)),
            );
        } else if failed_state {
            stage = stage.child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("图片加载失败"),
            );
        } else {
            stage = stage.child(Spinner::new().color(rgb(PRIMARY).into()));
        }

        // nav zones
        if count > 1 {
            if p.hover_left > 0.01 {
                stage = stage.child(
                    crate::ui::preview_nav("gal-prev", true, p.hover_left)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.gal_preview_step(-1, cx);
                        })),
                );
            }
            if p.hover_right > 0.01 {
                stage = stage.child(
                    crate::ui::preview_nav("gal-next", false, p.hover_right)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.gal_preview_step(1, cx);
                        })),
                );
            }
        }

        // info glass
        stage = stage.child(self.render_gallery_info_glass(&img, cx));

        // actions
        let zoomed = p.scale != 1.0 || p.dx != 0.0 || p.dy != 0.0;
        let mut actions = div()
            .absolute()
            .top(px(16.0))
            .right(px(16.0))
            .flex()
            .items_center()
            .gap(px(8.0));
        if zoomed {
            actions = actions.child(
                crate::ui::preview_action("gal-reset-zoom")
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(p) = this.gal.preview.as_mut() {
                            p.scale = 1.0;
                            p.dx = 0.0;
                            p.dy = 0.0;
                        }
                        cx.notify();
                    }))
                    .child(Icon::new(IconName::Maximize).with_size(px(16.0))),
            );
        }
        actions = actions.child(
            crate::ui::preview_action("gal-preview-info")
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let img = this.gal.preview.as_ref().and_then(|p| p.current().cloned());
                    this.gal_close_preview(cx);
                    if let Some(img) = img {
                        this.gal_open_detail(&img, cx);
                    }
                }))
                .child(Icon::new(IconName::Info).with_size(px(16.0))),
        );
        stage = stage.child(actions);
        stage.into_any_element()
    }

    fn render_gallery_info_glass(&self, img: &ImageBasic, cx: &mut Context<Self>) -> gpui_kit::Div {
        let Some(p) = self.gal.preview.as_ref() else { return div(); };
        let (vw, _) = self.window_size;
        let open = p.top_hover;
        let width = 720.0f32.min(vw - 48.0);
        let dims = if img.width > 0 && img.height > 0 {
            format!("{} × {}", img.width, img.height)
        } else {
            "—".into()
        };
        let name = if img.file.is_empty() { img.name.clone() } else { img.file.clone() };
        let _ = cx;

        let collapsed = div()
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .top(px(0.0))
            .h(px(30.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(14.0))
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
                    .child(name.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(format!("{dims} · {}", format_size(img.filesize))),
            );

        let mut content = div()
            .px(px(20.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(8.0))
            .size_full()
            .when(!open, |d| d.opacity(0.0));
        content = content
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(format!("{} / {}", p.index + 1, p.items.len())),
                    )
                    .child(div().w(px(1.0)).h(px(14.0)).bg(rgb(BORDER_STRONG)))
                    .child(
                        div()
                            .text_size(px(17.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .max_w(px(width * 0.55))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(6.0))
                    .when(p.tags_loading, |d| {
                        d.child(div().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child("…"))
                    })
                    .when(!p.tags_loading && p.tags.is_empty(), |d| {
                        d.child(div().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child("无标签"))
                    })
                    .children(p.tags.iter().map(|t| {
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .bg(rgb(BG_SUBTLE))
                            .text_color(rgb(TEXT))
                            .text_size(px(12.0))
                            .child(t.name.clone())
                    })),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(format!("{dims} · {}", format_size(img.filesize))),
            );

        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .flex()
            .justify_center()
            .child(
                crate::ui::preview_info(width, if open { 120.0 } else { 30.0 })
                    .child(collapsed)
                    .when(open, |d| d.child(content)),
            )
    }
}
