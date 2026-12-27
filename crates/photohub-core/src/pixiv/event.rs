use serde::Serialize;
use std::sync::Arc;

use super::store::Snapshot;

#[derive(Debug, Clone, Serialize)]
pub struct ImportProgress {
    pub job_id: String,
    pub illust_id: i64,
    pub title: String,
    pub state: String,
    pub done: i32,
    pub total: i32,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BookmarkState {
    pub illust_id: i64,
    pub bookmarked: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FollowState {
    pub user_id: i64,
    pub following: bool,
}

#[derive(Debug, Clone)]
pub enum PixivEvent {
    Batch { snapshot: Snapshot },
    Throttle { retry_in_ms: i64 },
    FetchError { source: String, page: i32, error: String },
    Import { import: ImportProgress },
    Bookmark { illust_id: i64, bookmarked: bool },
    BookmarkUnavailable { message: String },
    Follow { user_id: i64, following: bool },
    FollowUnavailable { message: String },
}

pub type EventSink = Arc<dyn Fn(PixivEvent) + Send + Sync>;
