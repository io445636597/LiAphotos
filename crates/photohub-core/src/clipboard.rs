use image::RgbaImage;
use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::images;

pub const DEFAULT_MAX_EDGE: u32 = 4096;
pub const DEFAULT_MAX_PIXELS: i64 = 60_000_000;
pub const DROP_FILES_SIZE: usize = 20;
pub const BITMAP_INFO_HEADER_SIZE: usize = 40;

pub const BITMAP_FROM_THUMBNAIL: &str = "thumbnail";
pub const BITMAP_FROM_ORIGINAL: &str = "original";

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub max_edge: u32,
    pub max_pixels: i64,
}

impl Options {
    fn with_defaults(self) -> Self {
        Options {
            max_edge: if self.max_edge == 0 { DEFAULT_MAX_EDGE } else { self.max_edge },
            max_pixels: if self.max_pixels == 0 { DEFAULT_MAX_PIXELS } else { self.max_pixels },
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CopyResult {
    pub abs_path: String,
    pub file: String,
    pub src_width: u32,
    pub src_height: u32,
    pub dib_width: u32,
    pub dib_height: u32,
    pub bitmap_source: String,
    pub dib_omitted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dib_reason: Option<String>,
    pub downscaled: bool,
    pub bytes: usize,
}

#[derive(Debug, Clone)]
pub struct Source {
    pub original: PathBuf,
    pub thumbnail: Option<PathBuf>,
}

impl Source {
    fn bitmap_path(&self) -> &Path {
        match &self.thumbnail {
            Some(t) if !t.as_os_str().is_empty() => t,
            _ => &self.original,
        }
    }
}

#[derive(Debug)]
pub struct Prepared {
    pub hdrop: Vec<u8>,
    pub dib: Vec<u8>,
    pub result: CopyResult,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum CopyError {
    #[error("clipboard: busy")]
    Busy,
    #[error("source file not found")]
    NotFound,
    #[error("{0}")]
    Message(String),
}

pub fn utf16_units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn build_hdrop(paths: &[Vec<u16>]) -> Vec<u8> {
    let mut size = DROP_FILES_SIZE + 2;
    for p in paths {
        size += (p.len() + 1) * 2;
    }
    let mut buf = vec![0u8; size];
    buf[0..4].copy_from_slice(&(DROP_FILES_SIZE as u32).to_le_bytes());
    // pt.x, pt.y, fNC stay 0
    buf[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide
    let mut off = DROP_FILES_SIZE;
    for p in paths {
        for &u in p {
            buf[off..off + 2].copy_from_slice(&u.to_le_bytes());
            off += 2;
        }
        off += 2; // null terminator
    }
    buf
}

fn flatten_on_white(c: u8, a: u8) -> u8 {
    let v = (c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255;
    v.min(255) as u8
}

pub fn build_dib(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = (img.width(), img.height());
    let stride = (w * 4) as usize;
    let mut buf = vec![0u8; BITMAP_INFO_HEADER_SIZE + stride * h as usize];
    buf[0..4].copy_from_slice(&(BITMAP_INFO_HEADER_SIZE as u32).to_le_bytes());
    buf[4..8].copy_from_slice(&w.to_le_bytes());
    buf[8..12].copy_from_slice(&h.to_le_bytes());
    buf[12..14].copy_from_slice(&1u16.to_le_bytes());
    buf[14..16].copy_from_slice(&32u16.to_le_bytes());
    // biCompression = 0 (BI_RGB)
    buf[20..24].copy_from_slice(&((stride * h as usize) as u32).to_le_bytes());
    let raw = img.as_raw();
    for y in 0..h as usize {
        let src_row = y * stride;
        let dst = BITMAP_INFO_HEADER_SIZE + (h as usize - 1 - y) * stride;
        for x in 0..w as usize {
            let s = src_row + x * 4;
            let (r, g, b, a) = (raw[s], raw[s + 1], raw[s + 2], raw[s + 3]);
            let d = dst + x * 4;
            buf[d] = flatten_on_white(b, a);
            buf[d + 1] = flatten_on_white(g, a);
            buf[d + 2] = flatten_on_white(r, a);
            buf[d + 3] = 0xFF;
        }
    }
    buf
}

struct BitmapPick {
    dib: Vec<u8>,
    source: &'static str,
    src_w: u32,
    src_h: u32,
    dib_w: u32,
    dib_h: u32,
    downscaled: bool,
}

fn pick_bitmap(src: &Source, abs_original: &Path, opt: Options) -> Result<BitmapPick, String> {
    let abs_bitmap = std::path::absolute(src.bitmap_path()).unwrap_or_else(|_| src.bitmap_path().to_path_buf());
    let mut dec: Option<images::Decoded> = None;
    let mut source = BITMAP_FROM_ORIGINAL;
    if abs_bitmap != abs_original {
        if let Ok(d) = images::decode_capped(&abs_bitmap, opt.max_edge, opt.max_pixels) {
            dec = Some(d);
            source = BITMAP_FROM_THUMBNAIL;
        }
    }
    let dec = match dec {
        Some(d) => d,
        None => images::decode_capped(abs_original, opt.max_edge, opt.max_pixels)?,
    };
    let mut src_w = dec.src_w;
    let mut src_h = dec.src_h;
    if source == BITMAP_FROM_THUMBNAIL {
        if let Ok((w, h)) = images::dimensions(abs_original) {
            src_w = w;
            src_h = h;
        }
    }
    let dib_w = dec.img.width();
    let dib_h = dec.img.height();
    let dib = build_dib(&dec.img);
    Ok(BitmapPick { dib, source, src_w, src_h, dib_w, dib_h, downscaled: dec.downscaled })
}

pub fn prepare(src: &Source, opt: Options) -> Result<Prepared, CopyError> {
    let opt = opt.with_defaults();
    let abs_path = std::path::absolute(&src.original).map_err(|e| CopyError::Message(e.to_string()))?;
    if !abs_path.exists() {
        return Err(CopyError::NotFound);
    }
    let path_str = abs_path.to_string_lossy().to_string();
    let file = abs_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let hdrop = build_hdrop(&[utf16_units(&path_str)]);
    let result = CopyResult {
        abs_path: path_str,
        file,
        dib_omitted: false,
        dib_reason: None,
        ..Default::default()
    };
    let mut p = Prepared { hdrop, dib: Vec::new(), result };
    match pick_bitmap(src, &abs_path, opt) {
        Ok(pick) => {
            let r = &mut p.result;
            r.bitmap_source = pick.source.to_string();
            r.src_width = pick.src_w;
            r.src_height = pick.src_h;
            r.downscaled = pick.downscaled;
            r.dib_width = pick.dib_w;
            r.dib_height = pick.dib_h;
            r.bytes = pick.dib.len();
            p.dib = pick.dib;
        }
        Err(err) => {
            p.result.dib_omitted = true;
            p.result.dib_reason = Some(err);
        }
    }
    Ok(p)
}

pub fn copy(src: &Source, opt: Options) -> Result<CopyResult, CopyError> {
    static CLIP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = CLIP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = prepare(src, opt)?;
    write_clipboard(&mut p)?;
    Ok(p.result)
}

const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const GMEM_MOVEABLE: u32 = 0x0002;
const GMEM_ZEROINIT: u32 = 0x0040;

#[cfg(windows)]
fn write_clipboard(p: &mut Prepared) -> Result<(), CopyError> {
    use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock};

    let mut opened = false;
    for _ in 0..5 {
        let ok = unsafe { OpenClipboard(std::ptr::null_mut()) };
        if ok != 0 {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    if !opened {
        return Err(CopyError::Busy);
    }
    struct CloseGuard;
    impl Drop for CloseGuard {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }
    let _guard = CloseGuard;
    unsafe { EmptyClipboard() };

    let mut pending: Vec<*mut std::ffi::c_void> = Vec::new();
    let free_pending = |pending: &mut Vec<*mut std::ffi::c_void>| {
        for h in pending.drain(..) {
            if !h.is_null() {
                unsafe { GlobalFree(h) };
            }
        }
    };

    let set = |pending: &mut Vec<*mut std::ffi::c_void>, format: u32, data: &[u8]| -> bool {
        if data.is_empty() {
            return false;
        }
        let h = unsafe {
            GlobalAlloc((GMEM_MOVEABLE | GMEM_ZEROINIT) as _, data.len())
        };
        if h.is_null() {
            return false;
        }
        let ptr = unsafe { GlobalLock(h) };
        if ptr.is_null() {
            unsafe { GlobalFree(h) };
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
            GlobalUnlock(h);
        }
        pending.push(h);
        let r = unsafe { SetClipboardData(format, h) };
        if r.is_null() {
            return false;
        }
        pending.pop();
        true
    };

    let hdrop = p.hdrop.clone();
    if !set(&mut pending, CF_HDROP, &hdrop) {
        unsafe { EmptyClipboard() };
        free_pending(&mut pending);
        return Err(CopyError::Message("clipboard: SetClipboardData(CF_HDROP) failed".into()));
    }
    let _ = CloseHandle; // keep import referenced
    if !p.dib.is_empty() {
        let dib = p.dib.clone();
        if !set(&mut pending, CF_DIB, &dib) {
            p.result.dib_omitted = true;
            p.result.dib_reason = Some("SetClipboardData(CF_DIB) failed".into());
            p.result.bytes = 0;
        }
    }
    free_pending(&mut pending);
    Ok(())
}

#[cfg(not(windows))]
fn write_clipboard(_p: &mut Prepared) -> Result<(), CopyError> {
    Err(CopyError::Message("clipboard: unsupported platform".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn all_zero(b: &[u8]) -> bool {
        b.iter().all(|&v| v == 0)
    }

    #[test]
    fn hdrop_layout_and_multiple_paths() {
        let path = r"C:\Photos-PM\a.jpg";
        let buf = build_hdrop(&[utf16_units(path)]);
        assert_eq!(buf.len(), DROP_FILES_SIZE + (path.encode_utf16().count() + 1) * 2 + 2);
        let u32at = |i: usize| u32::from_le_bytes(buf[i..i + 4].try_into().unwrap());
        assert_eq!(u32at(0), 20);
        assert_eq!(u32at(4), 0);
        assert_eq!(u32at(8), 0);
        assert_eq!(u32at(12), 0);
        assert_eq!(u32at(16), 1);
        let path_end = DROP_FILES_SIZE + path.encode_utf16().count() * 2;
        assert!(all_zero(&buf[path_end..]));
        let a = utf16_units(r"C:\a.jpg");
        let b = utf16_units(r"D:\b.png");
        let buf = build_hdrop(&[a.clone(), b.clone()]);
        assert_eq!(buf.len(), DROP_FILES_SIZE + (a.len() + 1) * 2 + (b.len() + 1) * 2 + 2);
        assert_eq!(buf[DROP_FILES_SIZE + a.len() * 2], 0);
        assert_eq!(buf[DROP_FILES_SIZE + a.len() * 2 + 1], 0);
        assert!(all_zero(&buf[buf.len() - 2..]));
    }

    #[test]
    fn dib_header_bottom_up_alpha_and_flatten() {
        let img = RgbaImage::from_pixel(3, 2, Rgba([0, 0, 0, 0]));
        let buf = build_dib(&img);
        assert_eq!(buf.len(), BITMAP_INFO_HEADER_SIZE + 3 * 2 * 4);
        let u32at = |i: usize| u32::from_le_bytes(buf[i..i + 4].try_into().unwrap());
        let u16at = |i: usize| u16::from_le_bytes(buf[i..i + 2].try_into().unwrap());
        assert_eq!(u32at(0), 40);
        assert_eq!(u32at(4), 3);
        assert_eq!(u32at(8), 2);
        assert_eq!(u16at(12), 1);
        assert_eq!(u16at(14), 32);
        assert_eq!(u32at(16), 0);
        assert_eq!(u32at(20), 24);
        // transparent pixel flattens to white opaque
        assert_eq!(&buf[BITMAP_INFO_HEADER_SIZE..BITMAP_INFO_HEADER_SIZE + 4], &[255, 255, 255, 255]);

        let mut img = RgbaImage::new(1, 2);
        img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        img.put_pixel(0, 1, Rgba([0, 0, 255, 255]));
        let buf = build_dib(&img);
        // bottom-up: first row is the bottom row (blue)
        assert_eq!(&buf[40..44], &[255, 0, 0, 255]);
        assert_eq!(&buf[44..48], &[0, 0, 255, 255]);

        let mut img = RgbaImage::new(3, 1);
        img.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        img.put_pixel(1, 0, Rgba([255, 0, 0, 128]));
        img.put_pixel(2, 0, Rgba([0, 0, 255, 255]));
        let buf = build_dib(&img);
        let px = |x: usize| &buf[40 + x * 4..40 + x * 4 + 4];
        assert_eq!(px(0), &[255, 255, 255, 255]);
        // half-transparent red -> R=255, G=B=127 (stored BGR)
        assert_eq!(px(1), &[127, 127, 255, 255]);
        assert_eq!(px(2), &[255, 0, 0, 255]);
    }

    fn write_test_png(path: &Path, w: u32, h: u32) -> PathBuf {
        let img = RgbaImage::from_pixel(w, h, Rgba([0xC0, 0xC0, 0xC0, 0xFF]));
        img.save(path).unwrap();
        path.to_path_buf()
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ph-clip-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prepare_downscales_and_degrades() {
        let dir = tmpdir("a");
        let orig = write_test_png(&dir.join("t.png"), 100, 50);
        let p = prepare(&Source { original: orig.clone(), thumbnail: None }, Options { max_edge: 10, max_pixels: 0 }).unwrap();
        assert_eq!((p.result.src_width, p.result.src_height), (100, 50));
        assert_eq!((p.result.dib_width, p.result.dib_height), (10, 5));
        assert!(p.result.downscaled);
        assert!(!p.result.dib_omitted && !p.dib.is_empty());
        assert!(p.result.abs_path.ends_with("t.png"));

        let p = prepare(&Source { original: orig.clone(), thumbnail: None }, Options { max_edge: 0, max_pixels: 1 }).unwrap();
        assert!(p.result.dib_omitted);
        assert!(p.dib.is_empty());
        assert!(p.result.dib_reason.is_some());
        assert!(!p.hdrop.is_empty());

        let broken = dir.join("broken.jpg");
        std::fs::write(&broken, b"not an image").unwrap();
        let p = prepare(&Source { original: broken, thumbnail: None }, Options::default()).unwrap();
        assert!(p.result.dib_omitted && !p.hdrop.is_empty());

        assert!(matches!(
            prepare(&Source { original: dir.join("nope.jpg"), thumbnail: None }, Options::default()),
            Err(CopyError::NotFound)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepare_uses_thumbnail_and_falls_back() {
        let dir = tmpdir("b");
        let orig = write_test_png(&dir.join("orig.png"), 2000, 1000);
        let thumb = write_test_png(&dir.join("xlarge.png"), 400, 200);
        let p = prepare(&Source { original: orig.clone(), thumbnail: Some(thumb) }, Options::default()).unwrap();
        assert_eq!(p.result.bitmap_source, BITMAP_FROM_THUMBNAIL);
        assert_eq!((p.result.dib_width, p.result.dib_height), (400, 200));
        assert_eq!((p.result.src_width, p.result.src_height), (2000, 1000));
        // hdrop contains original path
        let mut off = DROP_FILES_SIZE;
        let mut units = Vec::new();
        loop {
            let u = u16::from_le_bytes([p.hdrop[off], p.hdrop[off + 1]]);
            if u == 0 {
                break;
            }
            units.push(u);
            off += 2;
        }
        assert_eq!(String::from_utf16(&units).unwrap(), p.result.abs_path);

        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"garbage").unwrap();
        let p = prepare(&Source { original: orig.clone(), thumbnail: Some(bad) }, Options::default()).unwrap();
        assert_eq!(p.result.bitmap_source, BITMAP_FROM_ORIGINAL);
        assert!(!p.result.dib_omitted);
        assert_eq!(p.result.dib_width, 2000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
