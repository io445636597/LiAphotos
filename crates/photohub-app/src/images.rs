use std::collections::HashMap;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::{App, Image, ImageFormat};

use crate::messages::UiMsg;

/// 图片内存缓存的总预算（估算值：编码字节 + 解码后的 RGBA）。
/// 超出后按最久未使用淘汰，并把解码结果从 GPUI 的 asset 缓存里移除。
pub const IMAGE_CACHE_BUDGET: usize = 64 * 1024 * 1024;
const MAX_PENDING_IMAGES: usize = 12;
const MAX_PENDING_AGE: u64 = 4;

type LoadFn = Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send + 'static>;

struct Job {
    key: String,
    tx: Sender<UiMsg>,
    cancel: Arc<AtomicBool>,
    load: LoadFn,
}

static JOB_TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();

fn job_sender() -> &'static Mutex<Sender<Job>> {
    JOB_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        // 大图解码峰值高，两个并发 worker 足够保持滚动预取，同时限制瞬时内存。
        for i in 0..2 {
            let rx = rx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("img-worker-{i}"))
                .spawn(move || loop {
                    let job = {
                        let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                        guard.recv()
                    };
                    let Ok(job) = job else { return };
                    run_job(job);
                });
        }
        Mutex::new(tx)
    })
}

fn run_job(job: Job) {
    // 快速滑动/翻页时队里会堆很多已经滑出视野的请求，开工前先看是否已取消。
    if job.cancel.load(Ordering::Relaxed) {
        return;
    }
    let key = job.key;
    let tx = job.tx;
    let cancel = job.cancel;
    let bytes = match (job.load)() {
        Ok(bytes) => bytes,
        Err(_) => {
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(UiMsg::ImageFailed { key });
            }
            return;
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    match decode(&bytes) {
        Ok((format, w, h)) => {
            let image = Arc::new(Image::from_bytes(format, bytes));
            let _ = tx.send(UiMsg::ImageLoaded { key, image, w, h });
        }
        Err(_) => {
            let _ = tx.send(UiMsg::ImageFailed { key });
        }
    }
}

fn decode(bytes: &[u8]) -> Result<(ImageFormat, u32, u32), String> {
    let guess = image::guess_format(bytes).map_err(|e| e.to_string())?;
    let format = match guess {
        image::ImageFormat::Jpeg => ImageFormat::Jpeg,
        image::ImageFormat::Png => ImageFormat::Png,
        image::ImageFormat::Gif => ImageFormat::Gif,
        image::ImageFormat::WebP => ImageFormat::Webp,
        image::ImageFormat::Bmp => ImageFormat::Bmp,
        other => return Err(format!("unsupported image format: {other:?}")),
    };
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
    Ok((format, w, h))
}

pub fn queue_load(
    tx: Sender<UiMsg>,
    key: String,
    cancel: Arc<AtomicBool>,
    load: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
) {
    let sender = job_sender().lock().unwrap_or_else(|e| e.into_inner());
    let _ = sender.send(Job { key, tx, cancel, load: Box::new(load) });
}

pub enum ImgState {
    Loading,
    Ready { image: Arc<Image>, w: u32, h: u32 },
    Failed,
}

pub struct ImgSlot {
    pub state: ImgState,
    pub touched: u64,
    /// 估算常驻内存：编码字节 + GPUI 解码后的 RGBA。
    pub bytes: usize,
    /// 加载中槽位的取消标记；槽被丢弃/淘汰时置位，后台任务据此跳过。
    pub cancel: Option<Arc<AtomicBool>>,
}

#[derive(Default)]
pub struct ImageCache {
    pub slots: HashMap<String, ImgSlot>,
    pub frame: u64,
}

impl ImageCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn frame_begin(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    pub fn get(&mut self, key: &str) -> Option<&ImgState> {
        let frame = self.frame;
        let slot = self.slots.get_mut(key)?;
        slot.touched = frame;
        Some(&slot.state)
    }

    pub fn peek(&self, key: &str) -> Option<&ImgState> {
        self.slots.get(key).map(|s| &s.state)
    }

    /// 把已存在的槽标记为本帧可见（用于刚切换到的预览窗口，防止被预算淘汰）。
    pub fn touch(&mut self, key: &str) {
        if let Some(s) = self.slots.get_mut(key) {
            s.touched = self.frame;
        }
    }

    /// 若需要为 `key` 排队加载，返回该任务的取消标记；已存在时返回 None。
    pub fn begin_load(&mut self, key: &str) -> Option<Arc<AtomicBool>> {
        if self.slots.contains_key(key) {
            if let Some(s) = self.slots.get_mut(key) {
                s.touched = self.frame;
            }
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.slots.insert(
            key.to_string(),
            ImgSlot { state: ImgState::Loading, touched: self.frame, bytes: 0, cancel: Some(cancel.clone()) },
        );
        Some(cancel)
    }

    /// 仅接受仍处于 Loading 的结果；槽已被取消/移除时返回 false。
    pub fn set_loaded(&mut self, key: &str, image: Arc<Image>, w: u32, h: u32) -> bool {
        match self.slots.get(key) {
            Some(s) if matches!(s.state, ImgState::Loading) => {}
            _ => return false,
        }
        let bytes = image
            .bytes
            .len()
            .saturating_add((w as usize).saturating_mul(h as usize).saturating_mul(4));
        self.slots.insert(
            key.to_string(),
            ImgSlot {
                state: ImgState::Ready { image, w, h },
                touched: self.frame,
                bytes,
                cancel: None,
            },
        );
        true
    }

    pub fn set_failed(&mut self, key: &str) {
        if let Some(s) = self.slots.get_mut(key) {
            if matches!(s.state, ImgState::Loading) {
                s.state = ImgState::Failed;
                s.touched = self.frame;
                s.cancel = None;
            }
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.slots.values().map(|s| s.bytes).sum()
    }

    pub fn has_loading(&self) -> bool {
        self.slots.values().any(|s| matches!(s.state, ImgState::Loading))
    }

    /// 滚动离开屏幕的加载请求不应无限堆积。保留正在可见的请求，
    /// 取消超过 4 帧未被触碰的请求，并把等待队列限制在 24 张以内。
    pub fn cancel_stale_loading(&mut self) {
        let frame = self.frame;
        let mut pending: Vec<(u64, String)> = self
            .slots
            .iter()
            .filter(|(_, s)| matches!(s.state, ImgState::Loading))
            .map(|(k, s)| (s.touched, k.clone()))
            .collect();
        pending.sort_by_key(|(t, _)| *t);
        let excess = pending.len().saturating_sub(MAX_PENDING_IMAGES);
        for (i, (touched, key)) in pending.into_iter().enumerate() {
            if frame.saturating_sub(touched) > MAX_PENDING_AGE || i < excess {
                if let Some(slot) = self.slots.remove(&key) {
                    if let Some(cancel) = slot.cancel {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    /// 丢弃满足条件的槽，返回需要从 GPUI asset 缓存释放的图片。
    /// 仍在加载中的槽会同时被取消，后台任务不会继续跑。
    pub fn drop_where(&mut self, pred: impl Fn(&str) -> bool) -> Vec<Arc<Image>> {
        let keys: Vec<String> = self.slots.keys().filter(|k| pred(k)).cloned().collect();
        let mut out = Vec::new();
        for k in keys {
            if let Some(slot) = self.slots.remove(&k) {
                if let Some(c) = &slot.cancel {
                    c.store(true, Ordering::Relaxed);
                }
                if let ImgState::Ready { image, .. } = slot.state {
                    out.push(image);
                }
            }
        }
        out
    }

    /// 超出预算时按最久未使用淘汰；本帧被渲染/刚加载的槽受保护。
    /// 返回需要从 GPUI asset 缓存释放的图片。
    pub fn evict_over(&mut self, budget: usize) -> Vec<Arc<Image>> {
        let mut total = self.total_bytes();
        if total <= budget {
            return Vec::new();
        }
        let frame = self.frame;
        let mut candidates: Vec<(u64, String)> = self
            .slots
            .iter()
            .filter(|(_, s)| !matches!(s.state, ImgState::Loading) && s.touched != frame)
            .map(|(k, s)| (s.touched, k.clone()))
            .collect();
        candidates.sort_by_key(|(t, _)| *t);
        let mut out = Vec::new();
        for (_, k) in candidates {
            if total <= budget {
                break;
            }
            if let Some(slot) = self.slots.remove(&k) {
                total = total.saturating_sub(slot.bytes);
                if let ImgState::Ready { image, .. } = slot.state {
                    out.push(image);
                }
            }
        }
        out
    }
}

/// 释放图片在 GPUI 解码缓存（CPU 端 RGBA）里的资源；GPU 纹理由 GPUI 的
/// 图集缓存按 64MB 非活跃预算自动回收。
pub fn release_assets(images: Vec<Arc<Image>>, cx: &mut App) {
    for image in images {
        image.remove_asset(cx);
    }
}
