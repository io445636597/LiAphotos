use serde::Serialize;
use std::collections::BTreeMap;

pub const FETCH_STEP: i32 = 30;
pub const SUB_FETCH: i32 = 4;
pub const PAGE_SIZE: i32 = FETCH_STEP * SUB_FETCH;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Ranking,
    Recommended,
    Following,
    Artist,
    Bookmarks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Sfw,
    R18,
    Other,
}

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub key: &'static str,
    pub label: &'static str,
    pub group: Group,
    pub kind: Kind,
    #[serde(skip)]
    pub max_pages: i32,
}

#[derive(Debug, Clone, Default)]
pub struct IDs {
    pub artist: String,
    pub self_id: String,
}

pub const ALL: [Source; 9] = [
    Source { key: "day", label: "每日", group: Group::Sfw, kind: Kind::Ranking, max_pages: 10 },
    Source { key: "week", label: "每周", group: Group::Sfw, kind: Kind::Ranking, max_pages: 10 },
    Source { key: "month", label: "每月", group: Group::Sfw, kind: Kind::Ranking, max_pages: 10 },
    Source { key: "day_r18", label: "每日R18", group: Group::R18, kind: Kind::Ranking, max_pages: 10 },
    Source { key: "week_r18", label: "每周R18", group: Group::R18, kind: Kind::Ranking, max_pages: 10 },
    Source { key: "recommended", label: "推荐", group: Group::Other, kind: Kind::Recommended, max_pages: 10 },
    Source { key: "following", label: "关注", group: Group::Other, kind: Kind::Following, max_pages: 10 },
    Source { key: "bookmarks", label: "收藏", group: Group::Other, kind: Kind::Bookmarks, max_pages: 10 },
    Source { key: "artist", label: "画师", group: Group::Other, kind: Kind::Artist, max_pages: 10 },
];

pub fn by_key(key: &str) -> Option<&'static Source> {
    ALL.iter().find(|s| s.key == key)
}

pub fn default_source() -> &'static Source {
    &ALL[0]
}

impl Source {
    /// Returns (path, sorted query params). None when required account IDs are missing.
    pub fn request(&self, offset: i32, ids: &IDs) -> Option<(String, Vec<(String, String)>)> {
        let mut params: BTreeMap<&str, String> = BTreeMap::new();
        params.insert("offset", offset.to_string());
        match self.kind {
            Kind::Ranking => {
                params.insert("mode", self.key.to_string());
                params.insert("filter", "for_ios".to_string());
                Some(("/v1/illust/ranking".to_string(), params.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
            }
            Kind::Recommended => {
                params.insert("content_type", "illust".to_string());
                params.insert("filter", "for_ios".to_string());
                Some(("/v1/illust/recommended".to_string(), params.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
            }
            Kind::Following => {
                params.insert("restrict", "public".to_string());
                Some(("/v2/illust/follow".to_string(), params.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
            }
            Kind::Bookmarks => {
                if ids.self_id.is_empty() {
                    return None;
                }
                params.remove("offset");
                params.insert("user_id", ids.self_id.clone());
                params.insert("restrict", "public".to_string());
                params.insert("filter", "for_ios".to_string());
                Some(("/v1/user/bookmarks/illust".to_string(), params.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
            }
            Kind::Artist => {
                if ids.artist.is_empty() {
                    return None;
                }
                params.insert("user_id", ids.artist.clone());
                params.insert("filter", "for_ios".to_string());
                Some(("/v1/user/illusts".to_string(), params.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
            }
        }
    }

    pub fn cursor_based(&self) -> bool {
        self.kind == Kind::Bookmarks
    }

    pub fn applies_recommend_filter(&self) -> bool {
        self.kind == Kind::Recommended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        let day = by_key("day").unwrap();
        let (path, params) = day.request(30, &IDs::default()).unwrap();
        assert_eq!(path, "/v1/illust/ranking");
        assert!(params.contains(&("mode".to_string(), "day".to_string())));
        assert!(params.contains(&("filter".to_string(), "for_ios".to_string())));
        assert!(params.contains(&("offset".to_string(), "30".to_string())));
        let bm = by_key("bookmarks").unwrap();
        assert!(bm.request(0, &IDs::default()).is_none());
        let (path, params) = bm.request(0, &IDs { self_id: "42".into(), artist: String::new() }).unwrap();
        assert_eq!(path, "/v1/user/bookmarks/illust");
        assert!(!params.iter().any(|(k, _)| k == "offset"));
        assert!(params.contains(&("user_id".to_string(), "42".to_string())));
        let artist = by_key("artist").unwrap();
        assert!(artist.request(0, &IDs::default()).is_none());
        let (path, params) = artist.request(0, &IDs { artist: "9".into(), self_id: String::new() }).unwrap();
        assert_eq!(path, "/v1/user/illusts");
        assert!(params.contains(&("user_id".to_string(), "9".to_string())));
        assert!(bm.cursor_based());
        assert!(by_key("recommended").unwrap().applies_recommend_filter());
    }
}
