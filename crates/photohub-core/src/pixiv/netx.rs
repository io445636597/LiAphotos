use reqwest::blocking::Client;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

pub struct ProxyConfig {
    pub proxy: Option<Url>,
    pub source: String,
    pub no_proxy: Vec<String>,
}

impl ProxyConfig {
    pub fn redacted(&self) -> Option<String> {
        self.proxy.as_ref().map(redact_proxy_url)
    }
}

struct Net {
    cfg: ProxyConfig,
    proxied: Option<Client>,
    direct: Client,
}

static NET: OnceLock<Net> = OnceLock::new();

fn build_clients(cfg: &ProxyConfig) -> (Option<Client>, Client) {
    let direct = Client::builder()
        .no_proxy()
        .build()
        .unwrap_or_else(|_| Client::new());
    let proxied = cfg.proxy.as_ref().and_then(|u| {
        Client::builder()
            .proxy(reqwest::Proxy::all(u.as_str()).ok()?)
            .build()
            .ok()
    });
    (proxied, direct)
}

fn net() -> &'static Net {
    NET.get_or_init(|| {
        let cfg = resolve_proxy_config();
        let (proxied, direct) = build_clients(&cfg);
        Net { cfg, proxied, direct }
    })
}

pub fn init() {
    let n = net();
    if let Some(p) = n.cfg.redacted() {
        eprintln!("[*] 使用代理 {p} (来源: {})", n.cfg.source);
    } else {
        eprintln!("[*] 未检测到代理，将直连 Pixiv");
    }
}

pub fn proxy_config() -> &'static ProxyConfig {
    &net().cfg
}

fn resolve_proxy_config() -> ProxyConfig {
    let no_proxy_env = || {
        let mut out: Vec<String> = Vec::new();
        for k in ["NO_PROXY", "no_proxy"] {
            if let Some(v) = env_str(k) {
                out.extend(split_no_proxy(&[v.as_str()]));
            }
        }
        out
    };
    let make = |proxy: Option<Url>, source: &str, no_proxy: Vec<String>| ProxyConfig {
        proxy,
        source: source.to_string(),
        no_proxy,
    };
    if let Some(raw) = env_str("PIXIV_PROXY").filter(|s| !s.trim().is_empty()) {
        match normalize_proxy_url(&raw) {
            Ok(u) => return make(Some(u), "环境变量 PIXIV_PROXY", no_proxy_env()),
            Err(e) => eprintln!("[!] PIXIV_PROXY 无效 ({raw}): {e}"),
        }
        // fallthrough with no proxy (mirrors Go switch behavior where invalid breaks out)
        return make(None, "", Vec::new());
    }
    if has_env_proxy() {
        let raw = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]
            .iter()
            .filter_map(|k| env_str(k))
            .find(|s| !s.is_empty());
        return match raw {
            Some(raw) => match normalize_proxy_url(&raw) {
                Ok(u) => make(Some(u), "环境变量 HTTPS_PROXY", no_proxy_env()),
                Err(_) => make(None, "", Vec::new()),
            },
            None => make(None, "", Vec::new()),
        };
    }
    #[cfg(windows)]
    {
        if let Some((server, override_val)) = read_windows_proxy() {
            let server = parse_proxy_server(&server);
            if server.is_empty() {
                return make(None, "", Vec::new());
            }
            match normalize_proxy_url(&server) {
                Ok(u) => {
                    let mut vals = vec![env_str("NO_PROXY").unwrap_or_default(), env_str("no_proxy").unwrap_or_default(), override_val];
                    let refs: Vec<&str> = vals.iter().map(|s| s.as_str()).collect();
                    return make(Some(u), "Windows 注册表", split_no_proxy(&refs));
                }
                Err(e) => {
                    eprintln!("[!] 注册表中的代理地址无效 ({server}): {e}");
                    return make(None, "", Vec::new());
                }
            }
        }
    }
    make(None, "", Vec::new())
}

fn env_str(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

pub fn preflight_check() -> Result<(), String> {
    let cfg = proxy_config();
    let Some(u) = cfg.proxy.as_ref() else { return Ok(()) };
    let host = u.host_str().unwrap_or("");
    let port: u16 = u.port().unwrap_or(if u.scheme() == "https" { 443 } else { 80 });
    let addr_str = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let addrs: Vec<SocketAddr> = match (host, port).to_socket_addrs() {
        Ok(it) => it.collect(),
        Err(_) => return Err(format!("无法连接代理 {addr_str}")),
    };
    let ok = addrs
        .iter()
        .any(|addr| TcpStream::connect_timeout(addr, Duration::from_secs(2)).is_ok());
    if !ok {
        return Err(format!("无法连接代理 {addr_str}"));
    }
    Ok(())
}

pub fn redact_proxy_url(u: &Url) -> String {
    if u.password().is_none() {
        return u.as_str().to_string();
    }
    let mut c = u.clone();
    let _ = c.set_password(Some("***"));
    c.as_str().to_string()
}

pub fn normalize_proxy_url(raw: &str) -> Result<Url, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("地址为空".into());
    }
    let mut u = match Url::parse(raw) {
        Ok(u) if !u.scheme().is_empty() && u.host_str().map(|h| !h.is_empty()).unwrap_or(false) => u,
        _ => Url::parse(&format!("http://{raw}")).map_err(|e| e.to_string())?,
    };
    if u.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err("缺少主机名".into());
    }
    match u.scheme() {
        "http" | "https" | "socks5" | "socks5h" => {}
        other => return Err(format!("不支持的代理协议 {other:?}")),
    }
    if u.path() == "/" && u.query().is_none() {
        u.set_path("");
    }
    Ok(u)
}

fn has_env_proxy() -> bool {
    ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]
        .iter()
        .any(|k| env_str(k).map(|v| !v.is_empty()).unwrap_or(false))
}

#[cfg(windows)]
fn read_windows_proxy() -> Option<(String, String)> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
        .ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").unwrap_or(0);
    if enabled == 0 {
        return None;
    }
    let server: String = key.get_value("ProxyServer").unwrap_or_default();
    if server.trim().is_empty() {
        return None;
    }
    let override_val: String = key.get_value("ProxyOverride").unwrap_or_default();
    Some((server, override_val))
}

pub fn parse_proxy_server(v: &str) -> String {
    let v = v.trim();
    if v.is_empty() || !v.contains('=') {
        return v.to_string();
    }
    let (mut http_p, mut https_p, mut socks_p) = (String::new(), String::new(), String::new());
    for seg in v.split(';') {
        let Some((k, val)) = seg.trim().split_once('=') else { continue };
        match k.trim().to_ascii_lowercase().as_str() {
            "https" => https_p = val.trim().to_string(),
            "http" => http_p = val.trim().to_string(),
            "socks" => socks_p = val.trim().to_string(),
            _ => {}
        }
    }
    if !https_p.is_empty() {
        https_p
    } else if !http_p.is_empty() {
        http_p
    } else if !socks_p.is_empty() {
        format!("socks5://{socks_p}")
    } else {
        String::new()
    }
}

pub fn split_no_proxy(vals: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for v in vals {
        for seg in v.split([',', ';']) {
            let seg = seg.trim();
            if !seg.is_empty() {
                out.push(seg.to_string());
            }
        }
    }
    out
}

pub fn host_bypassed(host: &str, list: &[String]) -> bool {
    if host.is_empty() {
        return false;
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" {
        return true;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if ip.is_loopback() {
            return true;
        }
    }
    for raw in list {
        let pat = raw.trim().to_ascii_lowercase();
        if pat.is_empty() {
            continue;
        }
        if pat == "*" {
            return true;
        }
        if pat == "<local>" {
            if !host.contains('.') {
                return true;
            }
            continue;
        }
        if match_host_pattern(&host, &pat) {
            return true;
        }
    }
    false
}

fn match_host_pattern(host: &str, pat: &str) -> bool {
    if pat.contains('/') {
        if let Some((net, prefix)) = pat.split_once('/') {
            if let (Ok(net_ip), Ok(prefix)) = (net.parse::<IpAddr>(), prefix.parse::<u32>()) {
                if let Ok(ip) = host.parse::<IpAddr>() {
                    return cidr_contains(net_ip, prefix, ip);
                }
            }
        }
        return false;
    }
    if let Some(rest) = pat.strip_prefix('.') {
        return host == rest || host.ends_with(pat);
    }
    if !pat.contains('*') {
        return host == pat || host.ends_with(&format!(".{pat}"));
    }
    glob_match(host, pat)
}

fn cidr_contains(net: IpAddr, prefix: u32, ip: IpAddr) -> bool {
    match (net, ip) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            if prefix > 32 {
                return false;
            }
            if prefix == 0 {
                return true;
            }
            let mask = u32::MAX << (32 - prefix);
            (u32::from(a) & mask) == (u32::from(b) & mask)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            if prefix > 128 {
                return false;
            }
            if prefix == 0 {
                return true;
            }
            let mask = u128::MAX << (128 - prefix);
            (u128::from(a) & mask) == (u128::from(b) & mask)
        }
        _ => false,
    }
}

fn glob_match(s: &str, pat: &str) -> bool {
    let (s, pat) = (s.as_bytes(), pat.as_bytes());
    let (mut si, mut pi, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while si < s.len() {
        if pi < pat.len() && pat[pi] == s[si] {
            si += 1;
            pi += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

/// Perform an HTTP request through the resolved proxy (or direct when bypassed).
pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<(&str, Vec<u8>)>,
    timeout: Duration,
) -> Result<reqwest::blocking::Response, reqwest::Error> {
    let n = net();
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_default();
    let client = if n.cfg.proxy.is_some() && !host_bypassed(&host, &n.cfg.no_proxy) {
        n.proxied.as_ref().unwrap_or(&n.direct)
    } else {
        &n.direct
    };
    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut rb = client.request(m, url).timeout(timeout);
    for (k, v) in headers {
        rb = rb.header(*k, *v);
    }
    if let Some((ct, data)) = body {
        if !ct.is_empty() {
            rb = rb.header("Content-Type", ct);
        }
        rb = rb.body(data);
    }
    rb.send()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_server_forms() {
        assert_eq!(parse_proxy_server("127.0.0.1:7890"), "127.0.0.1:7890");
        assert_eq!(parse_proxy_server("http=127.0.0.1:8080;https=127.0.0.1:8443;"), "127.0.0.1:8443");
        assert_eq!(parse_proxy_server("http=a:1;socks=b:2"), "a:1");
        assert_eq!(parse_proxy_server("socks=b:2"), "socks5://b:2");
        assert_eq!(parse_proxy_server(""), "");
    }

    #[test]
    fn normalize_urls() {
        assert_eq!(normalize_proxy_url("127.0.0.1:7890").unwrap().as_str(), "http://127.0.0.1:7890/");
        assert_eq!(normalize_proxy_url("socks5://127.0.0.1:1080").unwrap().scheme(), "socks5");
        assert!(normalize_proxy_url("ftp://x:1").is_err());
        assert!(normalize_proxy_url("   ").is_err());
        let red = redact_proxy_url(&Url::parse("http://user:pass@h:1").unwrap());
        assert_eq!(red, "http://user:***@h:1/");
    }

    #[test]
    fn bypass_matching() {
        let list: Vec<String> = split_no_proxy(&["localhost, .example.com;*.foo.cn,<local>,10.0.0.0/8"]);
        assert!(host_bypassed("localhost", &list));
        assert!(host_bypassed("127.0.0.1", &list));
        assert!(host_bypassed("a.example.com", &list));
        assert!(host_bypassed("example.com", &list));
        assert!(host_bypassed("x.foo.cn", &list));
        assert!(host_bypassed("intranet", &list));
        assert!(host_bypassed("10.2.3.4", &list));
        assert!(!host_bypassed("app-api.pixiv.net", &list));
        assert!(host_bypassed("anything", &split_no_proxy(&["*"])));
    }
}
