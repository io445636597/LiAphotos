use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::client::{Client, PixivError};
use super::event::{EventSink, PixivEvent};
use super::source::{self, IDs};
use super::store::{Filter, Store};

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub interval: Duration,
    pub base_wait: Duration,
    pub max_wait: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            interval: Duration::from_secs(1),
            base_wait: Duration::from_secs(5),
            max_wait: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone)]
struct Job {
    source: String,
    gen: i32,
    page: i32,
    offset: i32,
    ids: IDs,
    seq: u64,
}

impl Job {
    fn key(&self) -> String {
        format!("{}|{}|{}|{}", self.source, self.gen, self.page, self.offset)
    }
}

#[derive(Debug, Clone, Default)]
struct Walk {
    cursor: String,
    fetched: i32,
    target: i32,
    done: bool,
    queued: bool,
}

struct Inner {
    queue: Vec<Job>,
    queued: HashSet<String>,
    done: HashSet<String>,
    seq: u64,
    active: String,
    focus: i32,
    artist: String,
    self_id: String,
    filter: Filter,
    warned: HashSet<String>,
    zero_streak: HashMap<String, i32>,
    walks: HashMap<String, Walk>,
    last_req: Option<Instant>,
    backoff: Duration,
    gate_until: Option<Instant>,
}

pub struct Scheduler {
    client: Arc<Client>,
    store: Arc<Store>,
    events: EventSink,
    cfg: Config,
    inner: Mutex<Inner>,
    cv: Condvar,
    gate_mu: Mutex<()>,
    stopped: AtomicBool,
}

pub fn page_base(page: i32) -> i32 {
    page * source::PAGE_SIZE
}

pub fn next_offset(page: i32, offset: i32) -> i32 {
    let next = offset + source::FETCH_STEP;
    if next >= page_base(page) + source::PAGE_SIZE {
        -1
    } else {
        next
    }
}

impl Scheduler {
    pub fn new(client: Arc<Client>, store: Arc<Store>, events: EventSink, cfg: Config) -> Self {
        Scheduler {
            client,
            store,
            events,
            cfg,
            inner: Mutex::new(Inner {
                queue: Vec::new(),
                queued: HashSet::new(),
                done: HashSet::new(),
                seq: 0,
                active: String::new(),
                focus: 0,
                artist: String::new(),
                self_id: String::new(),
                filter: Filter::default(),
                warned: HashSet::new(),
                zero_streak: HashMap::new(),
                walks: HashMap::new(),
                last_req: None,
                backoff: Duration::ZERO,
                gate_until: None,
            }),
            cv: Condvar::new(),
            gate_mu: Mutex::new(()),
            stopped: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn broadcast(&self, ev: PixivEvent) {
        (self.events)(ev);
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.cv.notify_all();
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn set_active(&self, src_key: &str, page: i32) {
        {
            let mut inner = self.lock();
            inner.active = src_key.to_string();
            inner.focus = page;
            self.store.set_focus(src_key, page);
            for p in (page - 1)..=(page + 1) {
                self.ensure_locked(&mut inner, src_key, p);
            }
            self.sort_locked(&mut inner);
        }
        self.signal();
    }

    pub fn reset(&self, src_key: &str) {
        self.store.reset(src_key);
        {
            let mut inner = self.lock();
            let prefix = format!("{src_key}|");
            inner.done.retain(|k| !k.starts_with(&prefix));
            inner.warned.remove(src_key);
            inner.zero_streak.remove(src_key);
            inner.walks.remove(src_key);
            inner.active = src_key.to_string();
            inner.focus = 0;
            self.store.set_focus(src_key, 0);
            self.ensure_locked(&mut inner, src_key, 0);
            self.ensure_locked(&mut inner, src_key, 1);
            self.sort_locked(&mut inner);
        }
        self.signal();
    }

    pub fn set_filter(&self, f: Filter) {
        self.lock().filter = f;
    }

    pub fn filter(&self) -> Filter {
        self.lock().filter
    }

    pub fn set_artist(&self, id: &str) {
        self.lock().artist = id.to_string();
        self.signal();
    }

    pub fn set_self(&self, id: &str) {
        self.lock().self_id = id.to_string();
    }

    pub fn acquire(&self) -> bool {
        let _gate = self.gate_mu.lock().unwrap_or_else(|e| e.into_inner());
        if !self.wait_turn() {
            return false;
        }
        self.lock().last_req = Some(Instant::now());
        true
    }

    pub fn penalize(&self, err: &PixivError) {
        if !err.is_rate_limited() {
            return;
        }
        let wait = {
            let mut inner = self.lock();
            self.throttle_locked(&mut inner, err)
        };
        if let Some(w) = wait {
            self.broadcast(PixivEvent::Throttle { retry_in_ms: w.as_millis() as i64 });
        }
    }

    fn throttle_locked(&self, inner: &mut Inner, err: &PixivError) -> Option<Duration> {
        if !err.is_rate_limited() {
            return None;
        }
        inner.backoff *= 2;
        if inner.backoff < self.cfg.base_wait {
            inner.backoff = self.cfg.base_wait;
        }
        let ra = err.retry_after();
        if ra > inner.backoff {
            inner.backoff = ra;
        }
        if inner.backoff > self.cfg.max_wait {
            inner.backoff = self.cfg.max_wait;
        }
        inner.gate_until = Some(Instant::now() + inner.backoff);
        Some(inner.backoff)
    }

    pub fn run(&self) {
        while let Some(job) = self.pop() {
            self.execute(job);
        }
    }

    fn pop(&self) -> Option<Job> {
        loop {
            {
                let mut inner = self.lock();
                if !inner.queue.is_empty() {
                    let j = inner.queue.remove(0);
                    inner.queued.remove(&j.key());
                    return Some(j);
                }
                if self.is_stopped() {
                    return None;
                }
                let _ = self.cv.wait_timeout(inner, Duration::from_millis(200));
            }
        }
    }

    fn execute(&self, job: Job) {
        let Some(src) = source::by_key(&job.source) else { return };
        if src.cursor_based() {
            self.execute_cursor(&job, src);
            return;
        }
        let Some((path, params)) = src.request(job.offset, &job.ids) else {
            self.mark_done(&job);
            self.warn_once(&job.source, "该来源缺少必要的账号参数（画师 UID / 本人 UID），无法抓取");
            return;
        };
        if self.store.gen_of(&job.source) != job.gen {
            self.mark_done(&job);
            return;
        }
        if !self.wait_turn() {
            return;
        }
        let res = self.client.list(&path, &params);
        let filter = {
            let mut inner = self.lock();
            inner.last_req = Some(Instant::now());
            if let Err(ref e) = res {
                if let Some(wait) = self.throttle_locked(&mut inner, e) {
                    drop(inner);
                    self.broadcast(PixivEvent::Throttle { retry_in_ms: wait.as_millis() as i64 });
                    self.enqueue(job);
                    return;
                }
            }
            inner.backoff = Duration::ZERO;
            inner.filter
        };
        let res = match res {
            Ok(r) => r,
            Err(e) => {
                self.broadcast(PixivEvent::FetchError {
                    source: job.source.clone(),
                    page: job.page,
                    error: e.to_string(),
                });
                return;
            }
        };
        let exhausted = (res.illusts.len() as i32) < source::FETCH_STEP || res.next_url.is_empty();
        let before = self.store.count(&job.source);
        let changed = self.store.append(src, job.gen, job.page, &res.illusts, exhausted, filter);
        let added = self.store.count(&job.source) > before;
        self.mark_done(&job);
        if !res.illusts.is_empty() && !added {
            let streak = {
                let mut inner = self.lock();
                let z = inner.zero_streak.entry(job.source.clone()).or_insert(0);
                *z += 1;
                *z
            };
            if streak >= source::SUB_FETCH {
                self.store.mark_exhausted(&job.source);
                let snap = self.store.snapshot(&job.source);
                self.broadcast(PixivEvent::Batch { snapshot: snap });
                return;
            }
        } else {
            self.lock().zero_streak.insert(job.source.clone(), 0);
        }
        if changed {
            let snap = self.store.snapshot(&job.source);
            self.broadcast(PixivEvent::Batch { snapshot: snap });
        }
        if !exhausted {
            let next = next_offset(job.page, job.offset);
            if next >= 0 {
                self.enqueue(Job {
                    source: job.source.clone(),
                    gen: job.gen,
                    page: job.page,
                    offset: next,
                    ids: job.ids.clone(),
                    seq: 0,
                });
            }
        }
    }

    fn ensure_locked(&self, inner: &mut Inner, src_key: &str, page: i32) {
        let Some(src) = source::by_key(src_key) else { return };
        if page < 0 || page >= src.max_pages {
            return;
        }
        if src.cursor_based() {
            self.cursor_ensure_locked(inner, src_key, page);
            return;
        }
        let gen = self.store.gen_of(src_key);
        let base = page_base(page);
        let ids = IDs { artist: inner.artist.clone(), self_id: inner.self_id.clone() };
        let mut off = base;
        while off < base + source::PAGE_SIZE {
            let j = Job { source: src_key.to_string(), gen, page, offset: off, ids: ids.clone(), seq: 0 };
            let k = j.key();
            if !inner.done.contains(&k) && !inner.queued.contains(&k) {
                self.enqueue_locked(inner, j);
            }
            off += source::FETCH_STEP;
        }
    }

    fn enqueue_locked(&self, inner: &mut Inner, mut j: Job) {
        let k = j.key();
        if inner.done.contains(&k) || inner.queued.contains(&k) {
            return;
        }
        inner.seq += 1;
        j.seq = inner.seq;
        inner.queued.insert(k);
        inner.queue.push(j);
    }

    fn sort_locked(&self, inner: &mut Inner) {
        inner.queue.sort_by(|a, b| {
            let (active_src, focus) = (inner.active.clone(), inner.focus);
            if less(a, b, &active_src, focus) {
                std::cmp::Ordering::Less
            } else if less(b, a, &active_src, focus) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
    }

    fn enqueue(&self, job: Job) {
        {
            let mut inner = self.lock();
            self.enqueue_locked(&mut inner, job);
            self.sort_locked(&mut inner);
        }
        self.signal();
    }

    fn mark_done(&self, job: &Job) {
        self.lock().done.insert(job.key());
    }

    fn warn_once(&self, src_key: &str, msg: &str) {
        {
            let mut inner = self.lock();
            if !inner.warned.insert(src_key.to_string()) {
                return;
            }
        }
        self.broadcast(PixivEvent::FetchError {
            source: src_key.to_string(),
            page: 0,
            error: msg.to_string(),
        });
    }

    fn signal(&self) {
        self.cv.notify_all();
    }

    fn wait_turn(&self) -> bool {
        loop {
            if self.is_stopped() {
                return false;
            }
            let gate: Option<Instant> = {
                let inner = self.lock();
                let mut gate = inner.gate_until;
                if let Some(l) = inner.last_req {
                    let t = l + self.cfg.interval;
                    if gate.map_or(true, |g| t > g) {
                        gate = Some(t);
                    }
                }
                gate
            };
            let Some(gate) = gate else { return true };
            let now = Instant::now();
            if gate <= now {
                return true;
            }
            let d = (gate - now).min(Duration::from_millis(25));
            std::thread::sleep(d);
        }
    }

    fn cursor_ensure_locked(&self, inner: &mut Inner, src_key: &str, page: i32) {
        let Some(src) = source::by_key(src_key) else { return };
        if page < 0 || page >= src.max_pages {
            return;
        }
        {
            let w = inner.walks.entry(src_key.to_string()).or_default();
            if page > w.target {
                w.target = page;
            }
            if w.done || w.queued {
                return;
            }
            if w.fetched >= (w.target + 1) * source::PAGE_SIZE {
                return;
            }
            w.queued = true;
            let fetched = w.fetched;
            let ids = IDs { artist: inner.artist.clone(), self_id: inner.self_id.clone() };
            let job = Job {
                source: src_key.to_string(),
                gen: self.store.gen_of(src_key),
                page: fetched / source::PAGE_SIZE,
                offset: fetched,
                ids,
                seq: 0,
            };
            self.enqueue_locked(inner, job);
        }
    }

    fn cursor_release(&self, src_key: &str) {
        {
            let mut inner = self.lock();
            if let Some(w) = inner.walks.get_mut(src_key) {
                w.queued = false;
            }
        }
        self.signal();
    }

    fn execute_cursor(&self, job: &Job, src: &'static source::Source) {
        let (cursor, page) = {
            let inner = self.lock();
            match inner.walks.get(&job.source) {
                None => return,
                Some(w) => (w.cursor.clone(), w.fetched / source::PAGE_SIZE),
            }
        };
        if self.store.gen_of(&job.source) != job.gen {
            self.cursor_release(&job.source);
            return;
        }
        if !self.wait_turn() {
            self.cursor_release(&job.source);
            return;
        }
        let res = if cursor.is_empty() {
            match src.request(page_base(page), &job.ids) {
                None => {
                    self.cursor_release(&job.source);
                    self.warn_once(&job.source, "该来源缺少必要的账号参数（画师 UID / 本人 UID），无法抓取");
                    return;
                }
                Some((path, params)) => self.client.list(&path, &params),
            }
        } else {
            self.client.list_url(&cursor)
        };
        let filter = {
            let mut inner = self.lock();
            inner.last_req = Some(Instant::now());
            if let Err(ref e) = res {
                if let Some(wait) = self.throttle_locked(&mut inner, e) {
                    drop(inner);
                    self.broadcast(PixivEvent::Throttle { retry_in_ms: wait.as_millis() as i64 });
                    self.cursor_release(&job.source);
                    return;
                }
            }
            inner.backoff = Duration::ZERO;
            inner.filter
        };
        let res = match res {
            Ok(r) => r,
            Err(e) => {
                self.broadcast(PixivEvent::FetchError {
                    source: job.source.clone(),
                    page,
                    error: e.to_string(),
                });
                self.cursor_release(&job.source);
                return;
            }
        };
        let next_url = res.next_url.clone();
        let exhausted = next_url.is_empty() || res.illusts.is_empty();
        let before = self.store.count(&job.source);
        let changed = self.store.append(src, job.gen, page, &res.illusts, exhausted, filter);
        let added = self.store.count(&job.source) > before;
        {
            let mut inner = self.lock();
            if let Some(w) = inner.walks.get_mut(&job.source) {
                w.fetched += res.illusts.len() as i32;
                w.cursor = next_url;
                w.done = exhausted;
                w.queued = false;
                let target = w.target;
                if !res.illusts.is_empty() && !added {
                    let z = inner.zero_streak.entry(job.source.clone()).or_insert(0);
                    *z += 1;
                    if *z >= source::SUB_FETCH {
                        if let Some(w) = inner.walks.get_mut(&job.source) {
                            w.done = true;
                        }
                    }
                } else if added {
                    inner.zero_streak.insert(job.source.clone(), 0);
                }
                self.cursor_ensure_locked(&mut inner, &job.source, target);
            }
        }
        if changed {
            let snap = self.store.snapshot(&job.source);
            self.broadcast(PixivEvent::Batch { snapshot: snap });
        }
        self.signal();
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

fn less(a: &Job, b: &Job, active: &str, focus: i32) -> bool {
    let af = a.source == active;
    let bf = b.source == active;
    if af != bf {
        return af;
    }
    let ad = (a.page - focus).abs();
    let bd = (b.page - focus).abs();
    if ad != bd {
        return ad < bd;
    }
    if a.page != b.page {
        return a.page < b.page;
    }
    if a.offset != b.offset {
        return a.offset < b.offset;
    }
    a.seq < b.seq
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets() {
        for (page, want) in [(0, 0), (1, source::PAGE_SIZE), (2, 2 * source::PAGE_SIZE), (3, 3 * source::PAGE_SIZE)] {
            assert_eq!(page_base(page), want);
        }
        let ps = source::PAGE_SIZE;
        let step = source::FETCH_STEP;
        for (page, offset, want) in [
            (0, 0, step),
            (0, step, 2 * step),
            (0, 2 * step, 3 * step),
            (0, 3 * step, -1),
            (1, ps, ps + step),
            (1, ps + 3 * step, -1),
            (3, 3 * ps + 2 * step, 3 * ps + 3 * step),
            (3, 3 * ps + 3 * step, -1),
        ] {
            assert_eq!(next_offset(page, offset), want);
        }
    }

    #[test]
    fn ordering() {
        let mk = |source: &str, page: i32, offset: i32, seq: u64| Job {
            source: source.into(),
            gen: 0,
            page,
            offset,
            ids: IDs::default(),
            seq,
        };
        assert!(less(&mk("day", 9, 0, 0), &mk("week", 0, 0, 0), "day", 3));
        assert!(less(&mk("day", 2, 0, 0), &mk("day", 8, 0, 0), "day", 3));
        assert!(less(&mk("day", 4, 0, 0), &mk("day", 6, 0, 0), "day", 5));
        assert!(less(&mk("day", 3, 0, 0), &mk("day", 3, 30, 0), "day", 3));
        assert!(less(&mk("day", 3, 0, 1), &mk("day", 3, 0, 2), "day", 3));
    }
}
