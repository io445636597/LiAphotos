use std::path::Path;

const ILLEGAL: &str = r#"\/:*?"<>|%#"#;

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

pub fn sanitize(part: &str) -> String {
    let mut chars: Vec<char> = part.trim().chars().collect();
    for c in chars.iter_mut() {
        if (*c as u32) < 0x20 || *c == '\u{7f}' || ILLEGAL.contains(*c) {
            *c = '_';
        }
    }
    let s: String = chars.into_iter().collect();
    let s = s.trim_end_matches(['.', ' ']);
    let mut s: String = s.chars().take(40).collect();
    let base = match s.find('.') {
        Some(dot) => &s[..dot],
        None => &s[..],
    };
    if RESERVED.contains(&base.to_ascii_uppercase().as_str()) {
        s = format!("_{s}");
    }
    s
}

pub fn build_name(title: &str, author: &str, pid: &str, ext: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for p in [author, title, pid] {
        let p = sanitize(p);
        if !p.is_empty() {
            parts.push(p);
        }
    }
    let mut name = parts.join("-");
    if name.is_empty() {
        name = "untitled".to_string();
    }
    let name: String = name.chars().take(120).collect();
    format!("{name}{ext}")
}

pub fn page_from_title(title: &str) -> i64 {
    let Some(i) = title.rfind('_') else { return 0 };
    if i == 0 || i == title.len() - 1 {
        return 0;
    }
    let mut n: i64 = 0;
    for c in title[i + 1..].chars() {
        if !c.is_ascii_digit() {
            return 0;
        }
        n = n * 10 + (c as i64 - '0' as i64);
        if n > 1_000_000_000 {
            return 0;
        }
    }
    if n == 0 { 0 } else { n }
}

pub fn dedupe(upload_dir: &Path, base: &str) -> String {
    if !upload_dir.join(base).exists() {
        return base.to_string();
    }
    let (stem, ext) = match base.rfind('.') {
        Some(i) if i > 0 => (&base[..i], &base[i..]),
        _ => (base, ""),
    };
    for i in 2.. {
        let candidate = format!("{stem}-{i}{ext}");
        if !upload_dir.join(&candidate).exists() {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_name_cases() {
        for (title, author, pid, ext, want) in [
            ("标题", "作者", "123", ".jpg", "作者-标题-123.jpg"),
            ("标题", "作者", "", ".jpg", "作者-标题.jpg"),
            ("标题", "", "", ".png", "标题.png"),
            ("", "", "", ".jpg", "untitled.jpg"),
            ("a/b:c", "x", "", ".jpg", "x-a_b_c.jpg"),
            (" 空格 ", "作者", "42", ".jpg", "作者-空格-42.jpg"),
        ] {
            assert_eq!(build_name(title, author, pid, ext), want);
        }
    }

    #[test]
    fn sanitize_reserved_and_trailing() {
        assert_eq!(sanitize("CON"), "_CON");
        assert_eq!(sanitize("trailing. "), "trailing");
    }

    #[test]
    fn dedupe_cases() {
        let dir = std::env::temp_dir().join(format!("ph-naming-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        std::fs::write(dir.join("a-2.jpg"), b"x").unwrap();
        assert_eq!(dedupe(&dir, "a.jpg"), "a-3.jpg");
        assert_eq!(dedupe(&dir, "b.jpg"), "b.jpg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_from_title_cases() {
        assert_eq!(page_from_title("少女与猫"), 0);
        assert_eq!(page_from_title("少女与猫_1"), 1);
        assert_eq!(page_from_title("少女与猫_12"), 12);
        assert_eq!(page_from_title("少女与猫_0"), 0);
        assert_eq!(page_from_title("_1"), 0);
        assert_eq!(page_from_title("a_1b"), 0);
    }
}
