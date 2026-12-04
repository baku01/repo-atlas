//! Persistent user settings (`settings.json`), written atomically.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::url::{KnownHost, ProviderKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Download in the background and install on the next launch (or on demand).
    #[default]
    Auto,
    /// Only tell the user a new version exists.
    Notify,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentRepo {
    pub url: String,
    pub title: String,
    pub opened_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub code_font_size: f32,
    /// Interface font family; `None` uses the platform's system font.
    pub ui_font_family: Option<String>,
    /// Font family for code, diffs and hashes; `None` uses the platform's monospace font.
    pub code_font_family: Option<String>,
    /// Access tokens keyed by host (`github.com`, `gitlab.example.org`).
    pub tokens: BTreeMap<String, String>,
    /// GitHub Enterprise / self-managed GitLab hosts.
    pub hosts: Vec<KnownHost>,
    pub recent: Vec<RecentRepo>,
    pub favorites: Vec<String>,
    /// Repository URLs that were open when the app last quit.
    pub open_tabs: Vec<String>,
    pub update_mode: UpdateMode,
    pub last_update_check: i64,
    /// Commits fetched per page for the graph.
    pub graph_page_size: u32,
    pub show_tags_in_graph: bool,
    pub side_by_side_diff: bool,
    pub wrap_lines: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeChoice::Dark,
            code_font_size: 13.0,
            ui_font_family: None,
            code_font_family: None,
            tokens: BTreeMap::new(),
            hosts: Vec::new(),
            recent: Vec::new(),
            favorites: Vec::new(),
            open_tabs: Vec::new(),
            update_mode: UpdateMode::Auto,
            last_update_check: 0,
            graph_page_size: 100,
            show_tags_in_graph: true,
            side_by_side_diff: false,
            wrap_lines: false,
        }
    }
}

const MAX_RECENT: usize = 30;

impl Settings {
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    /// Loads settings; a corrupt file is moved to `settings.json.bak` and defaults are used.
    pub fn load() -> Settings {
        let path = Settings::path();
        let Ok(text) = fs::read_to_string(&path) else {
            return Settings::default();
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(settings) => settings,
            Err(error) => {
                log::warn!("settings.json is invalid ({error}); keeping a backup");
                let _ = fs::rename(&path, path.with_extension("json.bak"));
                Settings::default()
            }
        }
    }

    /// Writes via a temporary file + rename so a crash never leaves a half-written file.
    pub fn save(&self) -> std::io::Result<()> {
        let path = Settings::path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // The file may hold access tokens: owner read/write only.
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&temporary, &path)
    }

    /// Token for `host`: stored value first, then well-known environment variables.
    pub fn token_for(&self, host: &str, kind: ProviderKind) -> Option<String> {
        if let Some(token) = self.tokens.get(host).filter(|t| !t.trim().is_empty()) {
            return Some(token.trim().to_string());
        }
        let env_names: &[&str] = match (kind, host) {
            (ProviderKind::GitHub, "github.com") => &["GITHUB_TOKEN", "GH_TOKEN"],
            (ProviderKind::GitLab, "gitlab.com") => &["GITLAB_TOKEN"],
            _ => &[],
        };
        env_names
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .map(|value| value.trim().to_string())
            .find(|value| !value.is_empty())
    }

    pub fn set_token(&mut self, host: &str, token: &str) {
        if token.trim().is_empty() {
            self.tokens.remove(host);
        } else {
            self.tokens
                .insert(host.to_string(), token.trim().to_string());
        }
    }

    pub fn add_recent(&mut self, url: &str, title: &str, now: i64) {
        self.recent.retain(|r| !r.url.eq_ignore_ascii_case(url));
        self.recent.insert(
            0,
            RecentRepo {
                url: url.to_string(),
                title: title.to_string(),
                opened_at: now,
            },
        );
        self.recent.truncate(MAX_RECENT);
    }

    pub fn is_favorite(&self, url: &str) -> bool {
        self.favorites.iter().any(|f| f.eq_ignore_ascii_case(url))
    }

    pub fn toggle_favorite(&mut self, url: &str) {
        if self.is_favorite(url) {
            self.favorites.retain(|f| !f.eq_ignore_ascii_case(url));
        } else {
            self.favorites.push(url.to_string());
        }
    }
}

/// Per-user configuration directory (created lazily by [`Settings::save`]).
pub fn config_dir() -> PathBuf {
    let home = || {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
    };
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/RepoAtlas")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join("AppData/Roaming"))
            .join("RepoAtlas")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".config"))
            .join("repo-atlas")
    }
}

/// Where downloaded updates are staged.
pub fn updates_dir() -> PathBuf {
    config_dir().join("updates")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_survive_partial_json() {
        let settings: Settings =
            serde_json::from_str(r#"{"theme":"light","unknown_field":1}"#).unwrap();
        assert_eq!(settings.theme, ThemeChoice::Light);
        assert_eq!(settings.graph_page_size, 100);
        assert_eq!(settings.update_mode, UpdateMode::Auto);
    }

    #[test]
    fn font_families_default_to_system_and_round_trip() {
        // Files written before font selection existed keep the system fonts.
        let old: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(old.ui_font_family, None);
        assert_eq!(old.code_font_family, None);

        let settings = Settings {
            ui_font_family: Some("Inter".to_string()),
            code_font_family: Some("JetBrains Mono".to_string()),
            ..Settings::default()
        };
        let text = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.ui_font_family.as_deref(), Some("Inter"));
        assert_eq!(back.code_font_family.as_deref(), Some("JetBrains Mono"));
    }

    #[test]
    fn recent_is_deduplicated_and_capped() {
        let mut settings = Settings::default();
        settings.add_recent("https://github.com/a/b", "a/b", 1);
        settings.add_recent("https://GitHub.com/a/b", "a/b", 2);
        assert_eq!(settings.recent.len(), 1);
        assert_eq!(settings.recent[0].opened_at, 2);
        for i in 0..50 {
            settings.add_recent(&format!("https://github.com/x/{i}"), "x", i);
        }
        assert_eq!(settings.recent.len(), MAX_RECENT);
        assert_eq!(settings.recent[0].url, "https://github.com/x/49");
    }

    #[test]
    fn favorites_toggle() {
        let mut settings = Settings::default();
        settings.toggle_favorite("https://github.com/a/b");
        assert!(settings.is_favorite("https://GITHUB.com/a/b"));
        settings.toggle_favorite("https://github.com/a/b");
        assert!(!settings.is_favorite("https://github.com/a/b"));
    }

    #[test]
    fn stored_token_wins() {
        let mut settings = Settings::default();
        settings.set_token("gitlab.example.org", "  secret  ");
        assert_eq!(
            settings.token_for("gitlab.example.org", ProviderKind::GitLab),
            Some("secret".to_string())
        );
        settings.set_token("gitlab.example.org", "");
        assert!(settings.tokens.is_empty());
    }
}
