use std::sync::Arc;

use gpui_kit::Image;
use photohub_core::gallery::{ImageBasic, TagItem};
use photohub_core::pixiv::PixivEvent;
use photohub_core::PixivService;

pub enum UiMsg {
    GalleryBoot(Result<Arc<photohub_core::Gallery>, String>),
    SetupDone(Result<Arc<photohub_core::Gallery>, String>),
    GalleryList {
        reset: bool,
        epoch: u64,
        result: Result<(Vec<ImageBasic>, usize), String>,
    },
    GalleryTags(Vec<TagItem>),
    GallerySyncDone(Result<(), String>),
    ImageLoaded {
        key: String,
        image: Arc<Image>,
        w: u32,
        h: u32,
    },
    ImageFailed {
        key: String,
    },
    FoldersPicked(Result<Option<String>, String>),
    CopyDone {
        result: Result<photohub_core::clipboard::CopyResult, String>,
        elapsed_ms: u128,
    },
    PixivStarted(Result<Arc<PixivService>, String>),
    PixivEvent(PixivEvent),
    LoginDone(Result<(Arc<PixivService>, String), String>),
    BookmarkDone {
        illust_id: i64,
        bookmarked: bool,
        result: Result<(), String>,
    },
    FollowDone {
        user_id: i64,
        name: String,
        following: bool,
        result: Result<(), String>,
    },
    FollowingDone {
        more: bool,
        result: Result<photohub_core::pixiv::follow::ListResult, String>,
    },
    CaptureToggleDone {
        enable: bool,
        result: Result<(), String>,
    },
    TagsSaved {
        image_id: i64,
        result: Result<Vec<photohub_core::gallery::TagRef>, String>,
    },
}
