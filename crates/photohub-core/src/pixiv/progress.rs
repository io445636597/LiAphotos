use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::settings;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub page: i32,
    #[serde(default)]
    pub scroll: f64,
    #[serde(default)]
    pub page_top: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artist_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub by_source: BTreeMap<String, Entry>,
    #[serde(default)]
    pub updated_at: String,
}

pub struct ProgressStore {
    state: Mutex<State>,
}

fn progress_path() -> PathBuf {
    settings::config_dir().join("pixiv-progress.json")
}

impl Default for ProgressStore {
    fn default() -> Self {
        Self::new_loaded()
    }
}

impl ProgressStore {
    pub fn new_loaded() -> Self {
        let state = std::fs::read_to_string(progress_path())
            .ok()
            .and_then(|t| serde_json::from_str::<State>(&t).ok())
            .unwrap_or_default();
        ProgressStore { state: Mutex::new(state) }
    }

    pub fn get(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set(&self, source: &str, mut e: Entry) -> State {
        if source.is_empty() {
            return self.get();
        }
        if e.page < 0 {
            e.page = 0;
        }
        if e.scroll < 0.0 {
            e.scroll = 0.0;
        }
        if e.page_top < 0.0 {
            e.page_top = 0.0;
        }
        let snapshot = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.source = source.to_string();
            st.by_source.insert(source.to_string(), e);
            st.updated_at = chrono::Utc::now().to_rfc3339();
            st.clone()
        };
        let _ = self.persist(&snapshot);
        snapshot
    }

    fn persist(&self, st: &State) -> Result<(), String> {
        let path = progress_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(st).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    }
}
