use serde::{Deserialize, Serialize};
use std::path::PathBuf;

fn default_tier() -> String {
    "large".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub library_root: Option<String>,
    #[serde(default = "default_tier")]
    pub tier: String,
    #[serde(default)]
    pub artist_id: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { library_root: None, tier: default_tier(), artist_id: String::new() }
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join("PhotoHub");
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn load() -> Settings {
    let path = settings_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

pub fn save(s: &Settings) -> Result<(), String> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("settings.json");
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

/// Library root from the PHOTOHUB_LIBRARY environment variable, falling back to the saved setting.
pub fn library_from_env_or_settings(settings: &Settings) -> Option<String> {
    if let Ok(v) = std::env::var("PHOTOHUB_LIBRARY") {
        let v = v.trim().trim_matches('"').trim().to_string();
        if !v.is_empty() {
            return Some(v);
        }
    }
    settings
        .library_root
        .as_ref()
        .map(|s| s.trim().trim_matches('"').trim().to_string())
        .filter(|s| !s.is_empty())
}
