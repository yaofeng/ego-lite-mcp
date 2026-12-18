//! API Key management state model (Task 17).
//!
//! Advanced capabilities default to off, each switch carries a risk
//! explanation, and enabling any capability requires an explicit risk
//! acknowledgement (`advanced_ack`). Issued secrets are displayed once and
//! cleared from the model afterwards.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct AdvancedCaps {
    pub page_script: bool,
    pub cdp: bool,
    pub file_upload: bool,
    pub file_download: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdvancedCap {
    PageScript,
    CDP,
    FileUpload,
    FileDownload,
}

pub struct AdvancedCapInfo {
    pub cap: AdvancedCap,
    pub key: &'static str,
    pub title: &'static str,
    pub risk: &'static str,
}

pub const ADVANCED_CAPS: [AdvancedCapInfo; 4] = [
    AdvancedCapInfo {
        cap: AdvancedCap::PageScript,
        key: "page_script",
        title: "页面脚本 page_evaluate",
        risk: "允许在页面上下文执行任意 JavaScript，可读取或修改页面数据。",
    },
    AdvancedCapInfo {
        cap: AdvancedCap::CDP,
        key: "cdp",
        title: "浏览器调试 CDP",
        risk: "允许调用白名单内的浏览器调试协议方法，可读取页面结构与运行状态。",
    },
    AdvancedCapInfo {
        cap: AdvancedCap::FileUpload,
        key: "file_upload",
        title: "文件上传 file_upload",
        risk: "允许把上传根目录内的本机文件交给页面文件输入控件。",
    },
    AdvancedCapInfo {
        cap: AdvancedCap::FileDownload,
        key: "file_download",
        title: "文件下载 file_download",
        risk: "允许触发浏览器下载并将下载内容交付到配置的下载根目录。",
    },
];

impl AdvancedCaps {
    pub fn any(&self) -> bool {
        self.page_script || self.cdp || self.file_upload || self.file_download
    }

    pub fn get(&self, cap: AdvancedCap) -> bool {
        match cap {
            AdvancedCap::PageScript => self.page_script,
            AdvancedCap::CDP => self.cdp,
            AdvancedCap::FileUpload => self.file_upload,
            AdvancedCap::FileDownload => self.file_download,
        }
    }

    pub fn set(&mut self, cap: AdvancedCap, enabled: bool) {
        match cap {
            AdvancedCap::PageScript => self.page_script = enabled,
            AdvancedCap::CDP => self.cdp = enabled,
            AdvancedCap::FileUpload => self.file_upload = enabled,
            AdvancedCap::FileDownload => self.file_download = enabled,
        }
    }

    /// True when `self` enables a capability that was off in `previous`.
    pub fn enables_new_over(&self, previous: &AdvancedCaps) -> bool {
        (self.page_script && !previous.page_script)
            || (self.cdp && !previous.cdp)
            || (self.file_upload && !previous.file_upload)
            || (self.file_download && !previous.file_download)
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        for info in ADVANCED_CAPS {
            if self.get(info.cap) {
                parts.push(info.key);
            }
        }
        if parts.is_empty() {
            "高级能力：全部关闭".to_string()
        } else {
            format!("高级能力：{}", parts.join(", "))
        }
    }
}

pub fn standard_scopes() -> Vec<String> {
    ["session", "read", "action", "batch", "handoff"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub fn parse_list_text(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == '\n' || c == ';')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct KeyRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub advanced: AdvancedCaps,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl KeyRecord {
    pub fn status_label(&self) -> &'static str {
        if self.revoked {
            "已撤销"
        } else if self.disabled {
            "已禁用"
        } else {
            "启用"
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct ProfileInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyWizard {
    pub name: String,
    pub profile: String,
    pub scopes: Vec<String>,
    pub advanced: AdvancedCaps,
    pub advanced_ack: bool,
    pub allowed_domains: String,
}

impl Default for KeyWizard {
    fn default() -> Self {
        Self {
            name: String::new(),
            profile: "Default".into(),
            scopes: standard_scopes(),
            advanced: AdvancedCaps::default(),
            advanced_ack: false,
            allowed_domains: String::new(),
        }
    }
}

impl KeyWizard {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("invalid_params: Key 名称不能为空".into());
        }
        if self.profile.trim().is_empty() {
            return Err("invalid_profile: Profile 不能为空".into());
        }
        if self.scopes.is_empty() {
            return Err("invalid_scope: 至少选择一个 scope".into());
        }
        if self.advanced.any() && !self.advanced_ack {
            return Err(
                "advanced_ack_required: 开启任一高级能力前必须勾选风险确认".into(),
            );
        }
        Ok(())
    }

    pub fn create_params(&self) -> Result<Value, String> {
        self.validate()?;
        Ok(json!({
            "name": self.name.trim(),
            "profile": self.profile.trim(),
            "scopes": self.scopes,
            "advanced": self.advanced,
            "allowed_domains": parse_list_text(&self.allowed_domains),
            "advanced_ack": self.advanced.any() && self.advanced_ack,
        }))
    }
}

/// Editable permissions for an existing key (selected from the list).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEditState {
    pub key_id: Option<String>,
    pub profile: String,
    pub advanced: AdvancedCaps,
    pub advanced_ack: bool,
    pub allowed_domains: String,
}

impl Default for KeyEditState {
    fn default() -> Self {
        Self {
            key_id: None,
            profile: "Default".into(),
            advanced: AdvancedCaps::default(),
            advanced_ack: false,
            allowed_domains: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OneTimeSecret {
    pub key_id: String,
    pub key_name: String,
    pub token: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeysState {
    pub keys: Vec<KeyRecord>,
    pub profiles: Vec<ProfileInfo>,
    pub wizard: KeyWizard,
    pub show_wizard: bool,
    pub selected_id: Option<String>,
    pub edit: KeyEditState,
    pub one_time_secret: Option<OneTimeSecret>,
    pub last_result: Option<String>,
    pub error: Option<String>,
}

impl Default for KeysState {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            profiles: Vec::new(),
            wizard: KeyWizard::default(),
            show_wizard: false,
            selected_id: None,
            edit: KeyEditState::default(),
            one_time_secret: None,
            last_result: None,
            error: None,
        }
    }
}

impl KeysState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn upsert(&mut self, key: KeyRecord) {
        if let Some(existing) = self.keys.iter_mut().find(|k| k.id == key.id) {
            *existing = key;
        } else {
            self.keys.push(key);
        }
    }

    pub fn selected_key(&self) -> Option<&KeyRecord> {
        self.selected_id
            .as_ref()
            .and_then(|id| self.keys.iter().find(|k| &k.id == id))
    }

    pub fn select(&mut self, id: &str) {
        self.selected_id = Some(id.to_string());
        if let Some(key) = self.keys.iter().find(|k| k.id == id) {
            self.edit = KeyEditState {
                key_id: Some(key.id.clone()),
                profile: key.profile.clone(),
                advanced: key.advanced,
                advanced_ack: false,
                allowed_domains: key.allowed_domains.join(", "),
            };
        }
    }

    pub fn apply_list_result(&mut self, value: &Value) -> Result<(), String> {
        let arr = value
            .get("keys")
            .and_then(Value::as_array)
            .ok_or_else(|| "keys.list response missing keys".to_string())?;
        let mut keys = Vec::with_capacity(arr.len());
        for item in arr {
            let key: KeyRecord =
                serde_json::from_value(item.clone()).map_err(|e| format!("invalid key: {e}"))?;
            keys.push(key);
        }
        self.keys = keys;
        if let Some(sel) = self.selected_id.clone() {
            if self.keys.iter().any(|k| k.id == sel) {
                let previous_edit = self.edit.clone();
                self.select(&sel);
                self.edit.advanced_ack = previous_edit.advanced_ack;
            } else {
                self.selected_id = None;
            }
        }
        self.error = None;
        Ok(())
    }

    pub fn apply_profiles_result(&mut self, value: &Value) -> Result<(), String> {
        let arr = value
            .get("profiles")
            .and_then(Value::as_array)
            .ok_or_else(|| "profiles.list response missing profiles".to_string())?;
        let mut profiles = Vec::with_capacity(arr.len());
        for item in arr {
            profiles.push(
                serde_json::from_value::<ProfileInfo>(item.clone())
                    .map_err(|e| format!("invalid profile: {e}"))?,
            );
        }
        self.profiles = profiles;
        Ok(())
    }

    fn apply_secret_result(&mut self, value: &Value, title: &str) -> Result<(), String> {
        let key_value = value
            .get("key")
            .ok_or_else(|| "response missing key".to_string())?;
        let key: KeyRecord = serde_json::from_value(key_value.clone())
            .map_err(|e| format!("invalid key in response: {e}"))?;
        let token = value
            .get("token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| "response missing one-time token".to_string())?
            .to_string();
        let key_name = key.name.clone();
        let key_id = key.id.clone();
        self.upsert(key);
        self.one_time_secret = Some(OneTimeSecret {
            key_id: key_id.clone(),
            key_name: key_name.clone(),
            token,
            title: title.to_string(),
        });
        self.error = None;
        self.last_result = Some(format!("{title}：{key_name}（{key_id}）"));
        Ok(())
    }

    pub fn apply_create_result(&mut self, value: &Value) -> Result<(), String> {
        self.apply_secret_result(value, "已创建 Key")?;
        self.show_wizard = false;
        self.wizard = KeyWizard::default();
        if let Some(id) = self.one_time_secret.as_ref().map(|s| s.key_id.clone()) {
            self.select(&id);
        }
        Ok(())
    }

    pub fn apply_rotate_result(&mut self, value: &Value) -> Result<(), String> {
        self.apply_secret_result(value, "已轮换 Key")
    }

    pub fn apply_update_result(&mut self, value: &Value) -> Result<(), String> {
        let key_value = value
            .get("key")
            .ok_or_else(|| "keys.update response missing key".to_string())?;
        let key: KeyRecord = serde_json::from_value(key_value.clone())
            .map_err(|e| format!("invalid key in response: {e}"))?;
        let label = format!("已更新 Key：{}（{}）", key.name, key.id);
        let id = key.id.clone();
        self.upsert(key);
        if self.selected_id.as_deref() == Some(id.as_str()) {
            let ack = self.edit.advanced_ack;
            self.select(&id);
            self.edit.advanced_ack = ack;
        }
        self.error = None;
        self.last_result = Some(label);
        Ok(())
    }

    pub fn apply_revoke_result(&mut self, value: &Value) -> Result<(), String> {
        let key_value = value
            .get("key")
            .ok_or_else(|| "keys.revoke response missing key".to_string())?;
        let key: KeyRecord = serde_json::from_value(key_value.clone())
            .map_err(|e| format!("invalid key in response: {e}"))?;
        let label = format!("已撤销 Key：{}（{}）", key.name, key.id);
        self.upsert(key);
        self.error = None;
        self.last_result = Some(label);
        Ok(())
    }

    /// Current one-time secret for display. Only available until cleared.
    pub fn secret_display(&self) -> Option<&str> {
        self.one_time_secret.as_ref().map(|s| s.token.as_str())
    }

    pub fn secret_title(&self) -> Option<&str> {
        self.one_time_secret.as_ref().map(|s| s.title.as_str())
    }

    /// Take the secret for copying and clear it from the model immediately.
    pub fn copy_secret_and_clear(&mut self) -> Option<String> {
        let secret = self.one_time_secret.take()?;
        self.last_result = Some(format!(
            "已复制 {} 的 secret 并清除显示（仅显示一次）",
            secret.key_name
        ));
        Some(secret.token)
    }

    pub fn clear_secret(&mut self) {
        if let Some(secret) = self.one_time_secret.take() {
            self.last_result = Some(format!("已关闭 {} 的一次性 secret 显示", secret.key_name));
        }
    }

    pub fn set_advanced(&mut self, cap: AdvancedCap, enabled: bool) {
        self.wizard.advanced.set(cap, enabled);
        if !self.wizard.advanced.any() {
            self.wizard.advanced_ack = false;
        }
    }

    pub fn set_edit_advanced(&mut self, cap: AdvancedCap, enabled: bool) {
        self.edit.advanced.set(cap, enabled);
        if !self.edit.advanced.any() {
            self.edit.advanced_ack = false;
        }
    }

    pub fn build_create_params(&self) -> Result<Value, String> {
        self.wizard.create_params()
    }

    pub fn build_update_params(&self) -> Result<Value, String> {
        let key_id = self
            .edit
            .key_id
            .clone()
            .ok_or_else(|| "invalid_params: 请先选择一个 Key".to_string())?;
        let original = self
            .keys
            .iter()
            .find(|k| k.id == key_id)
            .ok_or_else(|| "key_not_found: 选中的 Key 不存在".to_string())?;
        if self.edit.profile.trim().is_empty() {
            return Err("invalid_profile: Profile 不能为空".into());
        }
        let enabling = self.edit.advanced.enables_new_over(&original.advanced);
        if enabling && !self.edit.advanced_ack {
            return Err(
                "advanced_ack_required: 开启任一高级能力前必须勾选风险确认".into(),
            );
        }
        Ok(json!({
            "id": key_id,
            "profile": self.edit.profile.trim(),
            "advanced": self.edit.advanced,
            "allowed_domains": parse_list_text(&self.edit.allowed_domains),
            "advanced_ack": self.edit.advanced_ack,
        }))
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.last_result = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_json(id: &str, name: &str) -> Value {
        json!({
            "id": id, "name": name, "profile": "Default",
            "scopes": ["session", "read", "action", "batch", "handoff"],
            "advanced": {"page_script": false, "cdp": false, "file_upload": false, "file_download": false},
            "allowed_domains": [], "disabled": false, "revoked": false,
            "created_at": "2026-12-18T00:00:00Z", "updated_at": "2026-12-18T00:00:00Z"
        })
    }

    #[test]
    fn test_secret_visible_once_then_cleared() {
        let mut state = KeysState::new();
        let token = "egomcp_secret_one_time_abc123";
        state
            .apply_create_result(&json!({
                "key": key_json("k1", "desktop-key"),
                "token": token
            }))
            .expect("apply create");
        assert_eq!(state.secret_display(), Some(token));
        assert_eq!(state.last_result.as_deref(), Some("已创建 Key：desktop-key（k1）"));

        // Copying returns the token and clears it immediately.
        assert_eq!(state.copy_secret_and_clear().as_deref(), Some(token));
        assert_eq!(state.secret_display(), None);
        assert_eq!(state.copy_secret_and_clear(), None);

        // Refreshing the key list must never re-populate the secret.
        state
            .apply_list_result(&json!({"keys": [key_json("k1", "desktop-key")]}))
            .expect("list");
        assert_eq!(state.secret_display(), None);
        assert!(!format!("{state:?}").contains(token));

        // Rotate shows a new one-time secret; dismissing clears it.
        state
            .apply_rotate_result(&json!({
                "key": key_json("k1", "desktop-key"),
                "token": "egomcp_rotated_secret_xyz"
            }))
            .expect("rotate");
        assert_eq!(state.secret_display(), Some("egomcp_rotated_secret_xyz"));
        state.clear_secret();
        assert_eq!(state.secret_display(), None);
        assert!(!format!("{state:?}").contains("egomcp_rotated_secret_xyz"));
    }

    #[test]
    fn test_advanced_switches_default_off_and_ack_required() {
        let wizard = KeyWizard::default();
        assert!(!wizard.advanced.any(), "all four advanced switches default off");
        assert!(!wizard.advanced.page_script);
        assert!(!wizard.advanced.cdp);
        assert!(!wizard.advanced.file_upload);
        assert!(!wizard.advanced.file_download);
        assert!(!wizard.advanced_ack, "risk acknowledgement defaults unchecked");

        let mut state = KeysState::new();
        state.wizard.name = "wizard-key".into();
        // With advanced off, creation needs no ack.
        let params = state.build_create_params().expect("core key params");
        assert_eq!(params["advanced_ack"], false);
        assert_eq!(params["advanced"]["cdp"], false);

        // Turning on any advanced capability requires explicit risk ack.
        state.set_advanced(AdvancedCap::CDP, true);
        let err = state.build_create_params().expect_err("ack required");
        assert!(err.contains("advanced_ack_required"), "err = {err}");
        state.wizard.advanced_ack = true;
        let params = state.build_create_params().expect("with ack");
        assert_eq!(params["advanced"]["cdp"], true);
        assert_eq!(params["advanced_ack"], true);

        // Disabling all resets ack requirement.
        state.set_advanced(AdvancedCap::CDP, false);
        assert!(!state.wizard.advanced_ack);

        // Editing an existing key: enabling a new capability requires ack too.
        state
            .apply_list_result(&json!({"keys": [key_json("k1", "one")]}))
            .unwrap();
        state.select("k1");
        state.set_edit_advanced(AdvancedCap::PageScript, true);
        let err = state.build_update_params().expect_err("edit ack required");
        assert!(err.contains("advanced_ack_required"));
        state.edit.advanced_ack = true;
        let params = state.build_update_params().expect("edit with ack");
        assert_eq!(params["id"], "k1");
        assert_eq!(params["advanced"]["page_script"], true);
        assert_eq!(params["advanced_ack"], true);
        // Disabling an advanced cap that was already enabled does not need ack.
        let mut key = key_json("k2", "two");
        key["advanced"]["page_script"] = json!(true);
        state.apply_list_result(&json!({"keys": [key_json("k1", "one"), key]})).unwrap();
        state.select("k2");
        assert!(state.edit.advanced.page_script);
        state.set_edit_advanced(AdvancedCap::PageScript, false);
        let params = state.build_update_params().expect("disabling needs no ack");
        assert_eq!(params["advanced"]["page_script"], false);
    }
}