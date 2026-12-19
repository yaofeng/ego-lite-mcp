//! Desktop UI preference persistence (`desktop-ui.json`), independent from the
//! sidecar's settings and IPC. Only `{"theme":"system|light|dark"}` is stored.
//! Missing or corrupt files fall back to `System`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::ThemePreference;

pub const UI_PREFS_FILE: &str = "desktop-ui.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPrefs {
    #[serde(default)]
    pub theme: ThemePreference,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
        }
    }
}

impl UiPrefs {
    /// Load preferences; missing, unreadable or corrupt files return defaults
    /// (System) without failing startup.
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<UiPrefs>(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Atomic save: write a sibling temp file then rename over the target.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let data = serde_json::to_vec_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        fs::write(&tmp, data)?;
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(())
    }
}

/// Default preference file location:
/// 1. `EGOMCP_DATA_DIR/desktop-ui.json` when set;
/// 2. macOS `~/Library/Application Support/EgoLiteMCP/desktop-ui.json`;
/// 3. Windows `%LOCALAPPDATA%\EgoLiteMCP\desktop-ui.json`;
/// 4. fallback `~/.config/EgoLiteMCP/desktop-ui.json` (dev/Linux).
pub fn default_path() -> PathBuf {
    if let Ok(dir) = std::env::var("EGOMCP_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir).join(UI_PREFS_FILE);
        }
    }
    default_path_inner()
}

#[cfg(target_os = "macos")]
fn default_path_inner() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("EgoLiteMCP")
        .join(UI_PREFS_FILE)
}

#[cfg(target_os = "windows")]
fn default_path_inner() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("EgoLiteMCP").join(UI_PREFS_FILE);
        }
    }
    std::env::temp_dir().join("EgoLiteMCP").join(UI_PREFS_FILE)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn default_path_inner() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("EgoLiteMCP").join(UI_PREFS_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemePreference;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "egomcp-ui-prefs-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ui_prefs_roundtrip_and_corrupt_defaults_to_system() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(UI_PREFS_FILE);
        // Missing file -> System.
        assert_eq!(UiPrefs::load(&path).theme, ThemePreference::System);
        for pref in [ThemePreference::Light, ThemePreference::Dark, ThemePreference::System] {
            let prefs = UiPrefs { theme: pref };
            prefs.save(&path).expect("save");
            let raw = fs::read_to_string(&path).unwrap();
            assert!(raw.contains("\"theme\""), "raw={raw}");
            assert!(raw.contains(pref.as_str()), "raw={raw}");
            assert_eq!(UiPrefs::load(&path), prefs);
        }
        // Corrupt / invalid enum / missing key -> System.
        fs::write(&path, "{not json").unwrap();
        assert_eq!(UiPrefs::load(&path).theme, ThemePreference::System);
        fs::write(&path, "{\"theme\":\"blue\"}").unwrap();
        assert_eq!(UiPrefs::load(&path).theme, ThemePreference::System);
        fs::write(&path, "{}").unwrap();
        assert_eq!(UiPrefs::load(&path).theme, ThemePreference::System);
        // Save creates missing parent directories.
        let nested = dir.join("a/b").join(UI_PREFS_FILE);
        UiPrefs { theme: ThemePreference::Dark }.save(&nested).unwrap();
        assert_eq!(UiPrefs::load(&nested).theme, ThemePreference::Dark);
        let _ = fs::remove_dir_all(&dir);
    }
}
