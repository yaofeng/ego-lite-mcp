//! Desktop notification center: unified, persisted notification history with
//! time-limited toast presentation. Platform-independent so it is unit-tested
//! on every host; GPUI views render these items.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const NOTIFICATIONS_FILE: &str = "desktop-notifications.json";
pub const MAX_NOTIFICATIONS: usize = 100;
pub const MAX_TOASTS: usize = 3;
pub const SUCCESS_TTL_MS: i64 = 4_000;
pub const INFO_TTL_MS: i64 = 4_000;
pub const WARNING_TTL_MS: i64 = 8_000;
pub const ERROR_TTL_MS: i64 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationLevel {
    Success,
    Info,
    Warning,
    Error,
}

impl NotificationLevel {
    pub const ALL: [NotificationLevel; 4] = [
        NotificationLevel::Success,
        NotificationLevel::Info,
        NotificationLevel::Warning,
        NotificationLevel::Error,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            NotificationLevel::Success => "成功",
            NotificationLevel::Info => "信息",
            NotificationLevel::Warning => "警告",
            NotificationLevel::Error => "错误",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            NotificationLevel::Success => "success",
            NotificationLevel::Info => "info",
            NotificationLevel::Warning => "warning",
            NotificationLevel::Error => "error",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "success" => Some(NotificationLevel::Success),
            "info" => Some(NotificationLevel::Info),
            "warning" => Some(NotificationLevel::Warning),
            "error" => Some(NotificationLevel::Error),
            _ => None,
        }
    }

    /// Auto-dismiss TTL in milliseconds (None = sticky until resolved).
    pub fn ttl_ms(&self) -> Option<i64> {
        match self {
            NotificationLevel::Success => Some(SUCCESS_TTL_MS),
            NotificationLevel::Info => Some(INFO_TTL_MS),
            NotificationLevel::Warning => Some(WARNING_TTL_MS),
            NotificationLevel::Error => Some(ERROR_TTL_MS),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationItem {
    pub id: u64,
    pub level: NotificationLevel,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub sticky: bool,
}

impl NotificationItem {
    pub fn expires_at_ms(&self) -> Option<i64> {
        if self.sticky {
            return None;
        }
        self.level
            .ttl_ms()
            .map(|ttl| self.created_at_ms.saturating_add(ttl))
    }

    /// A toast is shown until it is manually dismissed, resolved (sticky), or
    /// its TTL elapses. Sticky notifications stay until resolved.
    pub fn is_active_toast(&self, now_ms: i64) -> bool {
        if self.dismissed {
            return false;
        }
        match self.expires_at_ms() {
            Some(expires) => now_ms < expires,
            None => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotificationCenter {
    /// Newest first, capped at MAX_NOTIFICATIONS.
    pub items: Vec<NotificationItem>,
    pub next_id: u64,
    #[serde(skip)]
    pub revision: u64,
}

impl NotificationCenter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        level: NotificationLevel,
        source: &str,
        body: &str,
        now_ms: i64,
    ) -> u64 {
        self.push_inner(level, source, body, now_ms, false)
    }

    pub fn push_sticky(
        &mut self,
        level: NotificationLevel,
        source: &str,
        body: &str,
        now_ms: i64,
    ) -> u64 {
        self.push_inner(level, source, body, now_ms, true)
    }

    fn push_inner(
        &mut self,
        level: NotificationLevel,
        source: &str,
        body: &str,
        now_ms: i64,
        sticky: bool,
    ) -> u64 {
        let id = if self.next_id == 0 { 1 } else { self.next_id };
        self.next_id = id.saturating_add(1);
        self.items.insert(
            0,
            NotificationItem {
                id,
                level,
                source: source.to_string(),
                body: body.to_string(),
                created_at_ms: now_ms,
                read: false,
                dismissed: false,
                sticky,
            },
        );
        if self.items.len() > MAX_NOTIFICATIONS {
            self.items.truncate(MAX_NOTIFICATIONS);
        }
        self.revision = self.revision.wrapping_add(1);
        id
    }

    pub fn toasts(&self, now_ms: i64) -> Vec<&NotificationItem> {
        self.items
            .iter()
            .filter(|item| item.is_active_toast(now_ms))
            .take(MAX_TOASTS)
            .collect()
    }

    pub fn unread_count(&self) -> usize {
        self.items.iter().filter(|item| !item.read).count()
    }

    pub fn dismiss(&mut self, id: u64) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            if !item.dismissed || !item.read {
                item.dismissed = true;
                item.read = true;
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    pub fn mark_read(&mut self, id: u64) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            if !item.read {
                item.read = true;
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    pub fn mark_all_read(&mut self) {
        let mut changed = false;
        for item in &mut self.items {
            if !item.read {
                item.read = true;
                changed = true;
            }
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn clear(&mut self) {
        if !self.items.is_empty() {
            self.items.clear();
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn resolve_sticky(&mut self, source: &str) {
        let mut changed = false;
        for item in &mut self.items {
            if item.sticky && item.source == source && !item.dismissed {
                item.dismissed = true;
                item.read = true;
                changed = true;
            }
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn filtered(&self, level: Option<NotificationLevel>) -> Vec<&NotificationItem> {
        self.items
            .iter()
            .filter(|item| level.map_or(true, |want| item.level == want))
            .collect()
    }

    /// Load persisted history. Missing, unreadable or corrupt files fall back
    /// to an empty history without failing startup.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut loaded: Self = serde_json::from_str(&text).unwrap_or_default();
        if loaded.items.len() > MAX_NOTIFICATIONS {
            loaded.items.truncate(MAX_NOTIFICATIONS);
        }
        let max_seen = loaded.items.iter().map(|item| item.id).max().unwrap_or(0);
        if loaded.next_id <= max_seen {
            loaded.next_id = max_seen.saturating_add(1);
        }
        // Sticky "in progress" items belong to the previous run; keep them in
        // history without surfacing them as active toasts.
        for item in &mut loaded.items {
            if item.sticky {
                item.sticky = false;
                item.dismissed = true;
            }
        }
        loaded.revision = 0;
        loaded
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

/// Same directory as `desktop-ui.json` (honours `EGOMCP_DATA_DIR`).
pub fn default_path() -> PathBuf {
    crate::ui_prefs::default_path().with_file_name(NOTIFICATIONS_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "egomcp-notifications-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.join(NOTIFICATIONS_FILE)
    }

    #[test]
    fn level_labels_and_ttls() {
        assert_eq!(NotificationLevel::Success.label(), "成功");
        assert_eq!(NotificationLevel::Info.label(), "信息");
        assert_eq!(NotificationLevel::Warning.label(), "警告");
        assert_eq!(NotificationLevel::Error.label(), "错误");
        for level in NotificationLevel::ALL {
            assert_eq!(NotificationLevel::parse(level.id()), Some(level));
        }
        assert_eq!(NotificationLevel::Success.ttl_ms(), Some(4_000));
        assert_eq!(NotificationLevel::Info.ttl_ms(), Some(4_000));
        assert_eq!(NotificationLevel::Warning.ttl_ms(), Some(8_000));
        assert_eq!(NotificationLevel::Error.ttl_ms(), Some(8_000));
        assert_eq!(NotificationLevel::parse("nope"), None);
    }

    #[test]
    fn push_retains_latest_100_newest_first() {
        let mut center = NotificationCenter::new();
        for i in 0..105 {
            center.push(NotificationLevel::Info, "测试", &format!("msg-{i}"), i as i64);
        }
        assert_eq!(center.items.len(), MAX_NOTIFICATIONS);
        assert_eq!(center.items.first().unwrap().id, 105);
        assert_eq!(center.items.first().unwrap().body, "msg-104");
        assert_eq!(center.items.last().unwrap().id, 6);
        assert_eq!(center.next_id, 106);
        assert_eq!(center.unread_count(), 100);
    }

    #[test]
    fn toasts_ttl_and_max_three() {
        let mut center = NotificationCenter::new();
        center.push(NotificationLevel::Success, "a", "success", 1_000);
        center.push(NotificationLevel::Info, "b", "info", 1_100);
        center.push(NotificationLevel::Warning, "c", "warning", 1_200);
        center.push(NotificationLevel::Error, "d", "error", 1_300);

        // Four active messages, but at most three toasts (newest first).
        let toasts = center.toasts(1_500);
        assert_eq!(toasts.len(), MAX_TOASTS);
        assert_eq!(toasts[0].body, "error");
        assert_eq!(toasts[1].body, "warning");
        assert_eq!(toasts[2].body, "info");

        // Success (4s) and Info (4s) expire by 5.2s; Warning/Error (8s) remain.
        let toasts = center.toasts(5_200);
        assert_eq!(toasts.len(), 2);
        assert_eq!(toasts[0].body, "error");
        assert_eq!(toasts[1].body, "warning");

        // All expired at 9.3s, but history is preserved.
        assert!(center.toasts(9_300).is_empty());
        assert_eq!(center.items.len(), 4);
    }

    #[test]
    fn sticky_notifications_wait_for_resolution() {
        let mut center = NotificationCenter::new();
        let id = center.push_sticky(NotificationLevel::Info, "服务", "sidecar 正在重新启动…", 1_000);
        assert_eq!(center.toasts(1_000_000).len(), 1);
        assert_eq!(center.toasts(1_000_000)[0].id, id);
        center.resolve_sticky("服务");
        assert!(center.toasts(1_000_001).is_empty());
        assert_eq!(center.items[0].id, id);
        assert!(center.items[0].dismissed);
        assert_eq!(center.unread_count(), 0);
    }

    #[test]
    fn dismiss_read_clear_and_filter() {
        let mut center = NotificationCenter::new();
        let a = center.push(NotificationLevel::Info, "s", "a", 1_000);
        let b = center.push(NotificationLevel::Error, "s", "b", 1_100);
        let c = center.push(NotificationLevel::Warning, "s", "c", 1_200);
        assert_eq!(center.unread_count(), 3);
        center.dismiss(a);
        assert_eq!(center.unread_count(), 2);
        assert!(center.toasts(1_300).iter().all(|item| item.id != a));
        center.mark_read(b);
        assert_eq!(center.unread_count(), 1);
        assert_eq!(center.filtered(Some(NotificationLevel::Error)).len(), 1);
        assert_eq!(center.filtered(Some(NotificationLevel::Error))[0].id, b);
        assert_eq!(center.filtered(None).len(), 3);
        center.mark_all_read();
        assert_eq!(center.unread_count(), 0);
        // Reading a notification does not dismiss its toast; a is dismissed,
        // b and c are still active (newest first).
        let toasts = center.toasts(1_300);
        assert_eq!(toasts.len(), 2);
        assert_eq!(toasts[0].id, c);
        assert_eq!(toasts[1].id, b);
        center.clear();
        assert!(center.items.is_empty());
        assert_eq!(center.unread_count(), 0);
    }

    #[test]
    fn save_load_roundtrip_and_corrupt_fallback() {
        let path = temp_path("roundtrip");
        assert_eq!(NotificationCenter::load(&path), NotificationCenter::default());
        let mut center = NotificationCenter::new();
        center.push(NotificationLevel::Success, "监听与设置", "已保存", 1_000);
        center.push(NotificationLevel::Error, "活动历史", "加载失败", 1_200);
        center.mark_read(1);
        center.save(&path).expect("save");
        let loaded = NotificationCenter::load(&path);
        assert_eq!(loaded.items, center.items);
        assert_eq!(loaded.next_id, center.next_id);
        // Old persisted notifications are history only, not toasts.
        assert!(loaded.toasts(100_000).is_empty());
        // New pushes continue the id sequence.
        let mut loaded = loaded;
        assert_eq!(loaded.push(NotificationLevel::Info, "s", "new", 100_000), 3);
        // Corrupt file falls back to empty history.
        fs::write(&path, "{not json").unwrap();
        assert!(NotificationCenter::load(&path).items.is_empty());
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
    #[test]
    fn sticky_items_loaded_from_disk_are_history_only() {
        let path = temp_path("sticky-reload");
        let mut center = NotificationCenter::new();
        center.push_sticky(NotificationLevel::Info, "服务", "sidecar 正在重新启动…", 1_000);
        center.save(&path).expect("save");
        let loaded = NotificationCenter::load(&path);
        assert_eq!(loaded.items.len(), 1);
        assert!(loaded.toasts(2_000).is_empty(), "restored sticky must not pop up");
        assert!(loaded.items[0].dismissed);
        assert!(!loaded.items[0].sticky);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

}