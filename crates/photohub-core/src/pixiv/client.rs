use serde::Deserialize;
use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::netx;
use super::types::{Illust, ListResult, UserPreview, UserPreviewResult};

pub(super) fn client_credentials() -> Result<(String, String), PixivError> {
    let id = std::env::var("PIXIV_CLIENT_ID").ok();
    let secret = std::env::var("PIXIV_CLIENT_SECRET").ok();
    let pair = match (id, secret) {
        (None, None) => option_env!("PIXIV_CLIENT_ID")
            .zip(option_env!("PIXIV_CLIENT_SECRET"))
            .map(|(a, b)| (a.to_owned(), b.to_owned())),
        (a, b) => a.zip(b),
    };
    pair.filter(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty())
        .ok_or_else(|| PixivError::msg("请先设置 PIXIV_CLIENT_ID 和 PIXIV_CLIENT_SECRET，再重新启动 LiAphotos"))
}

pub const AUTH_URL: &str = "https://oauth.secure.pixiv.net/auth/token";
pub const API_BASE: &str = "https://app-api.pixiv.net";
pub const USER_AGENT: &str = "PixivAndroidApp/5.0.0 (Android 14; Pixel 8)";

#[derive(Debug, Clone)]
pub struct ApiError {
    pub op: String,
    pub status: u16,
    pub body: String,
    pub retry_after: Duration,
    pub denied: bool,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: HTTP {}", self.op, self.status)?;
        if !self.body.is_empty() {
            let trimmed = self.body.trim();
            let snippet: String = if trimmed.chars().count() > 300 {
                let mut s: String = trimmed.chars().take(300).collect();
                s.push('…');
                s
            } else {
                trimmed.to_string()
            };
            write!(f, " {snippet}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub enum PixivError {
    Api(ApiError),
    Message(String),
}

impl fmt::Display for PixivError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PixivError::Api(a) => a.fmt(f),
            PixivError::Message(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PixivError {}

impl PixivError {
    pub fn msg(m: impl Into<String>) -> Self {
        PixivError::Message(m.into())
    }
    fn api(&self) -> Option<&ApiError> {
        match self {
            PixivError::Api(a) => Some(a),
            PixivError::Message(_) => None,
        }
    }
    pub fn is_denied(&self) -> bool {
        match self.api() {
            Some(a) => a.denied || a.status == 403,
            None => false,
        }
    }
    pub fn is_rate_limited(&self) -> bool {
        match self.api() {
            Some(a) => {
                if a.status == 429 {
                    true
                } else if a.status == 403 {
                    let low = a.body.to_ascii_lowercase();
                    low.contains("rate limit") || low.contains("too many")
                } else {
                    false
                }
            }
            None => false,
        }
    }
    pub fn is_unauthorized(&self) -> bool {
        self.api().map(|a| a.status == 401).unwrap_or(false)
    }
    pub fn retry_after(&self) -> Duration {
        self.api().map(|a| a.retry_after).unwrap_or(Duration::ZERO)
    }
}

struct TokenState {
    refresh_token: String,
    access_token: String,
    expiry: Option<Instant>,
    scope: String,
    user_id: String,
}

pub struct Client {
    token: Mutex<TokenState>,
}

#[derive(Deserialize)]
struct AuthResponse {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    user: AuthUser,
}
#[derive(Default, Deserialize)]
struct AuthUser {
    #[serde(default)]
    id: String,
}

impl Client {
    pub fn new(refresh_token: &str) -> Self {
        Client {
            token: Mutex::new(TokenState {
                refresh_token: refresh_token.to_string(),
                access_token: String::new(),
                expiry: None,
                scope: String::new(),
                user_id: String::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TokenState> {
        self.token.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn ensure_token(&self) -> Result<(), PixivError> {
        let mut st = self.lock();
        self.refresh_locked(&mut st)
    }

    pub fn refresh_token_now(&self) -> String {
        self.lock().refresh_token.clone()
    }

    fn refresh_locked(&self, st: &mut TokenState) -> Result<(), PixivError> {
        if !st.access_token.is_empty() {
            if let Some(exp) = st.expiry {
                if Instant::now() + Duration::from_secs(60) < exp {
                    return Ok(());
                }
            }
        }
        let (id, secret) = client_credentials()?;
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", &id)
            .append_pair("client_secret", &secret)
            .append_pair("grant_type", "refresh_token")
            .append_pair("refresh_token", &st.refresh_token)
            .finish();
        let resp = netx::request(
            "POST",
            AUTH_URL,
            &[
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("User-Agent", USER_AGENT),
            ],
            Some(("", form.into_bytes())),
            Duration::from_secs(30),
        )
        .map_err(|e| PixivError::msg(format!("认证请求失败: {e}")))?;
        let status = resp.status().as_u16();
        let body = resp
            .bytes()
            .map_err(|e| PixivError::msg(format!("读取认证响应失败: {e}")))?;
        if status != 200 {
            return Err(PixivError::msg(format!(
                "认证失败 [{status}]: {}",
                String::from_utf8_lossy(&body)
            )));
        }
        let ar: AuthResponse = serde_json::from_slice(&body)
            .map_err(|e| PixivError::msg(format!("解析认证响应失败: {e}")))?;
        if ar.access_token.is_empty() {
            return Err(PixivError::msg(
                "认证响应中缺少 access_token，请检查 PIXIV_REFRESH_TOKEN 是否有效",
            ));
        }
        st.access_token = ar.access_token;
        st.expiry = Some(Instant::now() + Duration::from_secs(ar.expires_in.max(0) as u64));
        st.scope = ar.scope;
        if !ar.user.id.is_empty() {
            st.user_id = ar.user.id;
        }
        if !ar.refresh_token.is_empty() {
            st.refresh_token = ar.refresh_token;
        }
        Ok(())
    }

    pub fn user_id(&self) -> String {
        self.lock().user_id.clone()
    }

    fn send(
        &self,
        method: &str,
        full_url: &str,
        op: &str,
        body: Option<(&str, Vec<u8>)>,
    ) -> Result<Vec<u8>, PixivError> {
        match self.send_once(method, full_url, op, body.as_ref()) {
            Err(e) if e.is_unauthorized() => {
                {
                    let mut st = self.lock();
                    st.access_token.clear();
                }
                self.ensure_token()?;
                self.send_once(method, full_url, op, body.as_ref())
            }
            other => other,
        }
    }

    fn send_once(
        &self,
        method: &str,
        full_url: &str,
        op: &str,
        body: Option<&(&str, Vec<u8>)>,
    ) -> Result<Vec<u8>, PixivError> {
        let tok = self.lock().access_token.clone();
        let mut headers: Vec<(&str, &str)> = vec![
            ("User-Agent", USER_AGENT),
            ("App-OS", "android"),
            ("App-OS-Version", "14"),
            ("App-Version", "5.0.0"),
        ];
        let auth_value = format!("Bearer {tok}");
        let content_type = body.map(|(ct, _)| *ct).unwrap_or("");
        let mut all_headers: Vec<(&str, &str)> = Vec::new();
        all_headers.push(("Authorization", auth_value.as_str()));
        all_headers.extend(headers.drain(..));
        if !content_type.is_empty() {
            all_headers.push(("Content-Type", content_type));
        }
        let body_owned: Option<(&str, Vec<u8>)> = body.map(|(_, data)| ("", data.clone()));
        let resp = netx::request(method, full_url, &all_headers, body_owned, Duration::from_secs(30))
            .map_err(|e| PixivError::msg(format!("{op} 请求失败: {e}")))?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(Duration::ZERO);
        let data = resp
            .bytes()
            .map_err(|e| PixivError::msg(format!("读取 {op} 响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(PixivError::Api(ApiError {
                op: op.to_string(),
                status,
                body: String::from_utf8_lossy(&data).to_string(),
                retry_after,
                denied: false,
            }));
        }
        Ok(data.to_vec())
    }

    pub fn list(&self, path: &str, params: &[(String, String)]) -> Result<ListResult, PixivError> {
        self.ensure_token()?;
        let q = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(params.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .finish();
        let full_url = if q.is_empty() {
            format!("{API_BASE}{path}")
        } else {
            format!("{API_BASE}{path}?{q}")
        };
        let op = if q.is_empty() {
            format!("list {path}")
        } else {
            format!("list {path}?{q}")
        };
        self.list_inner(&full_url, &op)
    }

    pub fn list_url(&self, full_url: &str) -> Result<ListResult, PixivError> {
        self.ensure_token()?;
        if !full_url.starts_with(API_BASE) {
            return Err(PixivError::msg(format!(
                "拒绝请求非 app-api 的地址: {full_url}"
            )));
        }
        self.list_inner(full_url, &format!("list {full_url}"))
    }

    fn list_inner(&self, full_url: &str, op: &str) -> Result<ListResult, PixivError> {
        let data = self.send("GET", full_url, op, None)?;
        #[derive(Deserialize)]
        struct Lr {
            #[serde(default, deserialize_with = "null_vec")]
            illusts: Vec<Illust>,
            #[serde(default)]
            next_url: Option<String>,
        }
        let lr: Lr = serde_json::from_slice(&data)
            .map_err(|e| PixivError::msg(format!("解析列表响应失败: {e}")))?;
        Ok(ListResult { illusts: lr.illusts, next_url: lr.next_url.unwrap_or_default() })
    }

    pub fn following(
        &self,
        user_id: &str,
        restrict: &str,
        offset: i32,
    ) -> Result<UserPreviewResult, PixivError> {
        self.ensure_token()?;
        let mut params: Vec<(String, String)> = Vec::new();
        // sorted keys as Go's url.Values.Encode: offset, [restrict], user_id
        params.push(("offset".into(), offset.to_string()));
        if !restrict.is_empty() {
            params.push(("restrict".into(), restrict.to_string()));
        }
        params.push(("user_id".into(), user_id.to_string()));
        params.sort_by(|a, b| a.0.cmp(&b.0));
        let q = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(params.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .finish();
        let op = format!("list /v1/user/following?{q}");
        let data = self.send("GET", &format!("{API_BASE}/v1/user/following?{q}"), &op, None)?;
        #[derive(Deserialize)]
        struct Lr {
            #[serde(default, deserialize_with = "null_vec")]
            user_previews: Vec<UserPreview>,
            #[serde(default)]
            next_url: Option<String>,
        }
        let lr: Lr = serde_json::from_slice(&data)
            .map_err(|e| PixivError::msg(format!("解析关注列表失败: {e}")))?;
        Ok(UserPreviewResult {
            previews: lr.user_previews,
            next_url: lr.next_url.unwrap_or_default(),
        })
    }

    pub fn bookmark_add(&self, illust_id: i64, restrict: &str) -> Result<(), PixivError> {
        self.write(
            &format!("{API_BASE}/v2/illust/bookmark/add"),
            "bookmark/add",
            vec![("illust_id".to_string(), illust_id.to_string()), ("restrict".to_string(), restrict.to_string())],
        )
    }

    pub fn bookmark_delete(&self, illust_id: i64) -> Result<(), PixivError> {
        self.write(
            &format!("{API_BASE}/v1/illust/bookmark/delete"),
            "bookmark/delete",
            vec![("illust_id".to_string(), illust_id.to_string())],
        )
    }

    fn write(&self, full_url: &str, op: &str, fields: Vec<(String, String)>) -> Result<(), PixivError> {
        self.ensure_token()?;
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .finish();
        let data = self.send(
            "POST",
            full_url,
            op,
            Some(("application/x-www-form-urlencoded", body.into_bytes())),
        )?;
        #[derive(Deserialize)]
        struct Probe {
            #[serde(default)]
            error: bool,
            #[serde(default)]
            message: String,
        }
        if let Ok(p) = serde_json::from_slice::<Probe>(&data) {
            if p.error {
                return Err(PixivError::Api(ApiError {
                    op: op.to_string(),
                    status: 200,
                    body: p.message,
                    retry_after: Duration::ZERO,
                    denied: true,
                }));
            }
        }
        Ok(())
    }

    pub fn follow_add(&self, user_id: i64, restrict: &str) -> Result<(), PixivError> {
        self.write(
            &format!("{API_BASE}/v1/user/follow/add"),
            "user/follow/add",
            vec![("user_id".to_string(), user_id.to_string()), ("restrict".to_string(), restrict.to_string())],
        )
    }

    pub fn follow_delete(&self, user_id: i64) -> Result<(), PixivError> {
        self.write(
            &format!("{API_BASE}/v1/user/follow/delete"),
            "user/follow/delete",
            vec![("user_id".to_string(), user_id.to_string())],
        )
    }
}

fn null_vec<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}
