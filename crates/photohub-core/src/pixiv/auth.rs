use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand::RngCore;
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::Duration;

use super::client::{client_credentials, PixivError};
use super::netx;
use crate::userenv;

pub const REDIRECT_URI: &str = "https://app-api.pixiv.net/web/v1/users/auth/pixiv/callback";
pub const TOKEN_URL: &str = "https://oauth.secure.pixiv.net/auth/token";
pub const LOGIN_ENDPOINT: &str = "https://app-api.pixiv.net/web/v1/login";

/// Returns (pkce_verifier, login_url).
pub fn new_session() -> Result<(String, String), String> {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    let verifier = URL_SAFE_NO_PAD.encode(buf);
    let sum = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(sum);
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("client", "pixiv-android")
        .finish();
    Ok((verifier, format!("{LOGIN_ENDPOINT}?{q}")))
}

pub fn extract_code(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("没有输入任何内容".into());
    }
    let patterns = [r#"code=([^&\s"'#]+)"#, r#"code%3D([^%&\s"']+)"#];
    for pat in patterns {
        let re = Regex::new(pat).unwrap();
        if let Some(caps) = re.captures(raw) {
            let m = caps.get(1).unwrap().as_str();
            let unescaped = query_unescape(m);
            let code = if unescaped.is_empty() { m.to_string() } else { unescaped };
            return Ok(code);
        }
    }
    let raw_re = Regex::new(r"^[A-Za-z0-9_-]{10,200}$").unwrap();
    if raw_re.is_match(raw) {
        return Ok(raw.to_string());
    }
    Err("没有找到 code=...，请粘贴完整的 pixiv:// 回调 URL".into())
}

fn query_unescape(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={s}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

#[derive(Deserialize)]
struct TokenResponse {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

fn snippet(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let s = s.trim();
    if s.chars().count() > 240 {
        let mut out: String = s.chars().take(240).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

pub fn exchange(verifier: &str, code: &str) -> Result<String, PixivError> {
    let (id, secret) = client_credentials()?;
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", &id)
        .append_pair("client_secret", &secret)
        .append_pair("code", code)
        .append_pair("code_verifier", verifier)
        .append_pair("grant_type", "authorization_code")
        .append_pair("include_policy_violations", "true")
        .append_pair("redirect_uri", REDIRECT_URI)
        .finish();
    let resp = netx::request(
        "POST",
        TOKEN_URL,
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("User-Agent", "PixivIOSApp/7.13.3"),
            ("app-os-version", "14.6"),
            ("app-os", "ios"),
        ],
        Some(("", form.into_bytes())),
        Duration::from_secs(45),
    )
    .map_err(|e| PixivError::msg(format!("连接 Pixiv 失败（检查代理是否可用）: {e}")))?;
    let status = resp.status().as_u16();
    let body = resp.bytes().unwrap_or_default();
    let body_slice: &[u8] = &body[..body.len().min(1 << 20)];
    let tr: TokenResponse = serde_json::from_slice(body_slice).unwrap_or(TokenResponse {
        access_token: String::new(),
        refresh_token: String::new(),
        error: String::new(),
        error_description: String::new(),
    });
    if status != 200 {
        let mut msg = tr.error_description.clone();
        if msg.is_empty() {
            msg = tr.error.clone();
        }
        if msg.is_empty() {
            msg = snippet(body_slice);
        }
        return Err(PixivError::msg(format!("Pixiv 拒绝授权（HTTP {status}）: {msg}")));
    }
    if tr.refresh_token.is_empty() {
        return Err(PixivError::msg("Pixiv 响应里没有 refresh_token"));
    }
    Ok(tr.refresh_token)
}

pub fn persist_token(token: &str) -> Result<(), String> {
    userenv::set("PIXIV_REFRESH_TOKEN", token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_code_cases() {
        for (input, want) in [
            ("pixiv://account/login?code=abcDEF123_-xyz&via=login", "abcDEF123_-xyz"),
            ("pixiv://account/login?code%3DabcDEF123_-xyz%26via%3Dlogin", "abcDEF123_-xyz"),
            ("abcDEF123_-xyz", "abcDEF123_-xyz"),
        ] {
            assert_eq!(extract_code(input).unwrap(), want);
        }
        assert!(extract_code("hello world").is_err());
        assert!(extract_code("   ").is_err());
    }

    #[test]
    fn session_login_url() {
        let (verifier, login_url) = new_session().unwrap();
        assert!(!verifier.is_empty());
        let u = url::Url::parse(&login_url).unwrap();
        assert!(login_url.starts_with(LOGIN_ENDPOINT));
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert!(!q.get("code_challenge").unwrap().is_empty());
        assert_eq!(q.get("code_challenge_method").unwrap(), "S256");
        assert_eq!(q.get("client").unwrap(), "pixiv-android");
        // challenge matches verifier
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(q.get("code_challenge").unwrap(), &challenge);
    }
}
