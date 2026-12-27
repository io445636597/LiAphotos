use serde::{Deserialize, Serialize};
use std::path::Path;

pub const KEY: &str = "PhotoManager";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Payload {
    #[serde(default)]
    pub v: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<i32>,
}

#[derive(Debug, thiserror::Error)]
pub enum MetaError {
    #[error("unsupported image format")]
    Unsupported,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

fn is_jpeg(b: &[u8]) -> bool {
    b.len() >= 3 && b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF
}
fn is_png(b: &[u8]) -> bool {
    b.len() >= 8 && b[0] == 0x89 && b[1] == b'P' && b[2] == b'N' && b[3] == b'G'
}

pub fn read(path: &Path) -> Result<Payload, MetaError> {
    let data = std::fs::read(path)?;
    if is_jpeg(&data) {
        Ok(read_jpeg(&data))
    } else if is_png(&data) {
        Ok(read_png(&data))
    } else {
        Err(MetaError::Unsupported)
    }
}

pub fn inject(buf: &[u8], p: &Payload) -> Result<Vec<u8>, MetaError> {
    if is_jpeg(buf) {
        Ok(write_jpeg(buf, p))
    } else if is_png(buf) {
        Ok(write_png(buf, p))
    } else {
        Err(MetaError::Unsupported)
    }
}

pub fn write(path: &Path, p: &Payload) -> Result<(), MetaError> {
    let data = std::fs::read(path)?;
    let out = inject(&data, p)?;
    atomic_write(path, &out)?;
    Ok(())
}

fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let base = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".pm-tmp-{base}"));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

fn key_bytes() -> Vec<u8> {
    let mut k = KEY.as_bytes().to_vec();
    k.push(0);
    k
}

fn starts_with_key(seg: &[u8]) -> bool {
    let k = key_bytes();
    seg.len() >= k.len() && &seg[..k.len()] == k.as_slice()
}

fn read_jpeg(data: &[u8]) -> Payload {
    let mut i = 2usize;
    let mut js: Vec<u8> = Vec::new();
    let kb = key_bytes();
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            break;
        }
        let m = data[i + 1];
        if m == 0xD8 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        let seg_len = ((data[i + 2] as usize) << 8) | data[i + 3] as usize;
        if seg_len < 2 || i + 2 + seg_len > data.len() {
            break;
        }
        if m == 0xE1 && seg_len > kb.len() + 2 && &data[i + 4..i + 4 + kb.len()] == kb.as_slice() {
            js.extend_from_slice(&data[i + 4 + kb.len()..i + 2 + seg_len]);
        }
        i += 2 + seg_len;
    }
    if js.is_empty() {
        return Payload::default();
    }
    serde_json::from_slice(&js).unwrap_or_default()
}

fn build_app1(json_bytes: &[u8]) -> Vec<u8> {
    let kb = key_bytes();
    let payload_len = kb.len() + json_bytes.len();
    let seg_len = 2 + payload_len;
    let mut seg = Vec::with_capacity(seg_len + 2);
    seg.push(0xFF);
    seg.push(0xE1);
    seg.push((seg_len >> 8) as u8);
    seg.push(seg_len as u8);
    seg.extend_from_slice(&kb);
    seg.extend_from_slice(json_bytes);
    seg
}

fn write_jpeg(data: &[u8], p: &Payload) -> Vec<u8> {
    let jb = serde_json::to_vec(p).unwrap_or_default();
    let new_seg = build_app1(&jb);
    let kb = key_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(data.len() + new_seg.len());
    out.extend_from_slice(&data[..2]);
    let mut i = 2usize;
    let mut inserted = false;
    while i < data.len() {
        if data[i] != 0xFF {
            out.extend_from_slice(&data[i..]);
            break;
        }
        let m = data[i + 1];
        if m == 0xD8 || (0xD0..=0xD7).contains(&m) {
            out.extend_from_slice(&data[i..i + 2]);
            i += 2;
            continue;
        }
        if m == 0xDA {
            out.extend_from_slice(&data[i..]);
            break;
        }
        if i + 4 > data.len() {
            out.extend_from_slice(&data[i..]);
            break;
        }
        let seg_len = ((data[i + 2] as usize) << 8) | data[i + 3] as usize;
        let seg_end = i + 2 + seg_len;
        if seg_len < 2 || seg_end > data.len() {
            out.extend_from_slice(&data[i..]);
            break;
        }
        let is_our = m == 0xE1 && seg_len > kb.len() + 2 && &data[i + 4..i + 4 + kb.len()] == kb.as_slice();
        if !inserted && m != 0xE0 {
            out.extend_from_slice(&new_seg);
            inserted = true;
        }
        if !is_our {
            out.extend_from_slice(&data[i..seg_end]);
        }
        i = seg_end;
    }
    if !inserted {
        out.clear();
        out.extend_from_slice(&data[..2]);
        out.extend_from_slice(&new_seg);
        out.extend_from_slice(&data[2..]);
    }
    out
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn read_png(data: &[u8]) -> Payload {
    let mut i = 8usize;
    while i + 12 <= data.len() {
        let length = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        let ctype = &data[i + 4..i + 8];
        if i + 12 + length > data.len() {
            break;
        }
        if ctype == b"iTXt" {
            if let Some(text) = parse_itxt(&data[i + 8..i + 8 + length]) {
                if let Ok(p) = serde_json::from_slice::<Payload>(&text) {
                    return p;
                }
            }
        }
        i += 12 + length;
        if ctype == b"IEND" {
            break;
        }
    }
    Payload::default()
}

fn parse_itxt(chunk: &[u8]) -> Option<Vec<u8>> {
    let idx = chunk.iter().position(|&b| b == 0)?;
    if idx + 2 > chunk.len() || &chunk[..idx] != KEY.as_bytes() {
        return None;
    }
    let mut p = idx + 3; // skip keyword\0, compression flag, compression method
    while p < chunk.len() && chunk[p] != 0 {
        p += 1;
    }
    if p >= chunk.len() {
        return None;
    }
    p += 1;
    while p < chunk.len() && chunk[p] != 0 {
        p += 1;
    }
    if p >= chunk.len() {
        return None;
    }
    p += 1;
    Some(chunk[p..].to_vec())
}

fn is_our_itxt(chunk: &[u8]) -> bool {
    match chunk.iter().position(|&b| b == 0) {
        Some(idx) if idx > 0 => &chunk[..idx] == KEY.as_bytes(),
        _ => false,
    }
}

fn build_itxt(j: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(KEY.len() + 5 + j.len());
    data.extend_from_slice(KEY.as_bytes());
    data.extend_from_slice(&[0, 0, 0, 0, 0]);
    data.extend_from_slice(j);
    let mut c = Vec::with_capacity(12 + data.len());
    c.extend_from_slice(&(data.len() as u32).to_be_bytes());
    c.extend_from_slice(b"iTXt");
    c.extend_from_slice(&data);
    let crc = crc32_ieee(&c[4..]);
    c.extend_from_slice(&crc.to_be_bytes());
    c
}

fn write_png(data: &[u8], p: &Payload) -> Vec<u8> {
    let jb = serde_json::to_vec(p).unwrap_or_default();
    let new_chunk = build_itxt(&jb);
    let mut out: Vec<u8> = Vec::with_capacity(data.len() + new_chunk.len());
    out.extend_from_slice(&data[..8]);
    let mut i = 8usize;
    let mut inserted = false;
    while i + 12 <= data.len() {
        let length = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        let ctype = &data[i + 4..i + 8];
        if i + 12 + length > data.len() {
            out.extend_from_slice(&data[i..]);
            break;
        }
        let end = i + 12 + length;
        if !inserted && ctype == b"IHDR" {
            out.extend_from_slice(&data[i..end]);
            out.extend_from_slice(&new_chunk);
            inserted = true;
            i = end;
            continue;
        }
        if !(ctype == b"iTXt" && is_our_itxt(&data[i + 8..i + 8 + length])) {
            out.extend_from_slice(&data[i..end]);
        }
        i = end;
    }
    if !inserted {
        out.clear();
        out.extend_from_slice(&data[..8]);
        out.extend_from_slice(&new_chunk);
        out.extend_from_slice(&data[8..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn make_bytes(ext: &str) -> Vec<u8> {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(32, 32, Rgba([0xAA, 0x55, 0x11, 0xFF])));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, if ext == ".png" { ImageFormat::Png } else { ImageFormat::Jpeg }).unwrap();
        buf.into_inner()
    }

    #[test]
    fn jpeg_round_trip_and_pixels_unchanged() {
        let original = make_bytes(".jpg");
        let before = image::load_from_memory(&original).unwrap().to_rgba8();
        let p = Payload {
            v: 1,
            pid: "123".into(),
            title: "标题".into(),
            author: "作者".into(),
            tags: vec!["a".into(), "b".into()],
            level: Some(-1),
            rating: None,
        };
        let out = inject(&original, &p).unwrap();
        let got = if is_jpeg(&out) { read_jpeg(&out) } else { panic!("not jpeg") };
        assert_eq!(got.pid, "123");
        assert_eq!(got.title, "标题");
        assert_eq!(got.author, "作者");
        assert_eq!(got.tags, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(got.level, Some(-1));
        let after = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(before.as_raw(), after.as_raw());
        // re-inject replaces our own segment
        let out2 = inject(&out, &p).unwrap();
        assert_eq!(out2, out);
    }

    #[test]
    fn png_round_trip_and_pixels_unchanged() {
        let original = make_bytes(".png");
        let before = image::load_from_memory(&original).unwrap().to_rgba8();
        let p = Payload { v: 1, pid: "9".into(), title: "t".into(), tags: vec!["x".into()], level: Some(1), ..Default::default() };
        let out = inject(&original, &p).unwrap();
        let got = if is_png(&out) { read_png(&out) } else { panic!("not png") };
        assert_eq!(got.pid, "9");
        assert_eq!(got.tags, vec!["x".to_string()]);
        let after = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(before.as_raw(), after.as_raw());
        let out2 = inject(&out, &p).unwrap();
        assert_eq!(out2, out);
    }

    #[test]
    fn unsupported_format() {
        assert!(matches!(inject(&[0, 1, 2], &Payload::default()), Err(MetaError::Unsupported)));
        assert!(matches!(read(Path::new("nonexistent.bin")), Err(MetaError::Io(_))));
    }
}
