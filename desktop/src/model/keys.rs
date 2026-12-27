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
    pub frp_credentials: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdvancedCap {
    PageScript,
    CDP,
    FileUpload,
    FileDownload,
    FrpCredentials,
}

pub struct AdvancedCapInfo {
    pub cap: AdvancedCap,
    pub key: &'static str,
    pub title: &'static str,
    pub risk: &'static str,
}

pub const ADVANCED_CAPS: [AdvancedCapInfo; 5] = [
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
        risk: "允许调用白名单内的浏览器调试协议方法，可读取页面结构与运行状态；可修改当前标签页的 User-Agent、请求头/Client Hints、触摸能力，并模拟设备视口、屏幕尺寸与方向。",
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
    AdvancedCapInfo {
        cap: AdvancedCap::FrpCredentials,
        key: "frp_credentials",
        title: "内网穿透凭据 frp_credentials",
        risk: "允许通过 frp_access_info 读取 frps 接入 Token 并生成完整 frpc 配置；仅授予需要配置内网穿透客户端的调用方。",
    },
];

impl AdvancedCaps {
    pub fn any(&self) -> bool {
        self.page_script
            || self.cdp
            || self.file_upload
            || self.file_download
            || self.frp_credentials
    }

    pub fn get(&self, cap: AdvancedCap) -> bool {
        match cap {
            AdvancedCap::PageScript => self.page_script,
            AdvancedCap::CDP => self.cdp,
            AdvancedCap::FileUpload => self.file_upload,
            AdvancedCap::FileDownload => self.file_download,
            AdvancedCap::FrpCredentials => self.frp_credentials,
        }
    }

    pub fn set(&mut self, cap: AdvancedCap, enabled: bool) {
        match cap {
            AdvancedCap::PageScript => self.page_script = enabled,
            AdvancedCap::CDP => self.cdp = enabled,
            AdvancedCap::FileUpload => self.file_upload = enabled,
            AdvancedCap::FileDownload => self.file_download = enabled,
            AdvancedCap::FrpCredentials => self.frp_credentials = enabled,
        }
    }

    /// True when `self` enables a capability that was off in `previous`.
    pub fn enables_new_over(&self, previous: &AdvancedCaps) -> bool {
        (self.page_script && !previous.page_script)
            || (self.cdp && !previous.cdp)
            || (self.file_upload && !previous.file_upload)
            || (self.file_download && !previous.file_download)
            || (self.frp_credentials && !previous.frp_credentials)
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

pub const PROFILE_AMBIGUOUS_HINT: &str = "请选择带 ID 的 Profile";
pub const PROFILE_LOADING_TEXT: &str = "正在加载 Profile…";
pub const PROFILE_EMPTY_TEXT: &str = "暂无可用 Profile";
pub const PROFILE_NO_MATCH_TEXT: &str = "未找到匹配的 Profile";
pub const PROFILE_LOAD_FAILED_TEXT: &str = "Profile 列表加载失败";
pub const PROFILE_UNSUPPORTED_TEXT: &str =
    "当前 ego-lite 不支持创建 Profile。请升级到 0.6.4.22 或更高版本，或先在 ego-lite 中手动创建后刷新列表。";
pub const PROFILE_CREATED_KEY_FAILED_TEXT: &str =
    "Profile 已创建，但 Key 保存失败，请重试当前操作。";
pub const PROFILE_DIALOG_TITLE_CREATE: &str = "新建 Profile";
pub const PROFILE_DIALOG_TITLE_FAILED: &str = "无法创建 Profile";
pub const PROFILE_DIALOG_CONFIRM_HINT: &str =
    "将创建一个空的本地 Profile，不导入其他浏览器数据。创建后会继续当前的 Key 创建/保存。";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileField {
    Create,
    Edit,
}

impl ProfileField {
    pub fn key(self) -> &'static str {
        match self {
            ProfileField::Create => "create",
            ProfileField::Edit => "edit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProfileLoadState {
    #[default]
    Idle,
    Loading,
    Loaded,
    Failed(String),
}

impl ProfileLoadState {
    pub fn id(&self) -> &'static str {
        match self {
            ProfileLoadState::Idle => "idle",
            ProfileLoadState::Loading => "loading",
            ProfileLoadState::Loaded => "loaded",
            ProfileLoadState::Failed(_) => "failed",
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            ProfileLoadState::Failed(reason) => Some(reason.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileMatch {
    Empty,
    Resolved { id: String, display: String },
    Ambiguous,
    NotFound,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileOption {
    pub profile: ProfileInfo,
    pub duplicate_name: bool,
    pub display_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySubmitAction {
    CreateKey,
    UpdateKey { key_id: String },
}

impl KeySubmitAction {
    pub fn kind(&self) -> &'static str {
        match self {
            KeySubmitAction::CreateKey => "create",
            KeySubmitAction::UpdateKey { .. } => "update",
        }
    }

    pub fn key_id(&self) -> Option<&str> {
        match self {
            KeySubmitAction::CreateKey => None,
            KeySubmitAction::UpdateKey { key_id } => Some(key_id.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileCreateDialogState {
    Confirm,
    Creating,
    Failed(String),
    Unsupported,
}

impl ProfileCreateDialogState {
    pub fn id(&self) -> &'static str {
        match self {
            ProfileCreateDialogState::Confirm => "confirm",
            ProfileCreateDialogState::Creating => "creating",
            ProfileCreateDialogState::Failed(_) => "failed",
            ProfileCreateDialogState::Unsupported => "unsupported",
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            ProfileCreateDialogState::Failed(reason) => Some(reason.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileCreateDialog {
    pub field: ProfileField,
    pub input: String,
    pub action: KeySubmitAction,
    pub state: ProfileCreateDialogState,
}

impl ProfileCreateDialog {
    pub fn confirm_message(&self) -> String {
        format!("Profile “{}” 不存在，是否新建？", self.input)
    }

    pub fn failed_message(&self) -> String {
        format!("Profile “{}” 创建失败，Key 尚未提交。", self.input)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileDropdownState {
    pub field: ProfileField,
    pub active_index: Option<usize>,
    pub hint: Option<String>,
    /// When the field already holds a selected display value, focusing shows
    /// all existing profiles until the user edits the query.
    pub ignore_filter: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileCreatedFlow {
    pub action: KeySubmitAction,
    pub profile_id: String,
    pub profile_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyWizard {
    pub name: String,
    pub profile: String,
    pub profile_id: Option<String>,
    pub profile_touched: bool,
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
            profile_id: None,
            profile_touched: false,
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
    pub profile_id: Option<String>,
    pub advanced: AdvancedCaps,
    pub advanced_ack: bool,
    pub allowed_domains: String,
}

impl Default for KeyEditState {
    fn default() -> Self {
        Self {
            key_id: None,
            profile: "Default".into(),
            profile_id: None,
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
    pub profile_load: ProfileLoadState,
    pub profile_dropdown: Option<ProfileDropdownState>,
    pub profile_dialog: Option<ProfileCreateDialog>,
    pub pending_submit: Option<KeySubmitAction>,
    pub profile_created_flow: Option<ProfileCreatedFlow>,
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
            profile_load: ProfileLoadState::Idle,
            profile_dropdown: None,
            profile_dialog: None,
            pending_submit: None,
            profile_created_flow: None,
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
        if self.profile_dialog.is_some() {
            return;
        }
        if let Some(flow) = self.profile_created_flow.as_ref() {
            let same_key = matches!(&flow.action, KeySubmitAction::UpdateKey { key_id } if key_id == id);
            if !same_key {
                self.profile_created_flow = None;
            }
        }
        self.selected_id = Some(id.to_string());
        if let Some(key) = self.keys.iter().find(|k| k.id == id) {
            self.edit = KeyEditState {
                key_id: Some(key.id.clone()),
                profile: key.profile.clone(),
                profile_id: Some(key.profile.clone()),
                advanced: key.advanced,
                advanced_ack: false,
                allowed_domains: key.allowed_domains.join(", "),
            };
            self.normalize_profile_field(ProfileField::Edit);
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
                let keep_created_selection = self.profile_created_flow.as_ref().is_some_and(|flow| {
                    matches!(&flow.action, KeySubmitAction::UpdateKey { key_id } if key_id == &sel)
                }) && previous_edit.key_id.as_deref() == Some(sel.as_str());
                if !keep_created_selection {
                    self.select(&sel);
                    self.edit.advanced_ack = previous_edit.advanced_ack;
                }
            } else {
                self.selected_id = None;
            }
        }
        if self.profile_created_flow.is_none() {
            self.error = None;
        }
        Ok(())
    }

    pub fn apply_profiles_result(&mut self, value: &Value) -> Result<(), String> {
        let arr = match value.get("profiles").and_then(Value::as_array) {
            Some(arr) => arr,
            None => {
                let msg = "profiles.list response missing profiles".to_string();
                self.profile_load = ProfileLoadState::Failed(msg.clone());
                return Err(msg);
            }
        };
        let mut profiles = Vec::with_capacity(arr.len());
        for item in arr {
            match serde_json::from_value::<ProfileInfo>(item.clone()) {
                Ok(p) => profiles.push(p),
                Err(e) => {
                    let msg = format!("invalid profile: {e}");
                    self.profile_load = ProfileLoadState::Failed(msg.clone());
                    return Err(msg);
                }
            }
        }
        // A just-created profile may not appear in a lagging refresh yet; keep
        // it locally so the selected binding does not regress.
        if let Some(flow) = self.profile_created_flow.clone() {
            if !flow.profile_id.is_empty() && !profiles.iter().any(|p| p.id == flow.profile_id) {
                if let Some(old) = self.profiles.iter().find(|p| p.id == flow.profile_id).cloned() {
                    profiles.push(old);
                }
            }
        }
        self.profiles = profiles;
        self.profile_load = ProfileLoadState::Loaded;
        // Successful list load/retry resolves any prior Profile load error.
        // Background lifecycle feedback is restored separately by AppModel.
        self.error = None;
        self.sync_profile_forms();
        Ok(())
    }

    pub fn set_profile_load_failed(&mut self, message: impl Into<String>) {
        self.profile_load = ProfileLoadState::Failed(message.into());
    }

    pub fn begin_profiles_request(&mut self) {
        if !matches!(self.profile_load, ProfileLoadState::Loaded) {
            self.profile_load = ProfileLoadState::Loading;
        }
    }

    // ---- Profile picker helpers --------------------------------------------

    pub fn profile_text(&self, field: ProfileField) -> &str {
        match field {
            ProfileField::Create => &self.wizard.profile,
            ProfileField::Edit => &self.edit.profile,
        }
    }

    pub fn profile_selected_id(&self, field: ProfileField) -> Option<&str> {
        match field {
            ProfileField::Create => self.wizard.profile_id.as_deref(),
            ProfileField::Edit => self.edit.profile_id.as_deref(),
        }
    }

    fn set_profile_form(&mut self, field: ProfileField, text: String, id: Option<String>) {
        match field {
            ProfileField::Create => {
                self.wizard.profile = text;
                self.wizard.profile_id = id;
            }
            ProfileField::Edit => {
                self.edit.profile = text;
                self.edit.profile_id = id;
            }
        }
    }

    fn set_profile_selected_only(&mut self, field: ProfileField, id: Option<String>) {
        match field {
            ProfileField::Create => self.wizard.profile_id = id,
            ProfileField::Edit => self.edit.profile_id = id,
        }
    }

    pub fn duplicate_name_for(&self, profile: &ProfileInfo) -> bool {
        let name = profile.name.trim().to_lowercase();
        if name.is_empty() {
            return false;
        }
        self.profiles
            .iter()
            .filter(|p| p.name.trim().to_lowercase() == name)
            .count()
            > 1
    }

    pub fn display_label_for(&self, profile: &ProfileInfo) -> String {
        let name = if profile.name.trim().is_empty() {
            profile.id.as_str()
        } else {
            profile.name.trim()
        };
        if self.duplicate_name_for(profile) {
            format!("{name} ({})", profile.id)
        } else {
            name.to_string()
        }
    }

    pub fn sorted_profiles(&self) -> Vec<ProfileOption> {
        let mut out: Vec<ProfileOption> = self
            .profiles
            .iter()
            .map(|p| ProfileOption {
                profile: p.clone(),
                duplicate_name: self.duplicate_name_for(p),
                display_label: self.display_label_for(p),
            })
            .collect();
        out.sort_by(|a, b| {
            b.profile
                .is_default
                .cmp(&a.profile.is_default)
                .then_with(|| a.profile.name.to_lowercase().cmp(&b.profile.name.to_lowercase()))
                .then_with(|| a.profile.id.cmp(&b.profile.id))
        });
        out
    }

    pub fn filtered_profile_options(&self, field: ProfileField) -> Vec<ProfileOption> {
        let query = self.profile_text(field).trim().to_lowercase();
        self.sorted_profiles()
            .into_iter()
            .filter(|o| {
                if query.is_empty() {
                    return true;
                }
                o.profile.name.to_lowercase().contains(&query)
                    || o.profile.id.to_lowercase().contains(&query)
                    || o.display_label.to_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn profile_match(&self, field: ProfileField) -> ProfileMatch {
        match_profile_in(
            &self.profiles,
            self.profile_text(field),
            self.profile_selected_id(field),
        )
    }

    pub fn profile_hint_for(&self, field: ProfileField) -> Option<String> {
        match self.profile_match(field) {
            ProfileMatch::Ambiguous => Some(PROFILE_AMBIGUOUS_HINT.to_string()),
            _ => None,
        }
    }

    fn current_profile_is_value(&self, field: ProfileField) -> bool {
        let text = self.profile_text(field).trim();
        if text.is_empty() {
            return true;
        }
        let Some(id) = self.profile_selected_id(field) else {
            return false;
        };
        let Some(p) = self.profiles.iter().find(|p| p.id == id) else {
            return false;
        };
        text.eq_ignore_ascii_case(&self.display_label_for(p))
            || text.eq_ignore_ascii_case(&p.id)
    }

    pub fn dropdown_profile_options(&self, field: ProfileField) -> Vec<ProfileOption> {
        if matches!(self.profile_dropdown.as_ref(), Some(dd) if dd.field == field && dd.ignore_filter)
        {
            self.sorted_profiles()
        } else {
            self.filtered_profile_options(field)
        }
    }

    pub fn open_profile_dropdown(&mut self, field: ProfileField) -> bool {
        let need_load = matches!(self.profile_load, ProfileLoadState::Idle);
        if need_load {
            self.profile_load = ProfileLoadState::Loading;
        }
        let hint = self.profile_hint_for(field);
        let ignore_filter = self.current_profile_is_value(field);
        self.profile_dropdown = Some(ProfileDropdownState {
            field,
            active_index: None,
            hint,
            ignore_filter,
        });
        need_load
    }

    pub fn ensure_profile_dropdown(&mut self, field: ProfileField) {
        if !matches!(self.profile_dropdown.as_ref(), Some(d) if d.field == field) {
            let hint = self.profile_hint_for(field);
            let ignore_filter = self.current_profile_is_value(field);
            self.profile_dropdown = Some(ProfileDropdownState {
                field,
                active_index: None,
                hint,
                ignore_filter,
            });
        }
    }

    pub fn close_profile_dropdown(&mut self) {
        self.profile_dropdown = None;
    }

    fn refresh_profile_dropdown_hint(&mut self, field: ProfileField) {
        let hint = self.profile_hint_for(field);
        if let Some(dd) = self.profile_dropdown.as_mut() {
            if dd.field == field {
                dd.hint = hint;
                dd.active_index = None;
                dd.ignore_filter = false;
            }
        }
    }

    pub fn on_profile_text_changed(&mut self, field: ProfileField) {
        if field == ProfileField::Create {
            self.wizard.profile_touched = true;
        }
        let selected = match self.profile_match(field) {
            ProfileMatch::Resolved { id, .. } => Some(id),
            _ => None,
        };
        self.set_profile_selected_only(field, selected.clone());
        self.maybe_clear_profile_created_flow(field, selected.as_deref());
        self.refresh_profile_dropdown_hint(field);
    }

    fn maybe_clear_profile_created_flow(&mut self, field: ProfileField, selected_id: Option<&str>) {
        let applies = match (&self.profile_created_flow, field) {
            (Some(flow), ProfileField::Create) => matches!(flow.action, KeySubmitAction::CreateKey),
            (Some(flow), ProfileField::Edit) => matches!(flow.action, KeySubmitAction::UpdateKey { .. }),
            _ => false,
        };
        if applies {
            let flow_id = self
                .profile_created_flow
                .as_ref()
                .map(|f| f.profile_id.clone());
            if flow_id.as_deref() != selected_id {
                self.profile_created_flow = None;
            }
        }
    }

    pub fn adopt_profile_match(&mut self, field: ProfileField) -> bool {
        if let ProfileMatch::Resolved { id, display } = self.profile_match(field) {
            self.set_profile_form(field, display, Some(id));
            true
        } else {
            false
        }
    }

    pub fn select_profile(&mut self, field: ProfileField, id: &str) -> bool {
        let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return false;
        };
        let display = self.display_label_for(&profile);
        let prev_id = self.profile_selected_id(field).map(str::to_string);
        let prev_text = self.profile_text(field).to_string();
        self.set_profile_form(field, display.clone(), Some(profile.id.clone()));
        if field == ProfileField::Create {
            self.wizard.profile_touched = true;
        }
        self.profile_dropdown = None;
        if let Some(flow) = self.profile_created_flow.as_ref() {
            if flow.profile_id != profile.id {
                self.profile_created_flow = None;
            }
        }
        if self
            .error
            .as_deref()
            .is_some_and(|e| e.contains(PROFILE_AMBIGUOUS_HINT))
        {
            self.error = None;
        }
        prev_id.as_deref() != Some(profile.id.as_str()) || prev_text != display
    }

    pub fn handle_profile_dropdown_key(&mut self, field: ProfileField, key: &str) -> bool {
        let Some(dd) = self.profile_dropdown.clone() else {
            return false;
        };
        if dd.field != field {
            return false;
        }
        match key {
            "escape" => {
                self.profile_dropdown = None;
                true
            }
            "down" | "up" => {
                if !matches!(self.profile_load, ProfileLoadState::Loaded) {
                    return true;
                }
                let options = self.dropdown_profile_options(field);
                let next = if options.is_empty() {
                    None
                } else if key == "down" {
                    Some(match dd.active_index {
                        Some(i) if i + 1 < options.len() => i + 1,
                        Some(_) => 0,
                        None => 0,
                    })
                } else {
                    Some(match dd.active_index {
                        Some(0) => options.len() - 1,
                        Some(i) if i < options.len() => i - 1,
                        _ => options.len() - 1,
                    })
                };
                if let Some(d) = self.profile_dropdown.as_mut() {
                    d.active_index = next;
                }
                true
            }
            "enter" => {
                if !matches!(self.profile_load, ProfileLoadState::Loaded) {
                    return true;
                }
                let options = self.dropdown_profile_options(field);
                if let Some(idx) = dd.active_index {
                    if let Some(opt) = options.get(idx) {
                        self.select_profile(field, &opt.profile.id);
                        return true;
                    }
                }
                match self.profile_match(field) {
                    ProfileMatch::Resolved { id, .. } => {
                        let _ = self.select_profile(field, &id);
                    }
                    ProfileMatch::Ambiguous => {
                        if let Some(d) = self.profile_dropdown.as_mut() {
                            d.hint = Some(PROFILE_AMBIGUOUS_HINT.to_string());
                        }
                    }
                    ProfileMatch::Empty | ProfileMatch::NotFound => {}
                }
                true
            }
            _ => false,
        }
    }

    pub fn begin_profile_create(&mut self) -> Option<String> {
        let dialog = self.profile_dialog.as_mut()?;
        if !matches!(
            dialog.state,
            ProfileCreateDialogState::Confirm | ProfileCreateDialogState::Failed(_)
        ) {
            return None;
        }
        let name = dialog.input.trim().to_string();
        if name.is_empty() {
            return None;
        }
        dialog.state = ProfileCreateDialogState::Creating;
        Some(name)
    }

    pub fn fail_profile_create(&mut self, unsupported: bool, reason: String) {
        if let Some(dialog) = self.profile_dialog.as_mut() {
            dialog.state = if unsupported {
                ProfileCreateDialogState::Unsupported
            } else {
                ProfileCreateDialogState::Failed(reason)
            };
        }
    }

    pub fn cancel_profile_create(&mut self) -> bool {
        match self.profile_dialog.as_ref() {
            Some(d) if matches!(d.state, ProfileCreateDialogState::Creating) => false,
            Some(_) => {
                self.profile_dialog = None;
                true
            }
            None => false,
        }
    }

    pub fn apply_profile_create_result(&mut self, value: &Value) -> Result<ProfileCreatedFlow, String> {
        let parsed = parse_created_profile_value(value);
        let (id, name) = match parsed {
            Ok(v) => v,
            Err(err) => {
                self.fail_profile_create(false, err.clone());
                return Err(err);
            }
        };
        let Some(dialog) = self.profile_dialog.clone() else {
            return Err("profile create dialog missing".to_string());
        };
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.id == id) {
            existing.name = name.clone();
        } else {
            self.profiles.push(ProfileInfo {
                id: id.clone(),
                name: name.clone(),
                is_default: false,
            });
        }
        let created_profile = ProfileInfo {
            id: id.clone(),
            name: name.clone(),
            is_default: false,
        };
        let display = self.display_label_for(&created_profile);
        self.set_profile_form(dialog.field, display, Some(id.clone()));
        if dialog.field == ProfileField::Create {
            self.wizard.profile_touched = true;
        }
        self.profile_dialog = None;
        self.profile_dropdown = None;
        self.pending_submit = None;
        self.error = None;
        let flow = ProfileCreatedFlow {
            action: dialog.action,
            profile_id: id,
            profile_name: name,
        };
        self.profile_created_flow = Some(flow.clone());
        Ok(flow)
    }

    pub fn note_key_failure(&self, action: &KeySubmitAction) -> Option<String> {
        let flow = self.profile_created_flow.as_ref()?;
        let matches = match (&flow.action, action) {
            (KeySubmitAction::CreateKey, KeySubmitAction::CreateKey) => true,
            (KeySubmitAction::UpdateKey { key_id: a }, KeySubmitAction::UpdateKey { key_id: b }) => {
                a == b
            }
            _ => false,
        };
        if !matches {
            return None;
        }
        let bound = match &flow.action {
            KeySubmitAction::CreateKey => self.wizard.profile_id.as_deref(),
            KeySubmitAction::UpdateKey { .. } => self.edit.profile_id.as_deref(),
        };
        if bound == Some(flow.profile_id.as_str()) {
            Some(PROFILE_CREATED_KEY_FAILED_TEXT.to_string())
        } else {
            None
        }
    }

    pub fn clear_profile_created_flow(&mut self) {
        self.profile_created_flow = None;
    }

    pub fn on_wizard_hidden(&mut self) {
        if matches!(self.pending_submit, Some(KeySubmitAction::CreateKey)) {
            self.pending_submit = None;
        }
        if matches!(self.profile_dropdown.as_ref(), Some(d) if d.field == ProfileField::Create) {
            self.profile_dropdown = None;
        }
        if matches!(
            self.profile_created_flow.as_ref(),
            Some(flow) if matches!(flow.action, KeySubmitAction::CreateKey)
        ) {
            self.profile_created_flow = None;
        }
    }

    fn sync_profile_forms(&mut self) {
        self.sync_wizard_profile_default();
        self.normalize_profile_field(ProfileField::Create);
        self.normalize_profile_field(ProfileField::Edit);
        if let Some(dd) = self.profile_dropdown.as_ref() {
            let field = dd.field;
            let hint = self.profile_hint_for(field);
            if let Some(d) = self.profile_dropdown.as_mut() {
                d.hint = hint;
                d.active_index = None;
            }
        }
    }

    /// Prefill the runtime is_default profile for an untouched wizard field.
    /// With no runtime default, an untouched legacy "Default" value is cleared
    /// (unless a profile actually matches it) so an empty list validates as
    /// empty input instead of silently creating a Profile named Default.
    fn sync_wizard_profile_default(&mut self) {
        if self.wizard.profile_touched {
            return;
        }
        let text = self.wizard.profile.trim().to_string();
        if let Some(dp) = self.profiles.iter().find(|p| p.is_default).cloned() {
            let is_selected = self.wizard.profile_id.as_deref() == Some(dp.id.as_str());
            if text.is_empty() || text == "Default" || is_selected {
                let display = self.display_label_for(&dp);
                self.wizard.profile = display;
                self.wizard.profile_id = Some(dp.id);
            }
        } else if text == "Default"
            && !self
                .profiles
                .iter()
                .any(|p| p.id.eq_ignore_ascii_case("Default") || p.name.eq_ignore_ascii_case("Default"))
        {
            self.wizard.profile.clear();
            self.wizard.profile_id = None;
        }
    }

    fn apply_runtime_default_wizard(&mut self) {
        if let Some(dp) = self.profiles.iter().find(|p| p.is_default).cloned() {
            let display = self.display_label_for(&dp);
            self.wizard.profile = display;
            self.wizard.profile_id = Some(dp.id);
        } else if self
            .profiles
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case("Default") || p.name.eq_ignore_ascii_case("Default"))
        {
            self.wizard.profile = "Default".into();
            self.wizard.profile_id = None;
        } else {
            self.wizard.profile.clear();
            self.wizard.profile_id = None;
        }
        self.wizard.profile_touched = false;
    }

    fn normalize_profile_field(&mut self, field: ProfileField) {
        let text = self.profile_text(field).trim().to_string();
        if text.is_empty() {
            self.set_profile_selected_only(field, None);
            return;
        }
        match self.profile_match(field) {
            ProfileMatch::Resolved { id, display } => {
                self.set_profile_form(field, display, Some(id));
            }
            ProfileMatch::Ambiguous | ProfileMatch::NotFound | ProfileMatch::Empty => {
                self.set_profile_selected_only(field, None);
            }
        }
    }

    pub fn resolve_profile_for_submit(&self, field: ProfileField) -> Result<String, String> {
        let text = self.profile_text(field).trim();
        if text.is_empty() {
            return Err("invalid_profile: Profile 不能为空".into());
        }
        match self.profile_match(field) {
            ProfileMatch::Resolved { id, .. } => Ok(id),
            ProfileMatch::Ambiguous => {
                Err(format!("invalid_profile: {PROFILE_AMBIGUOUS_HINT}"))
            }
            ProfileMatch::Empty => Err("invalid_profile: Profile 不能为空".into()),
            ProfileMatch::NotFound => {
                if matches!(self.profile_load, ProfileLoadState::Loaded) {
                    Err(format!(
                        "profile_not_found: profile {text:?} is not available in the ego-lite runtime"
                    ))
                } else {
                    Ok(text.to_string())
                }
            }
        }
    }

    pub fn validate_update_base(&self) -> Result<(), String> {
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
        self.profile_created_flow = None;
        self.pending_submit = None;
        self.profile_dialog = None;
        self.show_wizard = false;
        self.wizard = KeyWizard::default();
        self.apply_runtime_default_wizard();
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
        self.profile_created_flow = None;
        self.pending_submit = None;
        self.profile_dialog = None;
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
        self.wizard.validate()?;
        let profile = self.resolve_profile_for_submit(ProfileField::Create)?;
        let mut params = self.wizard.create_params()?;
        params["profile"] = json!(profile);
        Ok(params)
    }

    pub fn build_update_params(&self) -> Result<Value, String> {
        self.validate_update_base()?;
        let key_id = self
            .edit
            .key_id
            .clone()
            .ok_or_else(|| "invalid_params: 请先选择一个 Key".to_string())?;
        let profile = self.resolve_profile_for_submit(ProfileField::Edit)?;
        Ok(json!({
            "id": key_id,
            "profile": profile,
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

fn match_profile_in(
    profiles: &[ProfileInfo],
    text: &str,
    selected_id: Option<&str>,
) -> ProfileMatch {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return ProfileMatch::Empty;
    }
    let lower = trimmed.to_lowercase();
    let duplicate = |p: &ProfileInfo| {
        let name = p.name.trim().to_lowercase();
        !name.is_empty()
            && profiles
                .iter()
                .filter(|o| o.name.trim().to_lowercase() == name)
                .count()
                > 1
    };
    let label = |p: &ProfileInfo| {
        let name = if p.name.trim().is_empty() {
            p.id.as_str()
        } else {
            p.name.trim()
        };
        if duplicate(p) {
            format!("{name} ({})", p.id)
        } else {
            name.to_string()
        }
    };
    // An explicit row selection/ID wins over text collisions with other
    // profiles' IDs or display labels.
    if let Some(sel) = selected_id {
        if let Some(p) = profiles.iter().find(|p| p.id == sel) {
            let lab = label(p);
            if lower == lab.to_lowercase() {
                return ProfileMatch::Resolved {
                    id: p.id.clone(),
                    display: lab,
                };
            }
        }
    }
    let id_matches: Vec<&ProfileInfo> = profiles
        .iter()
        .filter(|p| p.id.to_lowercase() == lower)
        .collect();
    let label_matches: Vec<&ProfileInfo> = profiles
        .iter()
        .filter(|p| label(p).to_lowercase() == lower)
        .collect();
    let name_matches: Vec<&ProfileInfo> = profiles
        .iter()
        .filter(|p| {
            let name = if p.name.trim().is_empty() {
                p.id.as_str()
            } else {
                p.name.trim()
            };
            name.to_lowercase() == lower
        })
        .collect();
    if id_matches.len() > 1 || label_matches.len() > 1 || name_matches.len() > 1 {
        return ProfileMatch::Ambiguous;
    }
    let mut candidate: Option<&ProfileInfo> = None;
    for p in id_matches
        .iter()
        .chain(label_matches.iter())
        .chain(name_matches.iter())
    {
        match candidate {
            None => candidate = Some(p),
            Some(existing) if existing.id == p.id => {}
            Some(_) => return ProfileMatch::Ambiguous,
        }
    }
    match candidate {
        Some(p) => ProfileMatch::Resolved {
            id: p.id.clone(),
            display: label(p),
        },
        None => ProfileMatch::NotFound,
    }
}

fn parse_created_profile_value(value: &Value) -> Result<(String, String), String> {
    let obj = value
        .get("profile")
        .filter(|v| v.is_object())
        .unwrap_or(value);
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if id.is_empty() {
        return Err("profiles.create response missing id".into());
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(id);
    Ok((id.to_string(), name.to_string()))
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
        assert!(!wizard.advanced.frp_credentials);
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

    fn profiles_value() -> Value {
        json!({"profiles": [
            {"id": "p0", "name": "Zeta Default", "is_default": true},
            {"id": "p4", "name": "beta", "is_default": false},
            {"id": "P1", "name": "alpha", "is_default": false},
            {"id": "P3", "name": "Same", "is_default": false},
            {"id": "P2", "name": "Same", "is_default": false}
        ]})
    }

    #[test]
    fn test_profile_sort_filter_disambiguation_and_id_submit() {
        let mut state = KeysState::new();
        state.apply_profiles_result(&profiles_value()).expect("profiles");
        assert_eq!(state.profile_load, ProfileLoadState::Loaded);
        // Runtime default replaces the legacy initial "Default" with its name+ID.
        assert_eq!(state.wizard.profile, "Zeta Default");
        assert_eq!(state.wizard.profile_id.as_deref(), Some("p0"));

        let sorted = state.sorted_profiles();
        let order: Vec<&str> = sorted.iter().map(|o| o.profile.id.as_str()).collect();
        assert_eq!(order, vec!["p0", "P1", "p4", "P2", "P3"], "default, name asc, id asc");
        assert!(sorted[0].profile.is_default);
        let same: Vec<&str> = sorted
            .iter()
            .filter(|o| o.profile.name == "Same")
            .map(|o| o.display_label.as_str())
            .collect();
        assert_eq!(same, vec!["Same (P2)", "Same (P3)"]);
        assert_eq!(sorted[1].display_label, "alpha");
        assert!(!sorted[1].duplicate_name);

        state.wizard.name = "k".into();
        state.wizard.profile = String::new();
        assert_eq!(state.filtered_profile_options(ProfileField::Create).len(), 5);
        state.wizard.profile = "same".into();
        let ids: Vec<String> = state
            .filtered_profile_options(ProfileField::Create)
            .iter()
            .map(|o| o.profile.id.clone())
            .collect();
        assert_eq!(ids, vec!["P2", "P3"], "case-insensitive name filter");
        state.wizard.profile = "p3".into();
        let ids: Vec<String> = state
            .filtered_profile_options(ProfileField::Create)
            .iter()
            .map(|o| o.profile.id.clone())
            .collect();
        assert_eq!(ids, vec!["P3"], "ID filter");
        state.wizard.profile = "ALP".into();
        assert_eq!(state.filtered_profile_options(ProfileField::Create).len(), 1);
        state.wizard.profile = "zzz".into();
        assert!(state.filtered_profile_options(ProfileField::Create).is_empty());

        // Exact ambiguous display name never resolves and blocks submission.
        state.wizard.profile = "Same".into();
        assert_eq!(state.profile_match(ProfileField::Create), ProfileMatch::Ambiguous);
        let err = state.build_create_params().expect_err("ambiguous name");
        assert!(err.contains("请选择带 ID 的 Profile"), "err = {err}");

        // Selecting a duplicate row includes the ID in the selected display value.
        assert!(state.select_profile(ProfileField::Create, "P2"));
        assert_eq!(state.wizard.profile, "Same (P2)");
        assert_eq!(state.wizard.profile_id.as_deref(), Some("P2"));
        let params = state.build_create_params().expect("selected duplicate");
        assert_eq!(params["profile"], "P2");

        // Exact name of a unique profile resolves to its runtime ID.
        state.wizard.profile = "alpha".into();
        let params = state.build_create_params().expect("unique name");
        assert_eq!(params["profile"], "P1");
        // Exact ID resolves too (case-insensitive).
        state.wizard.profile = "p4".into();
        let params = state.build_create_params().expect("id");
        assert_eq!(params["profile"], "p4");

        // Editing a key normalizes the stored ID to the display name and submits the ID.
        state.apply_list_result(&json!({"keys": [key_json("k1", "one")]})).unwrap();
        let mut key = key_json("k2", "two");
        key["profile"] = json!("P3");
        state.apply_list_result(&json!({"keys": [key_json("k1", "one"), key]})).unwrap();
        state.select("k2");
        assert_eq!(state.edit.profile, "Same (P3)");
        assert_eq!(state.edit.profile_id.as_deref(), Some("P3"));
        let params = state.build_update_params().expect("edit duplicate profile");
        assert_eq!(params["profile"], "P3");
    }

    #[test]
    fn test_profile_dropdown_navigation_and_load_state() {
        let mut state = KeysState::new();
        assert_eq!(state.profile_load, ProfileLoadState::Idle);
        // Opening from Idle marks Loading and asks the caller to request profiles.
        assert!(state.open_profile_dropdown(ProfileField::Edit));
        assert_eq!(state.profile_load, ProfileLoadState::Loading);
        assert!(!state.open_profile_dropdown(ProfileField::Create));
        state.apply_profiles_result(&profiles_value()).unwrap();
        assert_eq!(state.profile_load, ProfileLoadState::Loaded);

        state.wizard.profile = "alp".into();
        state.open_profile_dropdown(ProfileField::Create);
        assert!(state.handle_profile_dropdown_key(ProfileField::Create, "down"));
        assert_eq!(state.profile_dropdown.as_ref().unwrap().active_index, Some(0));
        assert!(state.handle_profile_dropdown_key(ProfileField::Create, "enter"));
        assert_eq!(state.wizard.profile, "alpha");
        assert_eq!(state.wizard.profile_id.as_deref(), Some("P1"));
        assert!(state.profile_dropdown.is_none());

        // Esc closes the dropdown and keeps the typed input.
        state.wizard.profile = "partial".into();
        state.open_profile_dropdown(ProfileField::Create);
        assert!(state.handle_profile_dropdown_key(ProfileField::Create, "escape"));
        assert!(state.profile_dropdown.is_none());
        assert_eq!(state.wizard.profile, "partial");

        // Loading/failed states are representable and recover on success.
        state.set_profile_load_failed("runtime down");
        assert!(matches!(state.profile_load, ProfileLoadState::Failed(_)));
        assert_eq!(state.profile_load.id(), "failed");
        state.apply_profiles_result(&json!({"profiles": []})).unwrap();
        assert_eq!(state.profiles.len(), 0);
        assert_eq!(state.profile_load, ProfileLoadState::Loaded);
        state.wizard.name = "k".into();
        state.wizard.profile = "New One".into();
        let err = state.build_create_params().expect_err("loaded empty list rejects unknown");
        assert!(err.contains("profile_not_found"), "err = {err}");
    }

    #[test]
    fn test_profile_selected_id_wins_over_id_name_collisions() {
        // A profile ID can collide with another profile's display name.
        let mut state = KeysState::new();
        state.apply_profiles_result(&json!({"profiles": [
            {"id": "Default", "name": "工作", "is_default": true},
            {"id": "p1", "name": "Default", "is_default": false}
        ]})).unwrap();
        assert_eq!(state.wizard.profile, "工作");
        assert_eq!(state.wizard.profile_id.as_deref(), Some("Default"));
        state.wizard.name = "k".into();
        // Typing the bare colliding value without choosing a row is ambiguous.
        state.wizard.profile = "Default".into();
        assert_eq!(state.profile_match(ProfileField::Create), ProfileMatch::Ambiguous);
        assert!(state.build_create_params().unwrap_err().contains("请选择带 ID 的 Profile"));
        // Choosing the p1 row records the ID and resolves to p1, not ID "Default".
        assert!(state.select_profile(ProfileField::Create, "p1"));
        assert_eq!(state.wizard.profile, "Default");
        assert_eq!(state.wizard.profile_id.as_deref(), Some("p1"));
        assert_eq!(state.build_create_params().unwrap()["profile"], json!("p1"));

        // Default-profile name colliding with another profile's ID keeps the default.
        let mut state2 = KeysState::new();
        state2.apply_profiles_result(&json!({"profiles": [
            {"id": "p0", "name": "Work", "is_default": true},
            {"id": "Work", "name": "Other", "is_default": false}
        ]})).unwrap();
        assert_eq!(state2.wizard.profile, "Work");
        assert_eq!(state2.wizard.profile_id.as_deref(), Some("p0"));

        // Duplicate name where one profile's ID equals the shared name stays ambiguous.
        let mut state3 = KeysState::new();
        state3.apply_profiles_result(&json!({"profiles": [
            {"id": "Same", "name": "Same", "is_default": true},
            {"id": "p2", "name": "Same", "is_default": false}
        ]})).unwrap();
        state3.wizard.name = "k".into();
        state3.wizard.profile = "Same".into();
        assert_eq!(state3.profile_match(ProfileField::Create), ProfileMatch::Ambiguous);
        assert!(state3.select_profile(ProfileField::Create, "p2"));
        assert_eq!(state3.wizard.profile, "Same (p2)");
        assert_eq!(state3.build_create_params().unwrap()["profile"], json!("p2"));

        // A profile whose name collides with another profile's duplicate label
        // is disambiguated by selected_id; typing the label is ambiguous.
        let mut state4 = KeysState::new();
        state4.apply_profiles_result(&json!({"profiles": [
            {"id": "p2", "name": "Same", "is_default": true},
            {"id": "p3", "name": "Same", "is_default": false},
            {"id": "px", "name": "Same (p2)", "is_default": false}
        ]})).unwrap();
        state4.wizard.name = "k".into();
        assert_eq!(state4.wizard.profile, "Same (p2)");
        assert_eq!(state4.wizard.profile_id.as_deref(), Some("p2"));
        state4.select_profile(ProfileField::Create, "p2");
        assert_eq!(state4.wizard.profile, "Same (p2)");
        assert_eq!(state4.build_create_params().unwrap()["profile"], json!("p2"));
        state4.wizard.profile = "Same (p2)".into();
        state4.wizard.profile_id = None;
        assert_eq!(state4.profile_match(ProfileField::Create), ProfileMatch::Ambiguous);
    }

    #[test]
    fn test_profile_case_insensitive_duplicate_names() {
        let mut state = KeysState::new();
        state.apply_profiles_result(&json!({"profiles": [
            {"id": "p1", "name": "Work", "is_default": true},
            {"id": "p2", "name": "work", "is_default": false}
        ]})).unwrap();
        let sorted = state.sorted_profiles();
        assert!(sorted.iter().all(|o| o.duplicate_name), "case-only duplicates get IDs");
        assert_eq!(sorted[0].display_label, "Work (p1)");
        assert_eq!(sorted[1].display_label, "work (p2)");
        state.wizard.name = "k".into();
        state.wizard.profile = "Work".into();
        assert_eq!(state.profile_match(ProfileField::Create), ProfileMatch::Ambiguous);
        state.select_profile(ProfileField::Create, "p1");
        assert_eq!(state.wizard.profile, "Work (p1)");
        assert_eq!(state.build_create_params().unwrap()["profile"], json!("p1"));
    }

    #[test]
    fn test_profile_empty_list_clears_untouched_default_and_keeps_user_clear() {
        let mut state = KeysState::new();
        assert_eq!(state.wizard.profile, "Default");
        state.apply_profiles_result(&json!({"profiles": []})).unwrap();
        assert_eq!(state.wizard.profile, "", "empty runtime must not leave fake Default value");
        state.wizard.name = "k".into();
        assert!(state.build_create_params().unwrap_err().contains("Profile 不能为空"));

        // A loaded list without a default flag but with a Default ID still resolves.
        let mut with_default_id = KeysState::new();
        with_default_id.apply_profiles_result(&json!({"profiles": [
            {"id": "Default", "name": "Desk", "is_default": false}
        ]})).unwrap();
        assert_eq!(with_default_id.wizard.profile, "Desk");
        assert_eq!(with_default_id.wizard.profile_id.as_deref(), Some("Default"));

        // User-cleared input survives a later refresh.
        let mut cleared = KeysState::new();
        cleared.apply_profiles_result(&profiles_value()).unwrap();
        cleared.wizard.profile.clear();
        cleared.on_profile_text_changed(ProfileField::Create);
        cleared.apply_profiles_result(&profiles_value()).unwrap();
        assert_eq!(cleared.wizard.profile, "");
    }

    #[test]
    fn test_profile_focus_prefilled_shows_all_then_editing_filters() {
        let mut state = KeysState::new();
        state.apply_profiles_result(&profiles_value()).unwrap();
        // Default profile is prefilled as a selected value; focusing shows all.
        assert!(!state.open_profile_dropdown(ProfileField::Create), "already loaded");
        assert_eq!(state.dropdown_profile_options(ProfileField::Create).len(), 5);
        state.wizard.profile = "alp".into();
        state.on_profile_text_changed(ProfileField::Create);
        let opts = state.dropdown_profile_options(ProfileField::Create);
        assert_eq!(opts.len(), 1);
        assert_eq!(opts[0].profile.id, "P1");
    }

    #[test]
    fn test_profile_create_dialog_lifecycle_and_duplicate_label() {
        let mut state = KeysState::new();
        state.apply_profiles_result(&profiles_value()).unwrap();
        state.wizard.name = "k".into();
        state.wizard.profile = "New One".into();
        assert_eq!(state.begin_profile_create(), None, "no dialog yet");
        state.profile_dialog = Some(ProfileCreateDialog {
            field: ProfileField::Create,
            input: "New One".into(),
            action: KeySubmitAction::CreateKey,
            state: ProfileCreateDialogState::Confirm,
        });
        assert_eq!(state.begin_profile_create().as_deref(), Some("New One"));
        assert_eq!(state.profile_dialog.as_ref().unwrap().state, ProfileCreateDialogState::Creating);
        assert_eq!(state.begin_profile_create(), None, "busy locks duplicate click");
        assert!(!state.cancel_profile_create(), "cannot cancel while creating");

        state.fail_profile_create(false, "boom".into());
        assert_eq!(
            state.profile_dialog.as_ref().unwrap().state,
            ProfileCreateDialogState::Failed("boom".into())
        );
        assert_eq!(state.begin_profile_create().as_deref(), Some("New One"));
        state.apply_profiles_result(&json!({"profiles": [
            {"id": "P1", "name": "New One", "is_default": true}
        ]})).unwrap();
        let flow = state
            .apply_profile_create_result(&json!({"id": "p9", "name": "New One"}))
            .expect("apply created");
        assert_eq!(flow.profile_id, "p9");
        assert_eq!(flow.action, KeySubmitAction::CreateKey);
        assert!(state.profile_dialog.is_none());
        assert!(state.profiles.iter().any(|p| p.id == "p9" && p.name == "New One"));
        assert_eq!(state.wizard.profile, "New One (p9)");
        assert_eq!(state.wizard.profile_id.as_deref(), Some("p9"));
        assert_eq!(
            state.profile_created_flow.as_ref().map(|f| f.profile_id.as_str()),
            Some("p9")
        );
        assert_eq!(state.note_key_failure(&KeySubmitAction::CreateKey).as_deref(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert_eq!(state.note_key_failure(&KeySubmitAction::UpdateKey { key_id: "k".into() }), None);

        // A refresh that lags behind keeps the just-created selected profile.
        state.apply_profiles_result(&json!({"profiles": [{"id": "P1", "name": "New One", "is_default": true}]})).unwrap();
        assert!(state.profiles.iter().any(|p| p.id == "p9"));
        assert_eq!(state.wizard.profile_id.as_deref(), Some("p9"));

        // Unsupported state cannot start create and closes cleanly.
        state.profile_dialog = Some(ProfileCreateDialog {
            field: ProfileField::Edit,
            input: "X".into(),
            action: KeySubmitAction::UpdateKey { key_id: "k1".into() },
            state: ProfileCreateDialogState::Unsupported,
        });
        assert_eq!(state.begin_profile_create(), None);
        assert!(state.cancel_profile_create());
        assert!(state.profile_dialog.is_none());
    }
}