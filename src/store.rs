//! Ustawienia, ulubione i sesja w %APPDATA%\IgorBrowser.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub suspend_secs: u64,
    pub discard_min: u64, // 0 = nigdy
    pub game_mode: bool,
    pub block_ads: bool,
    pub restore: bool,
    pub dark: bool,
    pub auto_update: bool,
    pub animations: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { suspend_secs: 30, discard_min: 10, game_mode: true, block_ads: true, restore: true, dark: false, auto_update: true, animations: true }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Page {
    pub url: String,
    pub title: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Session {
    pub tabs: Vec<Page>,
    pub active: usize,
}

pub fn dir(var: &str) -> PathBuf {
    let base = std::env::var_os(var).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("IgorBrowser");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn load<T: DeserializeOwned + Default>(name: &str) -> T {
    std::fs::read(dir("APPDATA").join(name))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Zapis przez plik tymczasowy, żeby crash nie zostawił połówki.
pub fn save<T: Serialize>(name: &str, value: &T) {
    let path = dir("APPDATA").join(name);
    let tmp = path.with_extension("tmp");
    if let Ok(b) = serde_json::to_vec(value) {
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}
