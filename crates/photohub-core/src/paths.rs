use std::path::{Path, PathBuf};

/// Normalize a DB-stored, slash-separated relative path (strip leading "./" and "/").
pub fn rel(db_path: &str) -> String {
    let s = db_path.strip_prefix("./").unwrap_or(db_path);
    s.strip_prefix('/').unwrap_or(s).to_string()
}

pub fn abs(root: &Path, db_path: &str) -> PathBuf {
    let rel = rel(db_path);
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

pub fn is_image_ext(p: &str) -> bool {
    matches!(
        Path::new(p)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("jpg" | "jpeg" | "png" | "gif" | "webp")
    )
}

/// Extract the lower-case extension including the leading dot, e.g. ".jpg".
pub fn ext_lower(p: &str) -> String {
    Path::new(p)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default()
}
