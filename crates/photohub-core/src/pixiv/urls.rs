use serde::{Deserialize, Serialize};

use super::types::Illust;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Medium,
    Large,
    Main,
    Orig,
}

impl Tier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Tier::Medium => "medium",
            Tier::Large => "large",
            Tier::Main => "main",
            Tier::Orig => "orig",
        }
    }
}

pub fn parse_tier(s: &str) -> Tier {
    match s {
        "medium" => Tier::Medium,
        "large" => Tier::Large,
        "main" => Tier::Main,
        "orig" => Tier::Orig,
        _ => Tier::Large,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PageURLs {
    #[serde(default)]
    pub medium: String,
    #[serde(default)]
    pub large: String,
    #[serde(default)]
    pub orig: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct URLSet {
    #[serde(default)]
    pub pages: Vec<PageURLs>,
}

impl URLSet {
    pub fn resolve(&self, tier: Tier, page: i32) -> String {
        if page < 0 || page as usize >= self.pages.len() {
            return String::new();
        }
        let p = &self.pages[page as usize];
        match tier {
            Tier::Medium => p.medium.clone(),
            Tier::Large => p.large.clone(),
            Tier::Main => strip_resize_prefix(&p.large),
            Tier::Orig => p.orig.clone(),
        }
    }
}

pub fn new_url_set(ill: &Illust) -> URLSet {
    if !ill.meta_pages.is_empty() {
        let pages = ill
            .meta_pages
            .iter()
            .map(|mp| {
                let iu = &mp.image_urls;
                let orig = if iu.original.is_empty() {
                    derive_original_url(&iu.large)
                } else {
                    iu.original.clone()
                };
                PageURLs { medium: iu.medium.clone(), large: iu.large.clone(), orig }
            })
            .collect();
        return URLSet { pages };
    }
    let mut orig = ill
        .meta_single_page
        .as_ref()
        .map(|m| m.original_image_url.clone())
        .unwrap_or_default();
    if orig.is_empty() {
        orig = derive_original_url(&ill.image_urls.large);
    }
    URLSet {
        pages: vec![PageURLs {
            medium: ill.image_urls.medium.clone(),
            large: ill.image_urls.large.clone(),
            orig,
        }],
    }
}

pub fn strip_resize_prefix(u: &str) -> String {
    match u.find("/img-master/") {
        Some(i) => format!("https://i.pximg.net{}", &u[i..]),
        None => u.to_string(),
    }
}

pub fn derive_original_url(large_url: &str) -> String {
    let Some(idx) = large_url.rfind("/img-master/") else {
        return large_url.to_string();
    };
    let after = large_url[idx..].replacen("/img-master/", "/img-original/", 1);
    let after = after.replacen("_master1200", "", 1);
    format!("https://i.pximg.net{after}")
}

pub fn page_title(title: &str, page: i32) -> String {
    if page <= 0 {
        title.to_string()
    } else {
        format!("{title}_{page}")
    }
}

pub fn level_from_restrict(restrict: i32) -> i32 {
    if restrict == 0 { 1 } else { -1 }
}

pub const IMAGE_REFERER: &str = "https://www.pixiv.net/";
pub const IMAGE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixiv::types::{ImageURLs, MetaPage, MetaSinglePage};

    const SAMPLE_MEDIUM: &str = "https://i.pximg.net/c/540x540_70/img-master/img/2026/09/17/15/23/56/149750971_p0_master1200.jpg";
    const SAMPLE_LARGE: &str = "https://i.pximg.net/c/600x1200_90_webp/img-master/img/2026/09/17/15/23/56/149750971_p0_master1200.jpg";
    const SAMPLE_MASTER: &str = "https://i.pximg.net/img-master/img/2026/09/17/15/23/56/149750971_p0_master1200.jpg";
    const SAMPLE_ORIG: &str = "https://i.pximg.net/img-original/img/2026/09/17/15/23/56/149750971_p0.jpg";

    #[test]
    fn strip_and_derive() {
        assert_eq!(strip_resize_prefix(SAMPLE_MEDIUM), SAMPLE_MASTER);
        assert_eq!(strip_resize_prefix(SAMPLE_ORIG), SAMPLE_ORIG);
        assert_eq!(derive_original_url(SAMPLE_LARGE), SAMPLE_ORIG);
        assert_eq!(derive_original_url("https://example.com/x.jpg"), "https://example.com/x.jpg");
    }

    #[test]
    fn url_sets() {
        let single = Illust {
            id: 149749387,
            image_urls: ImageURLs { medium: SAMPLE_MEDIUM.into(), large: SAMPLE_LARGE.into(), ..Default::default() },
            meta_single_page: Some(MetaSinglePage { original_image_url: SAMPLE_ORIG.into() }),
            ..Default::default()
        };
        let set = new_url_set(&single);
        assert_eq!(set.pages.len(), 1);
        assert_eq!(set.resolve(Tier::Medium, 0), SAMPLE_MEDIUM);
        assert_eq!(set.resolve(Tier::Large, 0), SAMPLE_LARGE);
        assert_eq!(set.resolve(Tier::Main, 0), SAMPLE_MASTER);
        assert_eq!(set.resolve(Tier::Orig, 0), SAMPLE_ORIG);
        assert_eq!(set.resolve(Tier::Large, -1), "");
        assert_eq!(set.resolve(Tier::Large, 1), "");
        assert_eq!(URLSet::default().resolve(Tier::Large, 0), "");

        let cdn = |scale: &str, n: i32| format!("https://i.pximg.net/c/{scale}/img-master/img/2026/09/17/15/23/56/149750971_p{n}");
        let orig = |n: i32| format!("https://i.pximg.net/img-original/img/2026/09/17/15/23/56/149750971_p{n}.jpg");
        let multi = Illust {
            id: 149750971,
            page_count: 3,
            image_urls: ImageURLs { medium: SAMPLE_MEDIUM.into(), large: SAMPLE_LARGE.into(), ..Default::default() },
            meta_single_page: Some(MetaSinglePage::default()),
            meta_pages: vec![
                MetaPage { image_urls: ImageURLs { medium: format!("{}_master1200.jpg", cdn("540x540_70", 0)), large: format!("{}_master1200.jpg", cdn("600x1200_90_webp", 0)), original: orig(0), ..Default::default() } },
                MetaPage { image_urls: ImageURLs { medium: format!("{}_master1200.jpg", cdn("540x540_70", 1)), large: format!("{}_master1200.jpg", cdn("600x1200_90_webp", 1)), original: orig(1), ..Default::default() } },
                MetaPage { image_urls: ImageURLs { medium: format!("{}_master1200.jpg", cdn("540x540_70", 2)), large: format!("{}_master1200.jpg", cdn("600x1200_90_webp", 2)), ..Default::default() } },
            ],
            ..Default::default()
        };
        let set = new_url_set(&multi);
        assert_eq!(set.pages.len(), 3);
        assert_ne!(set.resolve(Tier::Large, 0), set.resolve(Tier::Large, 1));
        assert_eq!(set.resolve(Tier::Orig, 2), orig(2));
    }

    #[test]
    fn misc_helpers() {
        assert_eq!(parse_tier("medium"), Tier::Medium);
        assert_eq!(parse_tier("huge"), Tier::Large);
        assert_eq!(page_title("少女与猫", 0), "少女与猫");
        assert_eq!(page_title("少女与猫", 3), "少女与猫_3");
        assert_eq!(page_title("t", -1), "t");
        assert_eq!(level_from_restrict(0), 1);
        assert_eq!(level_from_restrict(2), -1);
    }
}
