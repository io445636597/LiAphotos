use serde::{Deserialize, Deserializer, Serialize};

fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

fn null_string<'de, D>(d: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImageURLs {
    #[serde(default, deserialize_with = "null_string")]
    pub square_medium: String,
    #[serde(default, deserialize_with = "null_string")]
    pub medium: String,
    #[serde(default, deserialize_with = "null_string")]
    pub large: String,
    #[serde(default, deserialize_with = "null_string")]
    pub original: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tag {
    #[serde(default, deserialize_with = "null_string")]
    pub name: String,
    #[serde(default, deserialize_with = "null_string")]
    pub translated_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct User {
    #[serde(default)]
    pub id: i64,
    #[serde(default, deserialize_with = "null_string")]
    pub name: String,
    #[serde(default, deserialize_with = "null_string")]
    pub account: String,
    #[serde(default)]
    pub is_followed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserPreview {
    #[serde(default)]
    pub user: User,
    #[serde(default)]
    pub is_accept_request: bool,
}

#[derive(Debug, Clone, Default)]
pub struct UserPreviewResult {
    pub previews: Vec<UserPreview>,
    pub next_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetaSinglePage {
    #[serde(default, deserialize_with = "null_string")]
    pub original_image_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetaPage {
    #[serde(default)]
    pub image_urls: ImageURLs,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Illust {
    #[serde(default)]
    pub id: i64,
    #[serde(default, deserialize_with = "null_string")]
    pub title: String,
    #[serde(default)]
    pub image_urls: ImageURLs,
    #[serde(default)]
    pub restrict: i32,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
    #[serde(default)]
    pub page_count: i32,
    #[serde(default, deserialize_with = "null_string")]
    pub create_date: String,
    #[serde(default)]
    pub user: User,
    #[serde(default, deserialize_with = "null_default")]
    pub tags: Vec<Tag>,
    #[serde(default)]
    pub total_view: i64,
    #[serde(default)]
    pub total_bookmarks: i64,
    #[serde(default)]
    pub is_bookmarked: bool,
    #[serde(default, deserialize_with = "null_default")]
    pub meta_single_page: Option<MetaSinglePage>,
    #[serde(default, deserialize_with = "null_default")]
    pub meta_pages: Vec<MetaPage>,
}

impl Illust {
    pub fn recommend_ratio(&self) -> f64 {
        if self.total_view <= 0 {
            0.0
        } else {
            self.total_bookmarks as f64 / self.total_view as f64
        }
    }
    pub fn artwork_url(&self) -> String {
        format!("https://www.pixiv.net/artworks/{}", self.id)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ListResult {
    pub illusts: Vec<Illust>,
    pub next_url: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn illust_with_nulls_deserializes() {
        let json = r#"{"id": 149750971, "title": "t", "image_urls": {"medium": "M", "large": "L"}, "page_count": 3, "width": 1400, "height": 975, "restrict": 1, "total_view": 100, "total_bookmarks": 20, "is_bookmarked": true, "create_date": "2026-09-17T15:23:56+09:00", "user": {"id": 7, "name": "a", "account": "acc", "is_followed": true}, "tags": [{"name": "x", "translated_name": null}], "meta_single_page": null, "meta_pages": [{"image_urls": {"medium": "M0", "large": "L0", "original": "O0"}}]}"#;
        let ill: Illust = serde_json::from_str(json).unwrap();
        assert_eq!(ill.id, 149750971);
        assert_eq!(ill.user.account, "acc");
        assert!(ill.user.is_followed);
        assert_eq!(ill.meta_pages.len(), 1);
        assert_eq!(ill.meta_pages[0].image_urls.original, "O0");
        assert!(ill.meta_single_page.is_none());
        assert!((ill.recommend_ratio() - 0.2).abs() < 1e-9);
    }
}
