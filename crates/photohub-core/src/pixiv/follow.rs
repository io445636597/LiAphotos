use serde::Serialize;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::client::{Client, PixivError};
use super::sched::Scheduler;

pub const PAGE_SIZE: i32 = 30;
const TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
pub struct Artist {
    pub user_id: i64,
    pub name: String,
    pub account: String,
    pub pending: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListResult {
    pub artists: Vec<Artist>,
    pub has_more: bool,
    pub unavailable: bool,
    pub message: String,
}

#[derive(Default)]
struct State {
    artists: Vec<Artist>,
    seen: HashSet<i64>,
    next_url: String,
    has_more: bool,
    loaded_at: Option<Instant>,
    unavailable: Option<String>,
}

pub struct FollowService {
    client: Arc<Client>,
    gate: Arc<Scheduler>,
    self_id: String,
    inner: Mutex<State>,
    fetch_mu: Mutex<()>,
}

impl FollowService {
    pub fn new(client: Arc<Client>, gate: Arc<Scheduler>, self_id: String) -> Self {
        FollowService {
            client,
            gate,
            self_id,
            inner: Mutex::new(State::default()),
            fetch_mu: Mutex::new(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn current(&self, unavailable: bool) -> ListResult {
        let st = self.lock();
        ListResult {
            artists: st.artists.clone(),
            has_more: st.has_more,
            unavailable,
            message: st.unavailable.clone().unwrap_or_default(),
        }
    }

    fn fresh(st: &State) -> bool {
        match st.loaded_at {
            Some(t) => t.elapsed() < TTL,
            None => false,
        }
    }

    /// First page of the following list (cached for 60s unless `force`).
    pub fn list(&self, force: bool) -> Result<ListResult, PixivError> {
        {
            let st = self.lock();
            if !force && Self::fresh(&st) {
                let unavail = st.unavailable.is_some();
                drop(st);
                return Ok(self.current(unavail));
            }
        }
        let _fm = self.fetch_mu.lock().unwrap_or_else(|e| e.into_inner());
        {
            let st = self.lock();
            if !force && Self::fresh(&st) {
                let unavail = st.unavailable.is_some();
                drop(st);
                return Ok(self.current(unavail));
            }
        }
        let res = self.fetch_page(None);
        match res {
            Ok((page, next_url)) => {
                let mut st = self.lock();
                st.artists.clear();
                st.seen.clear();
                let mut artists = Vec::new();
                for a in page {
                    if st.seen.insert(a.user_id) {
                        artists.push(a);
                    }
                }
                st.artists = artists;
                st.next_url = next_url;
                st.has_more = !st.next_url.is_empty();
                st.loaded_at = Some(Instant::now());
                st.unavailable = None;
                drop(st);
                Ok(self.current(false))
            }
            Err(e) if e.is_denied() => {
                let mut st = self.lock();
                st.artists.clear();
                st.seen.clear();
                st.next_url.clear();
                st.has_more = false;
                st.loaded_at = Some(Instant::now());
                st.unavailable = Some("当前 refresh_token 无法读取关注列表".to_string());
                drop(st);
                Ok(self.current(true))
            }
            Err(e) => Err(e),
        }
    }

    pub fn load_more(&self) -> Result<ListResult, PixivError> {
        let _fm = self.fetch_mu.lock().unwrap_or_else(|e| e.into_inner());
        let next = {
            let st = self.lock();
            if st.unavailable.is_some() {
                drop(st);
                return Ok(self.current(true));
            }
            st.next_url.clone()
        };
        if next.is_empty() {
            return Ok(self.current(false));
        }
        match self.fetch_page(Some(&next)) {
            Ok((page, new_next)) => {
                let mut st = self.lock();
                let mut added = Vec::new();
                for a in page {
                    if st.seen.insert(a.user_id) {
                        added.push(a);
                    }
                }
                st.artists.extend(added);
                st.next_url = new_next;
                st.has_more = !st.next_url.is_empty();
                st.loaded_at = Some(Instant::now());
                drop(st);
                Ok(self.current(false))
            }
            Err(e) if e.is_denied() => {
                let mut st = self.lock();
                st.unavailable = Some("当前 refresh_token 无法读取关注列表".to_string());
                st.has_more = false;
                st.next_url.clear();
                drop(st);
                Ok(self.current(true))
            }
            Err(e) => Err(e),
        }
    }

    fn fetch_page(&self, next_url: Option<&str>) -> Result<(Vec<Artist>, String), PixivError> {
        if !self.gate.acquire() {
            return Err(PixivError::msg("已停止"));
        }
        let offset = next_url.map(offset_from_url).unwrap_or(0);
        let res = self.client.following(&self.self_id, "public", offset);
        if let Err(ref e) = res {
            self.gate.penalize(e);
            return Err(res.err().unwrap());
        }
        let r = res.unwrap();
        let artists = r
            .previews
            .into_iter()
            .map(|p| Artist {
                user_id: p.user.id,
                name: p.user.name,
                account: p.user.account,
                pending: p.is_accept_request,
            })
            .collect();
        Ok((artists, r.next_url))
    }

    /// Record a successful follow so the cached list reflects it immediately.
    pub fn note_followed(&self, user_id: i64, name: &str) {
        let mut st = self.lock();
        if st.seen.insert(user_id) {
            st.artists.push(Artist { user_id, name: name.to_string(), account: String::new(), pending: false });
        }
    }

    pub fn note_unfollowed(&self, user_id: i64) {
        let mut st = self.lock();
        st.artists.retain(|a| a.user_id != user_id);
        st.seen.remove(&user_id);
    }

    pub fn invalidate(&self) {
        self.lock().loaded_at = None;
    }
}

fn offset_from_url(u: &str) -> i32 {
    if let Ok(parsed) = url::Url::parse(u) {
        for (k, v) in parsed.query_pairs() {
            if k == "offset" {
                if let Ok(n) = v.parse::<i32>() {
                    return n;
                }
            }
        }
    }
    0
}
