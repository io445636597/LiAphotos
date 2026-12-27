use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageFormat, RgbaImage};
use std::io::Cursor;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct Deriv {
    pub key: &'static str,
    pub w: u32,
    pub h: u32,
    pub square: bool,
}

pub const DERIVS: [Deriv; 9] = [
    Deriv { key: "square", w: 120, h: 120, square: true },
    Deriv { key: "thumb", w: 144, h: 144, square: false },
    Deriv { key: "2small", w: 240, h: 240, square: false },
    Deriv { key: "xsmall", w: 432, h: 324, square: false },
    Deriv { key: "small", w: 576, h: 432, square: false },
    Deriv { key: "medium", w: 792, h: 594, square: false },
    Deriv { key: "large", w: 1008, h: 756, square: false },
    Deriv { key: "xlarge", w: 1224, h: 918, square: false },
    Deriv { key: "xxlarge", w: 1656, h: 1242, square: false },
];

pub fn find_deriv(key: &str) -> Option<&'static Deriv> {
    DERIVS.iter().find(|d| d.key == key)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinalSize {
    pub w: u32,
    pub h: u32,
    pub identity: bool,
}

pub fn compute_final_size(d: &Deriv, src_w: i64, src_h: i64) -> FinalSize {
    if src_w <= 0 || src_h <= 0 {
        return FinalSize { w: src_w.max(0) as u32, h: src_h.max(0) as u32, identity: true };
    }
    if d.square {
        let side = src_w.min(src_h);
        if side <= d.w as i64 {
            return FinalSize { w: src_w as u32, h: src_h as u32, identity: true };
        }
        return FinalSize { w: d.w, h: d.h, identity: false };
    }
    let mut scale = d.w as f64 / src_w as f64;
    let s2 = d.h as f64 / src_h as f64;
    if s2 < scale {
        scale = s2;
    }
    if scale >= 1.0 {
        return FinalSize { w: src_w as u32, h: src_h as u32, identity: true };
    }
    FinalSize {
        w: (src_w as f64 * scale) as u32,
        h: (src_h as f64 * scale) as u32,
        identity: false,
    }
}

pub fn dimensions(file: &Path) -> Result<(u32, u32), String> {
    let reader = image::ImageReader::open(file)
        .map_err(|e| format!("decode config {}: {e}", file.display()))?
        .with_guessed_format()
        .map_err(|e| format!("decode config {}: {e}", file.display()))?;
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| format!("decode config {}: {e}", file.display()))?;
    Ok((w, h))
}

fn resize_to<P>(
    src: &image::ImageBuffer<P, Vec<u8>>,
    w: u32,
    h: u32,
    square: bool,
) -> image::ImageBuffer<P, Vec<u8>>
where
    P: image::Pixel<Subpixel = u8> + 'static,
{
    let (sw, sh) = (src.width(), src.height());
    if square {
        let side = sw.min(sh);
        let x0 = (sw - side) / 2;
        let y0 = (sh - side) / 2;
        let cropped = image::imageops::crop_imm(src, x0, y0, side, side).to_image();
        image::imageops::resize(&cropped, w, h, FilterType::Triangle)
    } else {
        image::imageops::resize(src, w, h, FilterType::Triangle)
    }
}

pub fn generate(src_path: &Path, cache_path: &Path, d: &Deriv, src_w: i64, src_h: i64) -> Result<(), String> {
    let fs = compute_final_size(d, src_w, src_h);
    if fs.identity {
        return Err(format!("identity size, should not generate: {}", d.key));
    }
    // 只做一次全尺寸解码，不先 to_rgba8/to_rgb8 再复制整张图：4K 以上的原图
    // 一次解码就有上百 MB，多一份拷贝在快速滑动时会把内存顶到 GB 级。
    let img = image::open(src_path).map_err(|e| format!("decode {}: {e}", src_path.display()))?;
    let is_png = src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("png"))
        .unwrap_or(false);
    let mut buf: Vec<u8> = Vec::new();
    if is_png {
        let rgba = img.into_rgba8();
        let out = resize_to(&rgba, fs.w, fs.h, d.square);
        drop(rgba);
        DynamicImage::ImageRgba8(out)
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .map_err(|e| e.to_string())?;
    } else {
        let rgb = img.into_rgb8();
        let out = resize_to(&rgb, fs.w, fs.h, d.square);
        drop(rgb);
        let mut cursor = Cursor::new(&mut buf);
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, 85);
        enc.encode(out.as_raw(), out.width(), out.height(), ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string())?;
    }
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = {
        let mut s = cache_path.as_os_str().to_os_string();
        s.push(".tmp");
        std::path::PathBuf::from(s)
    };
    std::fs::write(&tmp, &buf).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, cache_path).map_err(|e| e.to_string())?;
    Ok(())
}

pub struct Decoded {
    pub img: RgbaImage,
    pub src_w: u32,
    pub src_h: u32,
    pub downscaled: bool,
}

pub const TOO_LARGE_MSG: &str = "image too large for bitmap budget";

pub fn decode_capped(file: &Path, max_edge: u32, max_pixels: i64) -> Result<Decoded, String> {
    let (w, h) = dimensions(file)?;
    if max_pixels > 0 && (w as i64) * (h as i64) > max_pixels {
        return Err(TOO_LARGE_MSG.to_string());
    }
    let img = image::open(file).map_err(|e| format!("decode {}: {e}", file.display()))?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    if max_edge > 0 {
        let longest = w.max(h);
        if longest > max_edge {
            let mut nw = (w as u64 * max_edge as u64 / longest as u64) as u32;
            let mut nh = (h as u64 * max_edge as u64 / longest as u64) as u32;
            if nw < 1 {
                nw = 1;
            }
            if nh < 1 {
                nh = 1;
            }
            let resized = resize_to(&rgba, nw, nh, false);
            return Ok(Decoded { img: resized, src_w: w, src_h: h, downscaled: true });
        }
    }
    Ok(Decoded { img: rgba, src_w: w, src_h: h, downscaled: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_size_rules() {
        let xl = find_deriv("xlarge").unwrap();
        let fs = compute_final_size(xl, 2448, 1836);
        assert_eq!((fs.w, fs.h, fs.identity), (1224, 918, false));
        assert!(compute_final_size(xl, 800, 600).identity);
        let sq = find_deriv("square").unwrap();
        assert_eq!(compute_final_size(sq, 1000, 800), FinalSize { w: 120, h: 120, identity: false });
        assert!(compute_final_size(sq, 100, 300).identity);
        assert!(compute_final_size(xl, 0, 0).identity);
    }
}
