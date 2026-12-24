use std::{collections::HashMap, fs, path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result};
use gpui::{App, Global};
use serde::{Deserialize, Serialize};

use crate::theme::Flavor;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    /// 壁紙に近い味を選ぶ
    #[default]
    Auto,
    #[serde(untagged)]
    Fixed(Flavor),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub mode: Mode,
    pub flavor: Choice,
    pub font: String,
    pub icon_theme: Option<String>,
    pub terminal: Option<String>,
    pub lock_command: Option<String>,
    pub wallpaper: WallpaperConfig,
    pub dock: DockConfig,
    pub notifications: NotificationConfig,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WallpaperConfig {
    pub directory: String,
    /// 0で自動切り替えなし
    pub interval_minutes: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DockConfig {
    pub autohide: bool,
    pub pinned: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotificationConfig {
    pub timeout_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            flavor: Choice::Auto,
            font: "LINE Seed JP".into(),
            icon_theme: None,
            terminal: None,
            lock_command: None,
            wallpaper: WallpaperConfig::default(),
            dock: DockConfig::default(),
            notifications: NotificationConfig::default(),
        }
    }
}

impl Default for WallpaperConfig {
    fn default() -> Self {
        Self {
            directory: "~/Pictures/Wallpapers".into(),
            interval_minutes: 0,
        }
    }
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self { timeout_seconds: 6 }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = xdg_dir("XDG_CONFIG_HOME", ".config").join("config.toml");
        match fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("invalid config: {}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| path.display().to_string()),
        }
    }
}

pub struct Settings(pub Arc<Config>);

impl Global for Settings {}

pub fn config(cx: &App) -> Arc<Config> {
    cx.global::<Settings>().0.clone()
}

/// 実行中に変わる設定。変更のたびに保存する
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Store {
    pub pinned: Option<Vec<String>>,
    pub wallpaper: Option<PathBuf>,
    pub flavor: Option<Choice>,
    pub do_not_disturb: bool,
    pub launches: HashMap<String, u32>,
}

impl Global for Store {}

impl Store {
    fn path() -> PathBuf {
        xdg_dir("XDG_STATE_HOME", ".local/state").join("state.json")
    }

    pub fn load() -> Self {
        let Ok(text) = fs::read_to_string(Self::path()) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            log::warn!("ignoring broken state file: {error}");
            Self::default()
        })
    }

    pub fn update(cx: &mut App, change: impl FnOnce(&mut Self)) {
        change(cx.global_mut::<Self>());
        if let Err(error) = cx.global::<Self>().save() {
            log::error!("failed to save state: {error:#}");
        }
    }

    fn save(&self) -> Result<()> {
        let path = Self::path();
        fs::create_dir_all(path.parent().context("no state directory")?)?;
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temporary, path)?;
        Ok(())
    }
}

pub fn pinned(cx: &App) -> Vec<String> {
    cx.global::<Store>()
        .pinned
        .clone()
        .unwrap_or_else(|| config(cx).dock.pinned.clone())
}

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| "/".into())
}

pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => path.into(),
    }
}

pub fn xdg_dir(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
        .join("baka-ui")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_is_valid() {
        toml::from_str::<Config>(include_str!("../config.example.toml")).unwrap();
    }
}
