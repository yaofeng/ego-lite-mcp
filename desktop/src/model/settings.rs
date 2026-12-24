//! Listen / data settings state model (Task 17).
//!
//! Includes network-mode risk warnings (four modes with exact copy and level),
//! form editing, patch construction for `settings.update`, actual URL display
//! and error/result presentation.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::keys::parse_list_text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    Info,
    Warning,
    Danger,
}

impl RiskLevel {
    pub fn label(&self) -> &'static str {
        match self {
            RiskLevel::Info => "提示",
            RiskLevel::Warning => "注意",
            RiskLevel::Danger => "高风险",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkRisk {
    pub mode: &'static str,
    pub level: RiskLevel,
    pub title: &'static str,
    pub body: &'static str,
}

impl NetworkRisk {
    /// Compact risk label for surfaces that only have one line (overview card
    /// browser row). It keeps the level words while colour conveys severity.
    pub fn short_label(&self) -> &'static str {
        match self.mode {
            "loopback" => "低风险｜本地回环",
            "vpn" => "中风险｜VPN/内网明文",
            "reverse_proxy" => "中风险｜HTTPS 反向代理",
            "dev_plaintext" => "高风险｜局域网明文",
            _ => "高风险｜未知网络模式",
        }
    }
}

pub const NETWORK_MODES: [&str; 4] = ["loopback", "vpn", "reverse_proxy", "dev_plaintext"];

/// Preset listen addresses offered by the settings dropdown, in display order.
pub const LISTEN_HOST_PRESETS: [&str; 3] = ["127.0.0.1", "0.0.0.0", "::"];
pub const LISTEN_HOST_CUSTOM_LABEL: &str = "自定义";

/// Whether the listen-address control is showing a preset or the editable
/// custom draft. The mode only changes through an explicit selection, a
/// network-mode switch, or a load/save result — never from typing alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenHostSelection {
    Preset,
    Custom,
}

impl ListenHostSelection {
    pub fn id(self) -> &'static str {
        match self {
            ListenHostSelection::Preset => "preset",
            ListenHostSelection::Custom => "custom",
        }
    }
}

pub fn is_listen_host_preset(host: &str) -> bool {
    let trimmed = host.trim();
    LISTEN_HOST_PRESETS.contains(&trimmed)
}

/// Exact risk copy and level for the four network modes.
pub fn network_mode_risk(mode: &str) -> NetworkRisk {
    match mode {
        "loopback" => NetworkRisk {
            mode: "loopback",
            level: RiskLevel::Info,
            title: "低风险：仅本机回环",
            body: "仅监听回环地址（如 127.0.0.1），只有本机进程可访问 MCP 服务。",
        },
        "vpn" => NetworkRisk {
            mode: "vpn",
            level: RiskLevel::Warning,
            title: "中风险：VPN/内网明文",
            body: "服务将监听非回环地址且使用明文 HTTP；请确保仅在可信 VPN 或内网内可达，并用防火墙限制来源。",
        },
        "reverse_proxy" => NetworkRisk {
            mode: "reverse_proxy",
            level: RiskLevel::Warning,
            title: "中风险：HTTPS 反向代理",
            body: "服务只监听回环地址；请在反向代理终止 TLS（HTTPS），转发 Authorization 与 MCP-Protocol-Version，并限制代理来源。",
        },
        "dev_plaintext" => NetworkRisk {
            mode: "dev_plaintext",
            level: RiskLevel::Danger,
            title: "高风险：局域网明文开发模式",
            body: "仅供开发测试：非回环地址上的明文 HTTP，任何能访问该地址的设备都可能连接；切勿在生产环境使用。",
        },
        _ => NetworkRisk {
            mode: "unknown",
            level: RiskLevel::Danger,
            title: "未知网络模式",
            body: "未知网络模式，请选择 loopback / vpn / reverse_proxy / dev_plaintext。",
        },
    }
}

/// One field changed by a network-mode switch, shown in the settings panel
/// change summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldChange {
    pub field: &'static str,
    pub before: String,
    pub after: String,
}

/// Live URL/preview derived from the current settings draft.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UrlPreview {
    pub local_url: String,
    pub access_url: String,
    pub pending: bool,
    pub host_suggestion: Option<String>,
    pub origin_suggestion: Option<String>,
}

/// Constraint summary shown on each network mode card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkModeSummary {
    pub mode: &'static str,
    pub title: &'static str,
    pub allowed_addresses: &'static str,
    pub transport: &'static str,
    pub url_source: &'static str,
    pub host_role: &'static str,
    pub origin_role: &'static str,
}

pub fn network_mode_summary(mode: &str) -> NetworkModeSummary {
    match mode {
        "loopback" => NetworkModeSummary {
            mode: "loopback",
            title: "仅本机回环",
            allowed_addresses: "仅 127.0.0.1 / ::1 回环地址",
            transport: "HTTP（仅本机）",
            url_source: "由监听地址生成 http://127.0.0.1:端口/mcp",
            host_role: "只校验 HTTP Host；回环同端口已内置放行",
            origin_role: "浏览器式请求需匹配 allowed_origins（预置本机 Origin）",
        },
        "reverse_proxy" => NetworkModeSummary {
            mode: "reverse_proxy",
            title: "HTTPS 反向代理",
            allowed_addresses: "必须是回环地址（如 127.0.0.1）",
            transport: "sidecar 到代理为 HTTP，代理对外为 HTTPS",
            url_source: "必须填写持久化的外部 HTTPS 接入 URL",
            host_role: "代理转发的 Host 必须命中 allowed_hosts",
            origin_role: "带 Origin 的请求需匹配 allowed_origins",
        },
        "vpn" => NetworkModeSummary {
            mode: "vpn",
            title: "VPN/内网明文",
            allowed_addresses: "回环或非回环 IP（0.0.0.0 表示所有 IPv4 网卡）",
            transport: "明文 HTTP",
            url_source: "按可达 IP 生成 http://…/mcp，或填写外部接入 URL",
            host_role: "过滤不期望的 Host，不能代替 VPN/防火墙",
            origin_role: "仅浏览器式请求需要时配置",
        },
        "dev_plaintext" => NetworkModeSummary {
            mode: "dev_plaintext",
            title: "局域网明文开发",
            allowed_addresses: "回环始终可用；非回环需勾选 dev_allow_plaintext_remote",
            transport: "明文 HTTP（高风险）",
            url_source: "按可达 IP 生成 http://…/mcp",
            host_role: "仍做 Host 校验，无网络层隔离",
            origin_role: "仅浏览器式请求需要时配置",
        },
        _ => NetworkModeSummary {
            mode: "unknown",
            title: "未知监听模式",
            allowed_addresses: "未知",
            transport: "未知",
            url_source: "未知",
            host_role: "未知",
            origin_role: "未知",
        },
    }
}

pub fn is_loopback_host(host: &str) -> bool {
    host.trim()
        .parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

pub fn is_wildcard_host(host: &str) -> bool {
    let host = host.trim();
    matches!(host, "" | "0.0.0.0" | "::")
        || host
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_unspecified())
            .unwrap_or(false)
}

/// Format host:port for URLs, bracketing IPv6 literals.
pub fn format_host_port(host: &str, port: u32) -> String {
    let host = host.trim();
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn url_authority(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = trimmed.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    if authority.is_empty() {
        return None;
    }
    Some(authority)
}

/// Host[:port] authority suggested for `allowed_hosts`.
pub fn host_suggestion_from_url(url: &str) -> Option<String> {
    url_authority(url).map(|authority| authority.to_string())
}

/// Scheme://authority suggested for `allowed_origins`.
pub fn origin_suggestion_from_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let authority = url_authority(trimmed)?;
    let scheme = trimmed.split_once("://")?.0;
    Some(format!("{scheme}://{authority}"))
}

/// Validate `external_url`; mirrors the Go sidecar codes
/// (`external_url_required` / `invalid_external_url`).
pub fn validate_external_url(url: &str, require_https: bool) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("external_url_required: 请填写外部接入 URL（如 https://mcp.example.test/mcp）".into());
    }
    if trimmed.chars().any(|c| c.is_whitespace()) {
        return Err("invalid_external_url: 外部接入 URL 不能包含空白字符".into());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err("invalid_external_url: 外部接入 URL 必须以 http:// 或 https:// 开头".into());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || (scheme != "http" && scheme != "https") {
        return Err("invalid_external_url: 外部接入 URL 必须包含主机".into());
    }
    if require_https && scheme != "https" {
        return Err("invalid_external_url: 反向代理外部接入 URL 必须使用 https://".into());
    }
    Ok(())
}

/// Sidecar's local bind URL derived from listen host/port.
pub fn local_service_url(host: &str, port: u32) -> String {
    let host = host.trim();
    if host.is_empty() || port == 0 {
        return String::new();
    }
    format!("http://{}/mcp", format_host_port(host, port))
}

/// Client-facing access URL rule shared with the sidecar: explicit
/// `external_url` wins; reverse_proxy without it is pending; wildcard listen
/// addresses have no unique client URL (never fabricate 127.0.0.1).
pub fn generated_access_url(host: &str, port: u32, mode: &str, external_url: &str) -> String {
    let ext = external_url.trim();
    if !ext.is_empty() {
        return ext.to_string();
    }
    if mode == "reverse_proxy" {
        return String::new();
    }
    let host = host.trim();
    if host.is_empty() || is_wildcard_host(host) {
        return String::new();
    }
    local_service_url(host, port)
}

fn loopback_host_suggestions(port: u32) -> String {
    format!(
        "localhost:{port}, 127.0.0.1:{port}, [::1]:{port}"
    )
}

fn loopback_origin_suggestions(port: u32) -> String {
    format!(
        "http://localhost:{port}, http://127.0.0.1:{port}, http://[::1]:{port}"
    )
}

fn is_loopback_host_entry(entry: &str) -> bool {
    let entry = entry.trim().to_ascii_lowercase();
    let Some((host, port)) = entry.rsplit_once(':') else {
        return false;
    };
    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn is_loopback_origin_entry(entry: &str) -> bool {
    entry
        .trim()
        .to_ascii_lowercase()
        .strip_prefix("http://")
        .is_some_and(is_loopback_host_entry)
}

/// Keep operator-entered whitelist entries, but move the auto-generated
/// loopback Host/Origin suggestions to the current listen port. Without this,
/// changing the port in loopback mode leaves allowed_origins pointing at the
/// old port and browser-style requests to the new port fail with
/// origin_not_allowed.
fn refresh_loopback_whitelist(existing: &str, port: u32, origin: bool) -> String {
    let mut items = parse_list_text(existing);
    items.retain(|item| {
        !(if origin {
            is_loopback_origin_entry(item)
        } else {
            is_loopback_host_entry(item)
        })
    });
    let suggestions = if origin {
        loopback_origin_suggestions(port)
    } else {
        loopback_host_suggestions(port)
    };
    for item in parse_list_text(&suggestions) {
        if !items.iter().any(|x| x.eq_ignore_ascii_case(&item)) {
            items.push(item);
        }
    }
    items.join(", ")
}

fn merge_list_text(existing: &str, addition: &str) -> String {
    let mut items = parse_list_text(existing);
    for item in parse_list_text(addition) {
        if !items.iter().any(|x| x.eq_ignore_ascii_case(&item)) {
            items.push(item);
        }
    }
    items.join(", ")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub listen_host: String,
    pub listen_port: u32,
    pub network_mode: String,
    #[serde(default)]
    pub external_url: String,
    pub dev_allow_plaintext_remote: bool,
    pub allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    pub retention_days: i64,
    pub screenshot_storage: String,
    pub upload_roots: Vec<String>,
    pub download_root: String,
    pub max_upload_bytes: i64,
    pub max_download_file_bytes: i64,
    pub max_download_session_bytes: i64,
    pub max_request_body_bytes: i64,
    pub ego_browser_path: String,
    pub handoff_approval_ttl_seconds: i64,
    pub mcp_session_idle_minutes: i64,
    pub max_sessions_per_key: i64,
    pub max_sessions_total: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            listen_host: "127.0.0.1".into(),
            listen_port: 38471,
            network_mode: "loopback".into(),
            external_url: String::new(),
            dev_allow_plaintext_remote: false,
            allowed_hosts: Vec::new(),
            allowed_origins: Vec::new(),
            retention_days: 30,
            screenshot_storage: "session_cache".into(),
            upload_roots: Vec::new(),
            download_root: String::new(),
            max_upload_bytes: 100 << 20,
            max_download_file_bytes: 100 << 20,
            max_download_session_bytes: 500 << 20,
            max_request_body_bytes: 1 << 20,
            ego_browser_path: String::new(),
            handoff_approval_ttl_seconds: 120,
            mcp_session_idle_minutes: 30,
            max_sessions_per_key: 4,
            max_sessions_total: 8,
        }
    }
}

impl Settings {
    pub fn listen_addr(&self) -> String {
        format!("{}:{}", self.listen_host, self.listen_port)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsForm {
    pub listen_host: String,
    /// Active listen-address control mode (preset select vs editable custom).
    pub listen_host_mode: ListenHostSelection,
    /// Retained custom IP draft (including empty/incomplete input). `None`
    /// until the user first switches to custom after a load/save.
    pub custom_listen_host: Option<String>,
    /// Select-all state used when custom mode was first entered: the next
    /// typed character or backspace replaces/clears the whole buffer.
    pub host_select_all: bool,
    /// Byte offset of the caret inside `listen_host` (always a char boundary).
    /// Kept for the single-line custom input so arrow/Home/End navigation and
    /// horizontal scrolling can show the edit position.
    pub host_cursor: usize,
    pub listen_port: String,
    pub network_mode: String,
    pub external_url: String,
    pub dev_allow_plaintext_remote: bool,
    pub allowed_hosts: String,
    pub allowed_origins: String,
    pub retention_days: String,
    pub screenshot_storage: String,
    pub upload_roots: String,
    pub download_root: String,
    pub max_upload_bytes: String,
    pub max_download_file_bytes: String,
    pub max_download_session_bytes: String,
    pub max_request_body_bytes: String,
    pub ego_browser_path: String,
    pub handoff_approval_ttl_seconds: String,
    pub mcp_session_idle_minutes: String,
    pub max_sessions_per_key: String,
    pub max_sessions_total: String,
}

impl Default for SettingsForm {
    fn default() -> Self {
        Self::from_settings(&Settings::default())
    }
}

impl SettingsForm {
    pub fn from_settings(s: &Settings) -> Self {
        let host = s.listen_host.trim().to_string();
        let host_cursor = host.len();
        let (listen_host_mode, custom_listen_host) = if is_listen_host_preset(&host) {
            (ListenHostSelection::Preset, None)
        } else {
            (ListenHostSelection::Custom, Some(host.clone()))
        };
        Self {
            listen_host: host,
            listen_host_mode,
            custom_listen_host,
            host_select_all: false,
            host_cursor,
            listen_port: s.listen_port.to_string(),
            network_mode: s.network_mode.clone(),
            external_url: s.external_url.clone(),
            dev_allow_plaintext_remote: s.dev_allow_plaintext_remote,
            allowed_hosts: s.allowed_hosts.join(", "),
            allowed_origins: s.allowed_origins.join(", "),
            retention_days: s.retention_days.to_string(),
            screenshot_storage: s.screenshot_storage.clone(),
            upload_roots: s.upload_roots.join("\n"),
            download_root: s.download_root.clone(),
            max_upload_bytes: s.max_upload_bytes.to_string(),
            max_download_file_bytes: s.max_download_file_bytes.to_string(),
            max_download_session_bytes: s.max_download_session_bytes.to_string(),
            max_request_body_bytes: s.max_request_body_bytes.to_string(),
            ego_browser_path: s.ego_browser_path.clone(),
            handoff_approval_ttl_seconds: s.handoff_approval_ttl_seconds.to_string(),
            mcp_session_idle_minutes: s.mcp_session_idle_minutes.to_string(),
            max_sessions_per_key: s.max_sessions_per_key.to_string(),
            max_sessions_total: s.max_sessions_total.to_string(),
        }
    }

    pub fn is_custom_listen_host(&self) -> bool {
        self.listen_host_mode == ListenHostSelection::Custom
    }

    /// Pick one of the three preset addresses. Presets are select-only; any
    /// existing custom draft is kept as-is for a later switch back.
    pub fn select_listen_host_preset(&mut self, preset: &str) -> bool {
        let preset = preset.trim();
        if !LISTEN_HOST_PRESETS.contains(&preset) {
            return false;
        }
        if self.listen_host_mode == ListenHostSelection::Custom {
            self.custom_listen_host = Some(self.listen_host.clone());
        }
        let changed = self.listen_host_mode != ListenHostSelection::Preset
            || self.listen_host != preset
            || self.host_select_all;
        self.listen_host = preset.to_string();
        self.listen_host_mode = ListenHostSelection::Preset;
        self.host_select_all = false;
        self.host_cursor = self.listen_host.len();
        changed
    }

    /// Switch to the editable custom address. The first switch with no
    /// retained draft seeds the draft from the current preset value and arms
    /// select-all so typing overwrites it. Later switches restore the retained
    /// draft (even empty or partially typed).
    pub fn select_custom_listen_host(&mut self) -> bool {
        if self.listen_host_mode == ListenHostSelection::Custom {
            return false;
        }
        let first_fill = self.custom_listen_host.is_none();
        let draft = match &self.custom_listen_host {
            Some(draft) => draft.clone(),
            None => {
                let seed = self.listen_host.clone();
                self.custom_listen_host = Some(seed.clone());
                seed
            }
        };
        self.listen_host = draft;
        self.listen_host_mode = ListenHostSelection::Custom;
        self.host_select_all = first_fill;
        self.host_cursor = self.listen_host.len();
        true
    }

    /// Sync the control mode from the current `listen_host` value after an
    /// external rewrite (network-mode linkage or fixture seeding). Exact
    /// trimmed matches of a preset select that preset; everything else stays
    /// in custom mode with the editable value.
    pub fn sync_listen_host_selection(&mut self) {
        let trimmed = self.listen_host.trim().to_string();
        self.listen_host = trimmed;
        self.host_select_all = false;
        self.host_cursor = self.listen_host.len();
        if is_listen_host_preset(&self.listen_host) {
            self.listen_host_mode = ListenHostSelection::Preset;
        } else {
            self.listen_host_mode = ListenHostSelection::Custom;
            self.custom_listen_host = Some(self.listen_host.clone());
        }
    }

    fn normalize_host_cursor(text: &str, cursor: usize) -> usize {
        let mut cursor = cursor.min(text.len());
        while cursor > 0 && !text.is_char_boundary(cursor) {
            cursor -= 1;
        }
        cursor
    }

    fn prev_host_char_boundary(text: &str, cursor: usize) -> usize {
        text[..cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0)
    }

    fn next_host_char_boundary(text: &str, cursor: usize) -> usize {
        text[cursor..]
            .chars()
            .next()
            .map(|ch| cursor + ch.len_utf8())
            .unwrap_or(text.len())
    }

    /// Move the custom-address caret, e.g. from clicking inside the field.
    /// Clears select-all so the click places a caret at the clicked character.
    pub fn set_listen_host_cursor(&mut self, cursor: usize) -> bool {
        if !self.is_custom_listen_host() {
            return false;
        }
        let cursor = Self::normalize_host_cursor(&self.listen_host, cursor);
        let changed = self.host_cursor != cursor || self.host_select_all;
        self.host_cursor = cursor;
        self.host_select_all = false;
        changed
    }

    /// Replace a UTF-8 byte range in the custom listen-host draft (IME
    /// composition/commit, selection replacement and clipboard edits).
    /// Preset mode ignores edits; custom mode keeps `custom_listen_host` in
    /// sync with `listen_host`, clears select-all, and stays in custom mode
    /// even when the result equals a preset address.
    pub fn replace_listen_host_range(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: &str,
    ) -> bool {
        if !self.is_custom_listen_host() {
            return false;
        }
        let mut text = self.listen_host.clone();
        let range = crate::text_edit::clamp_range(&text, range);
        let changed = crate::text_edit::replace_in_string(&mut text, range.clone(), replacement);
        let selection_changed = self.host_select_all;
        if !changed && !selection_changed {
            return false;
        }
        self.listen_host = text.clone();
        self.custom_listen_host = Some(text.clone());
        self.host_select_all = false;
        self.host_cursor =
            crate::text_edit::clamp_boundary(&text, range.start.saturating_add(replacement.len()));
        true
    }

    /// Edit the single-line custom listen-host draft. Preset mode ignores
    /// edits; custom mode applies one key, honoring select-all on the first
    /// edit and staying in custom mode even when the text equals a preset
    /// value. Arrow/Home/End keys move the caret and Delete removes forward.
    /// Returns true when the text, caret, or selection changed so the view
    /// repaints the caret/scroll position.
    pub fn apply_listen_host_key(&mut self, key: &str, key_char: Option<&str>) -> bool {
        if !self.is_custom_listen_host() {
            return false;
        }
        let select_all = self.host_select_all;
        let mut text = self.listen_host.clone();
        let previous_cursor = Self::normalize_host_cursor(&text, self.host_cursor);
        let mut cursor = previous_cursor;
        let mut changed = false;
        let mut moved = false;
        match key {
            "backspace" => {
                if select_all {
                    if !text.is_empty() {
                        text.clear();
                        changed = true;
                    }
                    cursor = 0;
                } else if cursor > 0 {
                    let prev = Self::prev_host_char_boundary(&text, cursor);
                    text.replace_range(prev..cursor, "");
                    cursor = prev;
                    changed = true;
                }
            }
            "delete" => {
                if select_all {
                    if !text.is_empty() {
                        text.clear();
                        changed = true;
                    }
                    cursor = 0;
                } else if cursor < text.len() {
                    let next = Self::next_host_char_boundary(&text, cursor);
                    text.replace_range(cursor..next, "");
                    changed = true;
                }
            }
            "left" => {
                cursor = if select_all {
                    0
                } else {
                    Self::prev_host_char_boundary(&text, cursor)
                };
                moved = cursor != previous_cursor;
            }
            "right" => {
                cursor = if select_all {
                    text.len()
                } else {
                    Self::next_host_char_boundary(&text, cursor)
                };
                moved = cursor != previous_cursor;
            }
            "home" => {
                cursor = 0;
                moved = cursor != previous_cursor;
            }
            "end" => {
                cursor = text.len();
                moved = cursor != previous_cursor;
            }
            "enter" | "escape" | "tab" | "up" | "down" => {}
            _ => {
                if let Some(ch) = key_char {
                    if !ch.is_empty() && !ch.chars().any(|c| c.is_control()) {
                        if select_all {
                            text.clear();
                            cursor = 0;
                        }
                        text.insert_str(cursor, ch);
                        cursor += ch.len();
                        changed = true;
                    }
                }
            }
        }
        let selection_changed = select_all
            && !matches!(
                key,
                "shift" | "control" | "alt" | "platform" | "cmd" | "function"
            );
        if selection_changed {
            self.host_select_all = false;
        }
        self.host_cursor = cursor;
        if changed {
            self.listen_host = text.clone();
            self.custom_listen_host = Some(text);
        }
        changed || moved || selection_changed
    }

    fn parse_num<T: std::str::FromStr>(label: &str, text: &str) -> Result<T, String> {
        text.trim()
            .parse::<T>()
            .map_err(|_| format!("invalid_params: {label} 不是有效数字（{}）", text.trim()))
    }

    /// Front-end pre-validation mirroring the sidecar's R-NET rules.
    pub fn pre_validate(&self) -> Result<(), String> {
        let host = self.listen_host.trim();
        if host.is_empty() {
            return Err("invalid_listen_host: 监听地址不能为空".into());
        }
        if host.parse::<std::net::IpAddr>().is_err() {
            return Err(format!("invalid_listen_host: 监听地址 {host} 不是有效 IP"));
        }
        if !NETWORK_MODES.contains(&self.network_mode.as_str()) {
            return Err(format!("invalid_network_mode: 未知网络模式 {}", self.network_mode));
        }
        let port: u32 = Self::parse_num("监听端口", &self.listen_port)?;
        if port == 0 || port > 65535 {
            return Err(format!("invalid_listen_port: 端口 {port} 超出 1..65535"));
        }
        match self.network_mode.as_str() {
            "loopback" => {
                if !is_loopback_host(host) {
                    return Err("plaintext_remote_forbidden: 仅本机回环模式只能监听回环地址".into());
                }
                if !self.external_url.trim().is_empty() {
                    validate_external_url(&self.external_url, false)?;
                }
            }
            "reverse_proxy" => {
                if !is_loopback_host(host) {
                    return Err("reverse_proxy_requires_loopback: 反向代理模式必须监听回环地址".into());
                }
                validate_external_url(&self.external_url, true)?;
            }
            "dev_plaintext" => {
                if !is_loopback_host(host) && !self.dev_allow_plaintext_remote {
                    return Err(
                        "plaintext_remote_forbidden: 非回环明文监听需要勾选 dev_allow_plaintext_remote"
                            .into(),
                    );
                }
                if !self.external_url.trim().is_empty() {
                    validate_external_url(&self.external_url, false)?;
                }
            }
            "vpn" => {
                if !self.external_url.trim().is_empty() {
                    validate_external_url(&self.external_url, false)?;
                }
            }
            _ => {}
        }
        if !["session_cache", "persistent", "none"].contains(&self.screenshot_storage.as_str()) {
            return Err(format!(
                "invalid_screenshot_storage: 未知截图存储模式 {}",
                self.screenshot_storage
            ));
        }
        let retention: i64 = Self::parse_num("保留期", &self.retention_days)?;
        if !(1..=365).contains(&retention) {
            return Err(format!("invalid_retention_days: 保留期 {retention} 超出 1..365"));
        }
        Ok(())
    }

    /// Human-readable configuration chain shown above the URL rows. Empty URL
    /// states use the short "待配置" placeholder (never the copy-button empty
    /// state copy).
    pub fn chain_preview_text(&self) -> String {
        let summary = network_mode_summary(&self.network_mode);
        let preview = self.url_preview();
        let local = if preview.local_url.is_empty() {
            "待配置".to_string()
        } else {
            preview.local_url.clone()
        };
        let access = if preview.access_url.is_empty() {
            "待配置".to_string()
        } else {
            preview.access_url.clone()
        };
        format!(
            "监听模式 {} → 监听 IP/端口 {}:{} → 本机服务地址 {} → 外部接入 URL {} → allowed_hosts / allowed_origins 校验",
            summary.title,
            self.listen_host.trim(),
            self.listen_port.trim(),
            local,
            access
        )
    }

    /// Live URL preview computed from the current draft values.
    pub fn url_preview(&self) -> UrlPreview {
        let host = self.listen_host.trim();
        let port = self.listen_port.trim().parse::<u32>().unwrap_or(0);
        let local_url = local_service_url(host, port);
        let access_url = generated_access_url(host, port, &self.network_mode, &self.external_url);
        let ext = self.external_url.trim();
        UrlPreview {
            local_url,
            pending: access_url.is_empty(),
            access_url,
            host_suggestion: host_suggestion_from_url(ext),
            origin_suggestion: origin_suggestion_from_url(ext),
        }
    }

    pub fn to_patch(&self) -> Result<Value, String> {
        self.pre_validate()?;
        let host = self.listen_host.trim();
        let port: u32 = Self::parse_num("监听端口", &self.listen_port)?;
        let retention: i64 = Self::parse_num("保留期", &self.retention_days)?;
        let (allowed_hosts, allowed_origins) = if self.network_mode == "loopback" {
            (
                refresh_loopback_whitelist(&self.allowed_hosts, port, false),
                refresh_loopback_whitelist(&self.allowed_origins, port, true),
            )
        } else {
            (self.allowed_hosts.clone(), self.allowed_origins.clone())
        };
        Ok(json!({
            "listen_host": host,
            "listen_port": port,
            "network_mode": self.network_mode,
            "external_url": self.external_url.trim(),
            "dev_allow_plaintext_remote": self.dev_allow_plaintext_remote,
            "allowed_hosts": parse_list_text(&allowed_hosts),
            "allowed_origins": parse_list_text(&allowed_origins),
            "retention_days": retention,
            "screenshot_storage": self.screenshot_storage,
            "upload_roots": parse_list_text(&self.upload_roots),
            "download_root": self.download_root.trim(),
            "max_upload_bytes": Self::parse_num::<i64>("最大上传字节", &self.max_upload_bytes)?,
            "max_download_file_bytes": Self::parse_num::<i64>("单文件下载上限", &self.max_download_file_bytes)?,
            "max_download_session_bytes": Self::parse_num::<i64>("每会话下载上限", &self.max_download_session_bytes)?,
            "max_request_body_bytes": Self::parse_num::<i64>("请求体上限", &self.max_request_body_bytes)?,
            "ego_browser_path": self.ego_browser_path.trim(),
            "handoff_approval_ttl_seconds": Self::parse_num::<i64>("授权确认有效期", &self.handoff_approval_ttl_seconds)?,
            "mcp_session_idle_minutes": Self::parse_num::<i64>("旧版会话空闲时间", &self.mcp_session_idle_minutes)?,
            "max_sessions_per_key": Self::parse_num::<i64>("每 Key 会话上限", &self.max_sessions_per_key)?,
            "max_sessions_total": Self::parse_num::<i64>("全局会话上限", &self.max_sessions_total)?,
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SettingsState {
    pub current: Option<Settings>,
    pub form: SettingsForm,
    pub url: String,
    pub local_url: String,
    pub listen_addr: String,
    pub loaded: bool,
    pub last_result: Option<String>,
    pub error: Option<String>,
    /// Field changes produced by the most recent network-mode switch.
    pub mode_changes: Vec<FieldChange>,
    /// Whether the listen-address dropdown overlay is open.
    pub listen_host_dropdown_open: bool,
}

impl SettingsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply_get_result(&mut self, value: &Value) -> Result<(), String> {
        let settings_value = value
            .get("settings")
            .ok_or_else(|| "settings.get response missing settings".to_string())?;
        let settings: Settings = serde_json::from_value(settings_value.clone())
            .map_err(|e| format!("invalid settings: {e}"))?;
        let fallback_local = local_service_url(&settings.listen_host, settings.listen_port);
        self.form = SettingsForm::from_settings(&settings);
        self.listen_host_dropdown_open = false;
        self.current = Some(settings);
        self.url = value
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.listen_addr = value
            .get("listen_addr")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.local_url = value
            .get("local_url")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_local);
        self.mode_changes.clear();
        self.loaded = true;
        self.error = None;
        Ok(())
    }

    pub fn build_update_params(&self) -> Result<Value, String> {
        self.form.to_patch()
    }

    pub fn apply_update_result(&mut self, value: &Value) -> Result<(), String> {
        let settings_value = value
            .get("settings")
            .ok_or_else(|| "settings.update response missing settings".to_string())?;
        let settings: Settings = serde_json::from_value(settings_value.clone())
            .map_err(|e| format!("invalid settings in response: {e}"))?;
        let url = value
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let listen_addr = value
            .get("listen_addr")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.local_url = value
            .get("local_url")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| local_service_url(&settings.listen_host, settings.listen_port));
        self.form = SettingsForm::from_settings(&settings);
        self.listen_host_dropdown_open = false;
        self.current = Some(settings);
        self.url = url.clone();
        self.listen_addr = listen_addr.clone();
        self.mode_changes.clear();
        self.loaded = true;
        self.error = None;
        let display_url = if url.is_empty() {
            "未设置可复制的外部接入 URL".to_string()
        } else {
            url
        };
        self.last_result = Some(format!(
            "已保存并生效：{display_url}（监听 {listen_addr}）"
        ));
        Ok(())
    }

    /// Switch network mode and immediately rewrite the related draft fields
    /// (listen IP, dev switch, external URL, Host/Origin whitelists), recording
    /// a before/after change summary.
    pub fn apply_network_mode(&mut self, mode: &str) -> bool {
        if !NETWORK_MODES.contains(&mode) {
            return false;
        }
        let before = self.form.clone();
        let port = self
            .form
            .listen_port
            .trim()
            .parse::<u32>()
            .unwrap_or(38471);
        let current_host = self.form.listen_host.trim().to_string();
        match mode {
            "loopback" => {
                self.form.listen_host = "127.0.0.1".into();
                self.form.dev_allow_plaintext_remote = false;
                self.form.external_url.clear();
                self.form.allowed_hosts = loopback_host_suggestions(port);
                self.form.allowed_origins = loopback_origin_suggestions(port);
            }
            "reverse_proxy" => {
                self.form.listen_host = "127.0.0.1".into();
                self.form.dev_allow_plaintext_remote = false;
                let ext = self.form.external_url.trim().to_string();
                self.form.external_url = ext.clone();
                self.form.allowed_hosts =
                    host_suggestion_from_url(&ext).unwrap_or_default();
                self.form.allowed_origins =
                    origin_suggestion_from_url(&ext).unwrap_or_default();
            }
            "vpn" | "dev_plaintext" => {
                if current_host.is_empty()
                    || is_loopback_host(&current_host)
                    || is_wildcard_host(&current_host)
                {
                    self.form.listen_host = "0.0.0.0".into();
                } else {
                    self.form.listen_host = current_host.clone();
                }
                self.form.dev_allow_plaintext_remote = mode == "dev_plaintext";
                self.form.external_url.clear();
                let host = self.form.listen_host.trim();
                self.form.allowed_hosts = if is_wildcard_host(host) {
                    String::new()
                } else {
                    format_host_port(host, port)
                };
                self.form.allowed_origins.clear();
            }
            _ => return false,
        }
        self.form.network_mode = mode.to_string();
        self.form.sync_listen_host_selection();
        self.listen_host_dropdown_open = false;
        self.mode_changes = Self::diff(&before, &self.form);
        self.error = None;
        true
    }

    pub fn toggle_listen_host_dropdown(&mut self) {
        self.listen_host_dropdown_open = !self.listen_host_dropdown_open;
    }

    pub fn close_listen_host_dropdown(&mut self) -> bool {
        if self.listen_host_dropdown_open {
            self.listen_host_dropdown_open = false;
            true
        } else {
            false
        }
    }

    pub fn choose_listen_host_preset(&mut self, preset: &str) -> bool {
        self.listen_host_dropdown_open = false;
        self.form.select_listen_host_preset(preset)
    }

    pub fn choose_custom_listen_host(&mut self) -> bool {
        self.listen_host_dropdown_open = false;
        self.form.select_custom_listen_host()
    }

    /// Merge the external URL host/origin suggestions into the whitelists
    /// without discarding manually entered entries.
    pub fn apply_url_suggestions(&mut self) -> bool {
        let preview = self.form.url_preview();
        let mut changed = false;
        if let Some(host) = preview.host_suggestion {
            let merged = merge_list_text(&self.form.allowed_hosts, &host);
            if merged != self.form.allowed_hosts {
                self.form.allowed_hosts = merged;
                changed = true;
            }
        }
        if let Some(origin) = preview.origin_suggestion {
            let merged = merge_list_text(&self.form.allowed_origins, &origin);
            if merged != self.form.allowed_origins {
                self.form.allowed_origins = merged;
                changed = true;
            }
        }
        changed
    }

    pub fn url_preview(&self) -> UrlPreview {
        self.form.url_preview()
    }

    pub fn validation_error(&self) -> Option<String> {
        self.form.pre_validate().err()
    }

    fn diff(before: &SettingsForm, after: &SettingsForm) -> Vec<FieldChange> {
        let mut out = Vec::new();
        let mut push = |field: &'static str, a: &str, b: &str| {
            if a != b {
                out.push(FieldChange {
                    field,
                    before: a.to_string(),
                    after: b.to_string(),
                });
            }
        };
        push("监听模式", &before.network_mode, &after.network_mode);
        push("监听 IP", &before.listen_host, &after.listen_host);
        push(
            "dev_allow_plaintext_remote",
            &before.dev_allow_plaintext_remote.to_string(),
            &after.dev_allow_plaintext_remote.to_string(),
        );
        push("外部接入 URL", &before.external_url, &after.external_url);
        push("allowed_hosts", &before.allowed_hosts, &after.allowed_hosts);
        push("allowed_origins", &before.allowed_origins, &after.allowed_origins);
        out
    }

    pub fn risk(&self) -> NetworkRisk {
        network_mode_risk(&self.form.network_mode)
    }

    /// Persisted client-facing URL. Never fabricates 127.0.0.1 for wildcard
    /// listen addresses or reverse_proxy without external_url.
    pub fn effective_url(&self) -> String {
        if !self.url.is_empty() {
            return self.url.clone();
        }
        self.current
            .as_ref()
            .map(|s| {
                generated_access_url(
                    &s.listen_host,
                    s.listen_port,
                    &s.network_mode,
                    &s.external_url,
                )
            })
            .unwrap_or_default()
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.last_result = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_network_mode_risk_warnings() {
        let cases = [
            (
                "loopback",
                RiskLevel::Info,
                "提示",
                "低风险：仅本机回环",
                "低风险｜本地回环",
                "仅监听回环地址（如 127.0.0.1），只有本机进程可访问 MCP 服务。",
            ),
            (
                "vpn",
                RiskLevel::Warning,
                "注意",
                "中风险：VPN/内网明文",
                "中风险｜VPN/内网明文",
                "服务将监听非回环地址且使用明文 HTTP；请确保仅在可信 VPN 或内网内可达，并用防火墙限制来源。",
            ),
            (
                "reverse_proxy",
                RiskLevel::Warning,
                "注意",
                "中风险：HTTPS 反向代理",
                "中风险｜HTTPS 反向代理",
                "服务只监听回环地址；请在反向代理终止 TLS（HTTPS），转发 Authorization 与 MCP-Protocol-Version，并限制代理来源。",
            ),
            (
                "dev_plaintext",
                RiskLevel::Danger,
                "高风险",
                "高风险：局域网明文开发模式",
                "高风险｜局域网明文",
                "仅供开发测试：非回环地址上的明文 HTTP，任何能访问该地址的设备都可能连接；切勿在生产环境使用。",
            ),
        ];
        for (mode, level, label, title, short_label, body) in cases {
            let risk = network_mode_risk(mode);
            assert_eq!(risk.mode, mode);
            assert_eq!(risk.level, level, "level for {mode}");
            assert_eq!(risk.level.label(), label, "label for {mode}");
            assert_eq!(risk.title, title, "title for {mode}");
            assert_eq!(risk.short_label(), short_label, "short label for {mode}");
            assert_eq!(risk.body, body, "body for {mode}");
        }
        let unknown = network_mode_risk("bogus");
        assert_eq!(unknown.level, RiskLevel::Danger);
        assert_eq!(unknown.title, "未知网络模式");
        assert_eq!(unknown.short_label(), "高风险｜未知网络模式");
    }

    #[test]
    fn settings_roundtrip_and_patch() {
        let mut state = SettingsState::new();
        let settings = Settings {
            listen_host: "127.0.0.1".into(),
            listen_port: 38471,
            network_mode: "reverse_proxy".into(),
            retention_days: 30,
            screenshot_storage: "persistent".into(),
            upload_roots: vec!["/data/uploads".into()],
            download_root: "/data/downloads".into(),
            ..Settings::default()
        };
        state
            .apply_get_result(&json!({
                "settings": settings,
                "url": "https://mcp.example.test/mcp",
                "listen_addr": "127.0.0.1:38471"
            }))
            .expect("apply get");
        assert_eq!(state.effective_url(), "https://mcp.example.test/mcp");
        assert_eq!(state.risk().mode, "reverse_proxy");

        // Invalid numeric input is rejected client-side with a readable error.
        state.form.listen_port = "not-a-port".into();
        let err = state.build_update_params().expect_err("invalid port");
        assert!(err.contains("invalid_listen_port") || err.contains("invalid_params"), "{err}");
        state.form.listen_port = "38500".into();
        state.form.network_mode = "loopback".into();
        let patch = state.build_update_params().expect("patch");
        assert_eq!(patch["listen_port"], 38500);
        assert_eq!(patch["network_mode"], "loopback");
        assert_eq!(patch["upload_roots"], json!(["/data/uploads"]));
        assert_eq!(patch["download_root"], "/data/downloads");

        state
            .apply_update_result(&json!({
                "settings": Settings { listen_port: 38500, ..settings },
                "url": "http://127.0.0.1:38500/mcp",
                "listen_addr": "127.0.0.1:38500"
            }))
            .expect("apply update");
        assert_eq!(state.url, "http://127.0.0.1:38500/mcp");
        assert!(state.last_result.as_deref().unwrap().contains("38500"));
        state.set_error("listen_failed: 端口被占用");
        assert!(state.error.as_deref().unwrap().contains("listen_failed"));
    }
    #[test]
    fn test_mode_switch_updates_related_fields_and_summary() {
        let mut state = SettingsState::new();
        state.form.listen_port = "38500".into();
        assert!(state.apply_network_mode("loopback"));
        assert_eq!(state.form.listen_host, "127.0.0.1");
        assert!(!state.form.dev_allow_plaintext_remote);
        assert_eq!(state.form.external_url, "");
        assert_eq!(
            state.form.allowed_hosts,
            "localhost:38500, 127.0.0.1:38500, [::1]:38500"
        );
        assert_eq!(
            state.form.allowed_origins,
            "http://localhost:38500, http://127.0.0.1:38500, http://[::1]:38500"
        );
        assert!(state.mode_changes.iter().any(|c| c.field == "allowed_hosts"
            && c.before.is_empty()
            && c.after.contains("localhost:38500")));

        state.form.external_url = "https://mcp.example.test:8443/mcp".into();
        assert!(state.apply_network_mode("reverse_proxy"));
        assert_eq!(state.form.listen_host, "127.0.0.1");
        assert!(!state.form.dev_allow_plaintext_remote);
        assert_eq!(state.form.allowed_hosts, "mcp.example.test:8443");
        assert_eq!(state.form.allowed_origins, "https://mcp.example.test:8443");

        let mut pending = SettingsState::new();
        assert!(pending.apply_network_mode("reverse_proxy"));
        assert_eq!(pending.form.listen_host, "127.0.0.1");
        assert_eq!(pending.form.allowed_hosts, "");
        assert_eq!(pending.form.allowed_origins, "");
        assert!(pending.url_preview().pending);
        assert_eq!(pending.url_preview().access_url, "");
        assert!(pending
            .validation_error()
            .unwrap()
            .contains("external_url_required"));

        let mut vpn = SettingsState::new();
        vpn.form.listen_port = "40000".into();
        vpn.form.allowed_hosts = "old.test".into();
        assert!(vpn.apply_network_mode("vpn"));
        assert_eq!(vpn.form.listen_host, "0.0.0.0");
        assert!(!vpn.form.dev_allow_plaintext_remote);
        assert_eq!(vpn.form.external_url, "");
        assert_eq!(vpn.form.allowed_hosts, "");
        assert_eq!(vpn.form.allowed_origins, "");
        assert!(vpn.url_preview().pending);
        assert_eq!(vpn.url_preview().local_url, "http://0.0.0.0:40000/mcp");
        assert!(vpn.validation_error().is_none());

        vpn.form.listen_host = "192.168.1.10".into();
        assert!(vpn.apply_network_mode("vpn"));
        assert_eq!(vpn.form.listen_host, "192.168.1.10");
        assert_eq!(vpn.form.allowed_hosts, "192.168.1.10:40000");
        assert_eq!(
            vpn.url_preview().access_url,
            "http://192.168.1.10:40000/mcp"
        );

        let mut dev = SettingsState::new();
        assert!(dev.apply_network_mode("dev_plaintext"));
        assert_eq!(dev.form.listen_host, "0.0.0.0");
        assert!(dev.form.dev_allow_plaintext_remote);
        assert!(dev.validation_error().is_none());
        dev.apply_network_mode("loopback");
        assert_eq!(dev.form.listen_host, "127.0.0.1");
        assert!(!dev.form.dev_allow_plaintext_remote);
    }

    #[test]
    fn test_url_suggestions_and_preview() {
        let mut state = SettingsState::new();
        state.form.listen_port = "38471".into();
        state.form.external_url = "https://mcp.example.test/mcp".into();
        let preview = state.form.url_preview();
        assert_eq!(preview.access_url, "https://mcp.example.test/mcp");
        assert_eq!(preview.host_suggestion.as_deref(), Some("mcp.example.test"));
        assert_eq!(
            preview.origin_suggestion.as_deref(),
            Some("https://mcp.example.test")
        );
        assert_eq!(preview.local_url, "http://127.0.0.1:38471/mcp");
        state.form.allowed_hosts = "existing.test".into();
        state.form.allowed_origins = String::new();
        assert!(state.apply_url_suggestions());
        assert_eq!(
            state.form.allowed_hosts,
            "existing.test, mcp.example.test"
        );
        assert_eq!(
            state.form.allowed_origins,
            "https://mcp.example.test"
        );
        assert!(!state.apply_url_suggestions(), "idempotent");

        assert_eq!(
            host_suggestion_from_url("https://mcp.example.test:8443/mcp").as_deref(),
            Some("mcp.example.test:8443")
        );
        assert_eq!(format_host_port("::1", 38471), "[::1]:38471");
        assert_eq!(
            generated_access_url("::1", 38471, "loopback", ""),
            "http://[::1]:38471/mcp"
        );
        assert_eq!(generated_access_url("0.0.0.0", 38471, "vpn", ""), "");
        assert_eq!(
            generated_access_url("0.0.0.0", 38471, "vpn", "http://mcp.lan.test:8080/mcp"),
            "http://mcp.lan.test:8080/mcp"
        );
        assert_eq!(
            generated_access_url("127.0.0.1", 38471, "reverse_proxy", ""),
            ""
        );
        assert!(is_wildcard_host("0:0:0:0:0:0:0:0"));
        assert_eq!(
            generated_access_url("0:0:0:0:0:0:0:0", 38471, "vpn", ""),
            ""
        );
    }

    #[test]
    fn test_pre_validate_mirrors_backend_rules() {
        let mut state = SettingsState::new();
        assert!(state.form.pre_validate().is_ok());
        state.form.listen_host = "0.0.0.0".into();
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("plaintext_remote_forbidden"));
        state.form.network_mode = "vpn".into();
        assert!(state.form.pre_validate().is_ok());
        state.form.network_mode = "dev_plaintext".into();
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("plaintext_remote_forbidden"));
        state.form.dev_allow_plaintext_remote = true;
        assert!(state.form.pre_validate().is_ok());
        state.form.network_mode = "reverse_proxy".into();
        state.form.listen_host = "127.0.0.1".into();
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("external_url_required"));
        state.form.external_url = "http://mcp.example.test/mcp".into();
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("invalid_external_url"));
        state.form.external_url = "https://mcp.example.test/mcp".into();
        assert!(state.form.pre_validate().is_ok());
        state.form.listen_host = "192.168.1.10".into();
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("reverse_proxy_requires_loopback"));
        state.form.listen_host = "not-an-ip".into();
        state.form.network_mode = "loopback".into();
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("invalid_listen_host"));
        state.form.listen_host = "127.0.0.1".into();
        state.form.network_mode = "loopback".into();
        state.form.external_url = "ftp://bad".into();
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("invalid_external_url"));
    }

    #[test]
    fn test_apply_results_parse_local_url_and_pending_url() {
        let mut state = SettingsState::new();
        let settings = Settings {
            listen_host: "127.0.0.1".into(),
            listen_port: 38471,
            network_mode: "reverse_proxy".into(),
            external_url: "https://mcp.example.test/mcp".into(),
            ..Settings::default()
        };
        state
            .apply_get_result(&json!({
                "settings": settings,
                "url": "https://mcp.example.test/mcp",
                "local_url": "http://127.0.0.1:38471/mcp",
                "listen_addr": "127.0.0.1:38471"
            }))
            .expect("apply get");
        assert_eq!(state.local_url, "http://127.0.0.1:38471/mcp");
        assert_eq!(state.effective_url(), "https://mcp.example.test/mcp");
        assert_eq!(state.form.external_url, "https://mcp.example.test/mcp");

        let pending = Settings {
            listen_host: "0.0.0.0".into(),
            listen_port: 38471,
            network_mode: "vpn".into(),
            external_url: String::new(),
            ..Settings::default()
        };
        state
            .apply_get_result(&json!({
                "settings": pending,
                "url": "",
                "local_url": "http://0.0.0.0:38471/mcp",
                "listen_addr": "0.0.0.0:38471"
            }))
            .expect("apply get pending");
        assert_eq!(state.effective_url(), "");
        assert!(state.form.url_preview().pending);
        state
            .apply_update_result(&json!({
                "settings": pending,
                "url": "",
                "local_url": "http://0.0.0.0:38471/mcp",
                "listen_addr": "0.0.0.0:38471"
            }))
            .expect("apply update pending");
        let last = state.last_result.as_deref().unwrap();
        assert!(last.contains("未设置可复制的外部接入 URL"), "{last}");
        assert!(last.contains("0.0.0.0:38471"), "{last}");
    }

    #[test]
    fn chain_preview_uses_short_placeholder_for_empty_url() {
        let mut state = SettingsState::new();
        state.form.listen_port = "38999".into();
        state.apply_network_mode("reverse_proxy");
        let text = state.form.chain_preview_text();
        assert!(text.contains("外部接入 URL 待配置"), "{text}");
        assert!(!text.contains("未设置可复制的外部接入 URL"), "{text}");
        assert!(text.contains("http://127.0.0.1:38999/mcp"), "{text}");
        state.form.external_url = "https://mcp.example.test/mcp".into();
        let text = state.form.chain_preview_text();
        assert!(text.contains("外部接入 URL https://mcp.example.test/mcp"), "{text}");
        assert!(!text.contains("待配置"), "{text}");
    }

    fn type_host(form: &mut SettingsForm, text: &str) {
        for ch in text.chars() {
            let s = ch.to_string();
            form.apply_listen_host_key(&s, Some(&s));
        }
    }

    fn clear_host(form: &mut SettingsForm) {
        while !form.listen_host.is_empty() {
            form.apply_listen_host_key("backspace", None);
        }
    }

    #[test]
    fn test_listen_host_load_matches_presets_and_echoes_custom_ip() {
        let mut state = SettingsState::new();
        for (saved, expect_mode, expect_host) in [
            (" 0.0.0.0 ", ListenHostSelection::Preset, "0.0.0.0"),
            ("::", ListenHostSelection::Preset, "::"),
            ("127.0.0.1", ListenHostSelection::Preset, "127.0.0.1"),
            ("::1", ListenHostSelection::Custom, "::1"),
            ("192.168.1.8", ListenHostSelection::Custom, "192.168.1.8"),
        ] {
            let settings = Settings {
                listen_host: saved.into(),
                ..Settings::default()
            };
            state
                .apply_get_result(&json!({
                    "settings": settings,
                    "url": "",
                    "listen_addr": ""
                }))
                .expect("apply get");
            assert_eq!(state.form.listen_host_mode, expect_mode, "mode for {saved:?}");
            assert_eq!(state.form.listen_host, expect_host, "host for {saved:?}");
            let expected_draft = (expect_mode == ListenHostSelection::Custom)
                .then(|| expect_host.to_string());
            assert_eq!(
                state.form.custom_listen_host, expected_draft,
                "draft for {saved:?}"
            );
            assert!(!state.form.host_select_all);
        }
    }

    #[test]
    fn test_custom_host_first_fill_select_all_and_draft_retention() {
        let mut state = SettingsState::new();
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Preset);
        assert_eq!(state.form.listen_host, "127.0.0.1");

        // First switch to custom: seeds the current preset, selects all so the
        // very next typed character replaces it.
        assert!(state.choose_custom_listen_host());
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert_eq!(state.form.listen_host, "127.0.0.1");
        assert_eq!(state.form.custom_listen_host.as_deref(), Some("127.0.0.1"));
        assert!(state.form.host_select_all);
        assert!(state.form.apply_listen_host_key("1", Some("1")));
        assert_eq!(state.form.listen_host, "1");
        assert!(!state.form.host_select_all);
        type_host(&mut state.form, "92.168.1.8");
        assert_eq!(state.form.listen_host, "192.168.1.8");
        assert_eq!(state.form.custom_listen_host.as_deref(), Some("192.168.1.8"));

        // Preset -> custom restores draft B (not A, not the preset).
        assert!(state.choose_listen_host_preset("0.0.0.0"));
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Preset);
        assert_eq!(state.form.listen_host, "0.0.0.0");
        assert_eq!(state.form.custom_listen_host.as_deref(), Some("192.168.1.8"));
        assert!(!state.form.host_select_all);
        assert!(state.choose_custom_listen_host());
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert_eq!(state.form.listen_host, "192.168.1.8");
        assert!(!state.form.host_select_all);

        // Empty / unfinished custom draft is restored too.
        clear_host(&mut state.form);
        assert_eq!(state.form.listen_host, "");
        assert_eq!(state.form.custom_listen_host.as_deref(), Some(""));
        assert!(state.choose_listen_host_preset("127.0.0.1"));
        assert!(state.choose_custom_listen_host());
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert_eq!(state.form.listen_host, "");
        assert_eq!(state.form.custom_listen_host.as_deref(), Some(""));

        // Typing exactly a preset value stays in custom mode until save.
        type_host(&mut state.form, "127.0.0.1");
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert_eq!(state.form.listen_host, "127.0.0.1");
        state
            .apply_update_result(&json!({
                "settings": Settings::default(),
                "url": "http://127.0.0.1:38471/mcp",
                "listen_addr": "127.0.0.1:38471"
            }))
            .expect("apply update");
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Preset);
        assert_eq!(state.form.listen_host, "127.0.0.1");
        assert_eq!(state.form.custom_listen_host, None);

        // Re-selecting custom while already custom is a no-op.
        assert!(state.choose_custom_listen_host());
        assert!(state.form.host_select_all);
        assert!(!state.form.select_custom_listen_host());
        assert!(state.form.host_select_all);
    }

    #[test]
    fn test_hidden_custom_draft_does_not_block_preset() {
        let mut state = SettingsState::new();
        state.choose_custom_listen_host();
        type_host(&mut state.form, "bad");

        // Hidden invalid draft blocks while custom is active.
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("invalid_listen_host"));
        assert!(state.form.to_patch().is_err());

        // Switching to a preset uses only the preset for preview/validation/patch.
        assert!(state.choose_listen_host_preset("127.0.0.1"));
        assert!(state.form.pre_validate().is_ok());
        assert_eq!(
            state.form.url_preview().local_url,
            "http://127.0.0.1:38471/mcp"
        );
        let patch = state.form.to_patch().expect("preset patch");
        assert_eq!(patch["listen_host"], "127.0.0.1");

        // Restoring the invalid custom draft blocks saving again.
        assert!(state.choose_custom_listen_host());
        assert_eq!(state.form.listen_host, "bad");
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("invalid_listen_host"));

        // Empty custom value blocks.
        clear_host(&mut state.form);
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("监听地址不能为空"));
        assert!(state.form.to_patch().is_err());

        // Mode-incompatible preset (0.0.0.0 in loopback) blocks too.
        assert!(state.choose_listen_host_preset("0.0.0.0"));
        assert!(state
            .form
            .pre_validate()
            .unwrap_err()
            .contains("plaintext_remote_forbidden"));
        assert!(state.form.to_patch().is_err());
    }

    #[test]
    fn test_address_switch_preserves_fields_and_mode_switch_syncs_host() {
        let mut state = SettingsState::new();
        state.form.listen_port = "38999".into();
        state.form.external_url = "https://mcp.example.test/mcp".into();
        state.form.allowed_hosts = "a.test".into();
        state.form.allowed_origins = "https://a.test".into();
        state.form.network_mode = "vpn".into();
        state.form.dev_allow_plaintext_remote = true;

        assert!(state.choose_listen_host_preset("0.0.0.0"));
        assert_eq!(state.form.listen_host, "0.0.0.0");
        assert!(state.choose_custom_listen_host());
        type_host(&mut state.form, "192.168.1.10");
        assert_eq!(
            state.form.listen_host_mode,
            ListenHostSelection::Custom
        );
        assert_eq!(state.form.listen_host, "192.168.1.10");
        // Address selection never touches unrelated draft fields.
        assert_eq!(state.form.listen_port, "38999");
        assert_eq!(state.form.external_url, "https://mcp.example.test/mcp");
        assert_eq!(state.form.allowed_hosts, "a.test");
        assert_eq!(state.form.allowed_origins, "https://a.test");
        assert_eq!(state.form.network_mode, "vpn");
        assert!(state.form.dev_allow_plaintext_remote);
        assert!(state.mode_changes.is_empty());

        // Active network-mode switches keep the original linkage and sync the
        // dropdown: a non-preset host stays custom.
        assert!(state.apply_network_mode("vpn"));
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert_eq!(state.form.listen_host, "192.168.1.10");
        assert_eq!(state.form.allowed_hosts, "192.168.1.10:38999");

        assert!(state.apply_network_mode("loopback"));
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Preset);
        assert_eq!(state.form.listen_host, "127.0.0.1");

        // A custom host under vpn/dev linkage that becomes loopback on mode
        // switch lands on the preset option.
        state.form.network_mode = "vpn".into();
        state.form.listen_host = "192.168.50.5".into();
        state.form.sync_listen_host_selection();
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert_eq!(state.form.custom_listen_host.as_deref(), Some("192.168.50.5"));
        assert!(state.apply_network_mode("reverse_proxy"));
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Preset);
        assert_eq!(state.form.listen_host, "127.0.0.1");

        // Dropdown open state closes on selection and loads.
        state.toggle_listen_host_dropdown();
        assert!(state.listen_host_dropdown_open);
        assert!(state.choose_listen_host_preset("::"));
        assert!(!state.listen_host_dropdown_open);
        state.toggle_listen_host_dropdown();
        assert!(state.listen_host_dropdown_open);
        state
            .apply_get_result(&json!({
                "settings": Settings {
                    listen_host: "::".into(),
                    ..Settings::default()
                },
                "url": "",
                "listen_addr": ""
            }))
            .expect("apply get");
        assert!(!state.listen_host_dropdown_open);
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Preset);
    }

    #[test]
    fn replace_listen_host_range_syncs_draft_and_clears_select_all() {
        let mut state = SettingsState::new();
        assert!(state.choose_custom_listen_host());
        assert!(state.form.host_select_all);
        assert_eq!(state.form.listen_host, "127.0.0.1");
        assert!(state
            .form
            .replace_listen_host_range(0..state.form.listen_host.len(), "192.168.1.8"));
        assert_eq!(state.form.listen_host, "192.168.1.8");
        assert_eq!(state.form.custom_listen_host.as_deref(), Some("192.168.1.8"));
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert!(!state.form.host_select_all);
        assert_eq!(state.form.host_cursor, 11);

        // Range replacement in the middle (e.g. IME commit) updates both
        // buffers and moves the painted byte cursor after the insertion.
        assert!(state.form.replace_listen_host_range(3..3, "中"));
        assert_eq!(state.form.listen_host, "192中.168.1.8");
        assert_eq!(state.form.custom_listen_host.as_deref(), Some("192中.168.1.8"));
        assert_eq!(state.form.host_cursor, 6);

        // Replacing with a preset value still keeps custom mode.
        assert!(state
            .form
            .replace_listen_host_range(0..state.form.listen_host.len(), "127.0.0.1"));
        assert_eq!(state.form.listen_host_mode, ListenHostSelection::Custom);
        assert_eq!(state.form.custom_listen_host.as_deref(), Some("127.0.0.1"));
    }

    #[test]
    fn test_host_select_all_cleared_by_pointer_cursor_updates_kept_by_select_all() {
        // A fresh custom-first-fill arms whole-box select-all.
        let mut pointer = SettingsState::new();
        assert!(pointer.choose_custom_listen_host());
        assert!(pointer.form.host_select_all);
        let end = pointer.form.host_cursor;
        assert_eq!(end, "127.0.0.1".len());

        // Cmd+A is a shared-overlay selection action: the view updates its
        // FieldEdit selection and never calls this model setter, so the
        // first-fill flag stays set (covered end-to-end in UI acceptance).
        assert!(pointer.form.host_select_all);

        // New pointer operations (drag press, Shift+click, double-click)
        // route through set_listen_host_cursor. Even a same-position update
        // at the end must clear select-all and report a change.
        assert!(pointer.form.set_listen_host_cursor(end));
        assert!(!pointer.form.host_select_all);
        assert_eq!(pointer.form.host_cursor, end);
        assert_eq!(pointer.form.listen_host, "127.0.0.1");

        // Drag press inside the value clears select-all and anchors there;
        // subsequent drag moves keep it cleared at the new cursor.
        let mut drag = SettingsState::new();
        assert!(drag.choose_custom_listen_host());
        assert!(drag.form.set_listen_host_cursor(1));
        assert!(!drag.form.host_select_all);
        assert_eq!(drag.form.host_cursor, 1);
        assert!(drag.form.set_listen_host_cursor(4));
        assert!(!drag.form.host_select_all);
        assert_eq!(drag.form.host_cursor, 4);

        // Shift+click and double-click expansions also clear select-all.
        let mut shift_click = SettingsState::new();
        assert!(shift_click.choose_custom_listen_host());
        assert!(shift_click.form.set_listen_host_cursor(4));
        assert!(!shift_click.form.host_select_all);
        let mut double_click = SettingsState::new();
        assert!(double_click.choose_custom_listen_host());
        assert!(double_click.form.set_listen_host_cursor(end));
        assert!(!double_click.form.host_select_all);
    }

    #[test]
    fn test_custom_host_full_ipv6_cursor_navigation_and_edit_position() {
        const FULL: &str = "2001:0db8:85a3:0000:0000:8a2e:0370:7334";
        let mut state = SettingsState::new();
        assert!(state.choose_custom_listen_host());
        assert!(state.form.host_select_all);
        type_host(&mut state.form, FULL);
        assert_eq!(state.form.listen_host, FULL);
        assert_eq!(state.form.custom_listen_host.as_deref(), Some(FULL));
        assert_eq!(state.form.host_cursor, FULL.len());
        assert!(!state.form.host_select_all);

        // Arrow/Home/End movement never truncates or rewrites the full value.
        assert!(state.form.apply_listen_host_key("left", None));
        assert_eq!(state.form.host_cursor, FULL.len() - 1);
        assert!(state.form.apply_listen_host_key("left", None));
        assert_eq!(state.form.host_cursor, FULL.len() - 2);
        assert_eq!(state.form.listen_host, FULL);
        assert!(state.form.apply_listen_host_key("home", None));
        assert_eq!(state.form.host_cursor, 0);
        assert!(!state.form.apply_listen_host_key("left", None));
        assert!(state.form.apply_listen_host_key("end", None));
        assert_eq!(state.form.host_cursor, FULL.len());
        assert!(!state.form.apply_listen_host_key("right", None));
        assert_eq!(state.form.listen_host, FULL);

        // Editing happens at the caret; deleting the inserted char restores
        // the complete IPv6 unchanged.
        assert!(state.form.apply_listen_host_key("home", None));
        assert!(state.form.apply_listen_host_key("2", Some("2")));
        assert_eq!(state.form.listen_host, format!("2{FULL}"));
        assert_eq!(state.form.host_cursor, 1);
        assert!(state.form.apply_listen_host_key("home", None));
        assert!(state.form.apply_listen_host_key("delete", None));
        assert_eq!(state.form.listen_host, FULL);
        assert_eq!(state.form.host_cursor, 0);
        assert!(state.form.apply_listen_host_key("end", None));
        assert!(state.form.apply_listen_host_key("backspace", None));
        assert_eq!(state.form.listen_host, &FULL[..FULL.len() - 1]);
        assert_eq!(state.form.host_cursor, FULL.len() - 1);
        assert!(state.form.apply_listen_host_key("4", Some("4")));
        assert_eq!(state.form.listen_host, FULL);
        assert_eq!(state.form.custom_listen_host.as_deref(), Some(FULL));

        // Click placement clears first-fill select-all and inserts at the
        // clicked byte boundary.
        let mut click = SettingsState::new();
        assert!(click.choose_custom_listen_host());
        assert!(click.form.host_select_all);
        assert!(click.form.set_listen_host_cursor(4));
        assert_eq!(click.form.host_cursor, 4);
        assert!(!click.form.host_select_all);
        assert!(click.form.apply_listen_host_key("x", Some("x")));
        assert_eq!(click.form.listen_host, "127.x0.0.1");
        assert_eq!(click.form.host_cursor, 5);

        // Cursor movement with select-all active clears the selection and
        // moves to the corresponding edge without changing the value.
        let mut selected = SettingsState::new();
        assert!(selected.choose_custom_listen_host());
        assert!(selected.form.apply_listen_host_key("left", None));
        assert!(!selected.form.host_select_all);
        assert_eq!(selected.form.host_cursor, 0);
        assert_eq!(selected.form.listen_host, "127.0.0.1");

        // UTF-8 edits stay on char boundaries.
        let mut utf8 = SettingsState::new();
        assert!(utf8.choose_custom_listen_host());
        utf8.form.listen_host = "a中b".into();
        utf8.form.custom_listen_host = Some("a中b".into());
        utf8.form.host_cursor = 0;
        assert!(utf8.form.set_listen_host_cursor(2));
        assert_eq!(utf8.form.host_cursor, 1);
        assert!(utf8.form.apply_listen_host_key("right", None));
        assert_eq!(utf8.form.host_cursor, 4);
        assert!(utf8.form.apply_listen_host_key("backspace", None));
        assert_eq!(utf8.form.listen_host, "ab");
    }

    #[test]
    fn test_loopback_port_change_refreshes_auto_loopback_whitelists() {
        let mut state = SettingsState::new();
        let mut settings = Settings::default();
        settings.allowed_hosts = parse_list_text(&loopback_host_suggestions(38471));
        settings.allowed_origins = parse_list_text(&loopback_origin_suggestions(38471));
        settings.allowed_origins.push("https://custom.example".into());
        state
            .apply_get_result(&json!({
                "settings": settings,
                "url": "http://127.0.0.1:38471/mcp",
                "listen_addr": "127.0.0.1:38471"
            }))
            .expect("apply get");

        state.form.listen_port = "38473".into();
        let patch = state.build_update_params().expect("patch");
        let hosts: Vec<&str> = patch["allowed_hosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let origins: Vec<&str> = patch["allowed_origins"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for expected in ["localhost:38473", "127.0.0.1:38473", "[::1]:38473"] {
            assert!(hosts.contains(&expected), "hosts={hosts:?}");
        }
        for expected in [
            "http://localhost:38473",
            "http://127.0.0.1:38473",
            "http://[::1]:38473",
        ] {
            assert!(origins.contains(&expected), "origins={origins:?}");
        }
        assert!(
            origins.contains(&"https://custom.example"),
            "custom origin must be preserved: {origins:?}"
        );
        assert!(
            !hosts.iter().any(|h| h.ends_with(":38471")),
            "stale loopback hosts must be removed: {hosts:?}"
        );
        assert!(
            !origins.iter().any(|o| o.ends_with(":38471")),
            "stale loopback origins must be removed: {origins:?}"
        );

        // Non-loopback modes keep the operator's explicit whitelist unchanged.
        state.form.network_mode = "reverse_proxy".into();
        state.form.external_url = "https://mcp.example.test/mcp".into();
        state.form.allowed_origins = "https://mcp.example.test".into();
        let patch = state.build_update_params().expect("reverse proxy patch");
        assert_eq!(patch["allowed_origins"], json!(["https://mcp.example.test"]));
    }
}
