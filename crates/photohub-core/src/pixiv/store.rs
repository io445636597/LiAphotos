use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use super::source::{self, Source};
use super::types::Illust;
use super::urls::{self, Tier, URLSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lite {
    pub id: i64,
    pub p: i32,
    pub w: i64,
    pub h: i64,
    pub pages: i32,
    pub title: String,
    pub author: String,
    pub author_id: i64,
    pub followed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Full {
    pub id: i64,
    pub p: i32,
    pub pages: i32,
    pub title: String,
    pub width: i64,
    pub height: i64,
    pub total_view: i64,
    pub total_bookmarks: i64,
    pub ratio: f64,
    pub create_date: String,
    pub author: String,
    pub author_account: String,
    pub author_id: i64,
    pub web_url: String,
    pub tags: Vec<String>,
    pub bookmarked: bool,
    pub restrict: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub seq: u64,
    pub gen: i32,
    pub source: String,
    pub lite: Vec<Lite>,
    pub full: Vec<Full>,
    pub focus: i32,
    pub loaded_pages: Vec<i32>,
    pub exhausted: bool,
    pub raw: i32,
    pub filtered_out: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct Filter {
    pub min_bookmark_rate: f64,
    pub min_bookmarks: i64,
    pub max_pages: i32,
}

impl Default for Filter {
    fn default() -> Self {
        Filter { min_bookmark_rate: 0.10, min_bookmarks: 0, max_pages: 3 }
    }
}

impl Filter {
    pub fn keep(&self, src: &Source, ill: &Illust) -> bool {
        let pages = if ill.page_count <= 0 { 1 } else { ill.page_count };
        if self.max_pages > 0 && pages > self.max_pages {
            return false;
        }
        if src.applies_recommend_filter() {
            if ill.total_bookmarks < self.min_bookmarks
                || ill.recommend_ratio() < self.min_bookmark_rate
            {
                return false;
            }
        }
        true
    }
}

struct State {
    gen: i32,
    slots: BTreeMap<i32, Vec<Lite>>,
    seen: HashSet<i64>,
    urls: HashMap<i64, URLSet>,
    full: HashMap<i64, Full>,
    focus: i32,
    exhausted: bool,
    raw: i32,
    filtered_out: i32,
    seq: u64,
}

impl State {
    fn new(gen: i32) -> Self {
        State {
            gen,
            slots: BTreeMap::new(),
            seen: HashSet::new(),
            urls: HashMap::new(),
            full: HashMap::new(),
            focus: 0,
            exhausted: false,
            raw: 0,
            filtered_out: 0,
            seq: 0,
        }
    }
}

pub struct Store {
    inner: Mutex<HashMap<String, State>>,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

fn to_full(ill: &Illust, page: i32) -> Full {
    Full {
        id: ill.id,
        p: page,
        pages: ill.page_count.max(1),
        title: ill.title.clone(),
        width: ill.width,
        height: ill.height,
        total_view: ill.total_view,
        total_bookmarks: ill.total_bookmarks,
        ratio: ill.recommend_ratio(),
        create_date: ill.create_date.clone(),
        author: ill.user.name.clone(),
        author_account: ill.user.account.clone(),
        author_id: ill.user.id,
        web_url: ill.artwork_url(),
        tags: ill.tags.iter().filter(|t| !t.name.is_empty()).map(|t| t.name.clone()).collect(),
        bookmarked: ill.is_bookmarked,
        restrict: ill.restrict,
    }
}

impl Store {
    pub fn new() -> Self {
        Store { inner: Mutex::new(HashMap::new()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, State>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn reset(&self, key: &str) -> i32 {
        let mut map = self.lock();
        let gen = map.get(key).map(|s| s.gen).unwrap_or(0) + 1;
        map.insert(key.to_string(), State::new(gen));
        gen
    }

    pub fn gen_of(&self, key: &str) -> i32 {
        self.lock().get(key).map(|s| s.gen).unwrap_or(0)
    }

    pub fn append(
        &self,
        src: &Source,
        gen: i32,
        page: i32,
        items: &[Illust],
        exhausted: bool,
        filter: Filter,
    ) -> bool {
        let mut map = self.lock();
        let st = map.entry(src.key.to_string()).or_insert_with(|| State::new(0));
        if gen != st.gen {
            return false;
        }
        let mut added = false;
        for ill in items {
            st.raw += 1;
            if !filter.keep(src, ill) {
                st.filtered_out += 1;
                continue;
            }
            if st.seen.contains(&ill.id) {
                continue;
            }
            st.seen.insert(ill.id);
            st.slots.entry(page).or_default().push(Lite {
                id: ill.id,
                p: page,
                w: ill.width,
                h: ill.height,
                pages: ill.page_count.max(1),
                title: ill.title.clone(),
                author: ill.user.name.clone(),
                author_id: ill.user.id,
                followed: ill.user.is_followed,
            });
            st.urls.insert(ill.id, urls::new_url_set(ill));
            st.full.insert(ill.id, to_full(ill, page));
            added = true;
        }
        if exhausted {
            st.exhausted = true;
        }
        if added || exhausted {
            st.seq += 1;
            return true;
        }
        false
    }

    pub fn set_focus(&self, key: &str, page: i32) {
        let mut map = self.lock();
        let st = map.entry(key.to_string()).or_insert_with(|| State::new(0));
        st.focus = page;
    }

    pub fn count(&self, key: &str) -> usize {
        let map = self.lock();
        map.get(key).map(|st| st.slots.values().map(|v| v.len()).sum()).unwrap_or(0)
    }

    pub fn mark_exhausted(&self, key: &str) {
        let mut map = self.lock();
        let st = map.entry(key.to_string()).or_insert_with(|| State::new(0));
        if !st.exhausted {
            st.exhausted = true;
            st.seq += 1;
        }
    }

    pub fn snapshot(&self, key: &str) -> Snapshot {
        let map = self.lock();
        let Some(st) = map.get(key) else {
            return Snapshot {
                seq: 0,
                gen: 0,
                source: key.to_string(),
                lite: Vec::new(),
                full: Vec::new(),
                focus: 0,
                loaded_pages: Vec::new(),
                exhausted: false,
                raw: 0,
                filtered_out: 0,
            };
        };
        let mut lite: Vec<Lite> = Vec::new();
        let mut loaded: Vec<i32> = Vec::new();
        for (p, items) in st.slots.iter() {
            if items.is_empty() {
                continue;
            }
            loaded.push(*p);
            lite.extend(items.iter().cloned());
        }
        let (lo, hi) = (st.focus - 1, st.focus + 1);
        let mut ids: Vec<i64> = st
            .full
            .values()
            .filter(|f| f.p >= lo && f.p <= hi)
            .map(|f| f.id)
            .collect();
        ids.sort_unstable();
        let full: Vec<Full> = ids.iter().filter_map(|id| st.full.get(id).cloned()).collect();
        Snapshot {
            seq: st.seq,
            gen: st.gen,
            source: key.to_string(),
            lite,
            full,
            focus: st.focus,
            loaded_pages: loaded,
            exhausted: st.exhausted,
            raw: st.raw,
            filtered_out: st.filtered_out,
        }
    }

    pub fn resolve_url_by_id(&self, id: i64, page: i32, tier: Tier) -> Option<String> {
        let map = self.lock();
        for st in map.values() {
            if let Some(set) = st.urls.get(&id) {
                let u = set.resolve(tier, page);
                return if u.is_empty() { None } else { Some(u) };
            }
        }
        None
    }

    pub fn find_by_id(&self, id: i64) -> Option<(String, Full)> {
        let map = self.lock();
        let mut keys: Vec<&String> = map.keys().collect();
        keys.sort();
        for key in keys {
            if let Some(f) = map[key].full.get(&id) {
                return Some((key.clone(), f.clone()));
            }
        }
        None
    }

    pub fn mark_bookmarked(&self, id: i64, v: bool) {
        let mut map = self.lock();
        let mut keys: Vec<String> = map.keys().cloned().collect();
        keys.sort();
        for key in keys {
            if let Some(f) = map.get_mut(&key).and_then(|st| st.full.get_mut(&id)) {
                f.bookmarked = v;
                return;
            }
        }
    }

    pub fn mark_followed(&self, author_id: i64, v: bool) {
        if author_id <= 0 {
            return;
        }
        let mut map = self.lock();
        for st in map.values_mut() {
            for items in st.slots.values_mut() {
                for it in items.iter_mut() {
                    if it.author_id == author_id {
                        it.followed = v;
                    }
                }
            }
        }
    }

    pub fn author_name(&self, author_id: i64) -> Option<String> {
        let map = self.lock();
        for st in map.values() {
            for items in st.slots.values() {
                for it in items {
                    if it.author_id == author_id {
                        return Some(it.author.clone());
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixiv::types::{Illust, User};

    fn illust(id: i64, pages: i32, bookmarks: i64, views: i64) -> Illust {
        Illust {
            id,
            title: "t".into(),
            width: 1000,
            height: 1500,
            page_count: pages,
            total_bookmarks: bookmarks,
            total_view: views,
            user: User { id: 7, name: "a".into(), account: "acc".into(), is_followed: false },
            ..Default::default()
        }
    }

    #[test]
    fn filters() {
        let f = Filter::default();
        let src = source::default_source();
        for pages in [1, 2, 3, 0] {
            assert!(f.keep(src, &illust(1, pages, 0, 0)));
        }
        for pages in [4, 7, 30] {
            assert!(!f.keep(src, &illust(1, pages, 0, 0)));
        }
        let f2 = Filter { min_bookmark_rate: 0.10, min_bookmarks: 100, max_pages: 3 };
        let low = illust(1, 1, 50, 10000);
        assert!(f2.keep(source::by_key("recommended").unwrap(), &low) == false);
        assert!(f2.keep(source::by_key("day").unwrap(), &low) == true);
    }

    #[test]
    fn append_reset_and_snapshot_window() {
        let s = Store::new();
        let src = source::default_source();
        let f = Filter::default();
        assert!(s.append(src, 0, 0, &[illust(1, 1, 0, 0)], false, f));
        assert_eq!(s.reset(src.key), 1);
        assert!(!s.append(src, 0, 0, &[illust(2, 1, 0, 0)], false, f));
        assert!(s.snapshot(src.key).lite.is_empty());

        for page in 0..3 {
            s.append(src, 1, page, &[illust(100 + page as i64, 1, 0, 0)], false, f);
        }
        s.set_focus(src.key, 0);
        let snap = s.snapshot(src.key);
        assert_eq!(snap.lite.len(), 3);
        assert_eq!(snap.full.len(), 2);
        s.set_focus(src.key, 2);
        let snap = s.snapshot(src.key);
        assert_eq!(snap.full.len(), 2);
        assert!(snap.full.iter().all(|x| x.p != 0));
        assert_eq!(s.find_by_id(100).unwrap().1.p, 0);
    }

    #[test]
    fn dedup_and_urls() {
        let s = Store::new();
        let src = source::default_source();
        let f = Filter::default();
        let same = vec![illust(1, 1, 0, 0), illust(2, 1, 0, 0), illust(3, 1, 0, 0)];
        for page in 0..3 {
            s.append(src, 0, page, &same, false, f);
        }
        let snap = s.snapshot(src.key);
        assert_eq!(snap.lite.len(), 3);
        assert!(snap.lite.iter().all(|x| x.p == 0));

        let s = Store::new();
        s.append(src, 0, 0, &[illust(42, 1, 0, 0)], false, f);
        assert_eq!(s.resolve_url_by_id(42, 0, Tier::Large), None); // no image urls in fixture
        assert_eq!(s.resolve_url_by_id(42, 5, Tier::Large), None);
        assert_eq!(s.resolve_url_by_id(999, 0, Tier::Large), None);
    }

    #[test]
    fn filtered_out_counts() {
        let s = Store::new();
        let src = source::default_source();
        let items = vec![illust(1, 1, 0, 0), illust(2, 7, 0, 0), illust(3, 2, 0, 0)];
        s.append(src, 0, 0, &items, false, Filter::default());
        let snap = s.snapshot(src.key);
        assert_eq!(snap.raw, 3);
        assert_eq!(snap.filtered_out, 1);
        assert_eq!(snap.lite.len() as i32, snap.raw - snap.filtered_out);
    }
}
