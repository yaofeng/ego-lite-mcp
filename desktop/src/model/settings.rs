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

pub const NETWORK_MODES: [&str; 4] = ["loopback", "vpn", "reverse_proxy", "dev_plaintext"];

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub listen_host: String,
    pub listen_port: u32,
    pub network_mode: String,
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
    pub listen_port: String,
    pub network_mode: String,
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
        Self {
            listen_host: s.listen_host.clone(),
            listen_port: s.listen_port.to_string(),
            network_mode: s.network_mode.clone(),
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

    fn parse_num<T: std::str::FromStr>(label: &str, text: &str) -> Result<T, String> {
        text.trim()
            .parse::<T>()
            .map_err(|_| format!("invalid_params: {label} 不是有效数字（{}）", text.trim()))
    }

    pub fn to_patch(&self) -> Result<Value, String> {
        let host = self.listen_host.trim();
        if host.is_empty() {
            return Err("invalid_listen_host: 监听地址不能为空".into());
        }
        if !NETWORK_MODES.contains(&self.network_mode.as_str()) {
            return Err(format!("invalid_network_mode: 未知网络模式 {}", self.network_mode));
        }
        if !["session_cache", "persistent", "none"].contains(&self.screenshot_storage.as_str()) {
            return Err(format!(
                "invalid_screenshot_storage: 未知截图存储模式 {}",
                self.screenshot_storage
            ));
        }
        let port: u32 = Self::parse_num("监听端口", &self.listen_port)?;
        if port == 0 || port > 65535 {
            return Err(format!("invalid_listen_port: 端口 {port} 超出 1..65535"));
        }
        let retention: i64 = Self::parse_num("保留期", &self.retention_days)?;
        if !(1..=365).contains(&retention) {
            return Err(format!("invalid_retention_days: 保留期 {retention} 超出 1..365"));
        }
        Ok(json!({
            "listen_host": host,
            "listen_port": port,
            "network_mode": self.network_mode,
            "dev_allow_plaintext_remote": self.dev_allow_plaintext_remote,
            "allowed_hosts": parse_list_text(&self.allowed_hosts),
            "allowed_origins": parse_list_text(&self.allowed_origins),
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
    pub listen_addr: String,
    pub loaded: bool,
    pub last_result: Option<String>,
    pub error: Option<String>,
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
        self.form = SettingsForm::from_settings(&settings);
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
        self.form = SettingsForm::from_settings(&settings);
        self.current = Some(settings);
        self.url = url.clone();
        self.listen_addr = listen_addr.clone();
        self.loaded = true;
        self.error = None;
        self.last_result = Some(format!("已保存并生效：{url}（监听 {listen_addr}）"));
        Ok(())
    }

    pub fn risk(&self) -> NetworkRisk {
        network_mode_risk(&self.form.network_mode)
    }

    pub fn effective_url(&self) -> String {
        if !self.url.is_empty() {
            return self.url.clone();
        }
        self.current
            .as_ref()
            .map(|s| {
                let host = if s.listen_host == "0.0.0.0" || s.listen_host == "::" {
                    "127.0.0.1".to_string()
                } else {
                    s.listen_host.clone()
                };
                format!("http://{}:{}/mcp", host, s.listen_port)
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
                "仅监听回环地址（如 127.0.0.1），只有本机进程可访问 MCP 服务。",
            ),
            (
                "vpn",
                RiskLevel::Warning,
                "注意",
                "中风险：VPN/内网明文",
                "服务将监听非回环地址且使用明文 HTTP；请确保仅在可信 VPN 或内网内可达，并用防火墙限制来源。",
            ),
            (
                "reverse_proxy",
                RiskLevel::Warning,
                "注意",
                "中风险：HTTPS 反向代理",
                "服务只监听回环地址；请在反向代理终止 TLS（HTTPS），转发 Authorization 与 MCP-Protocol-Version，并限制代理来源。",
            ),
            (
                "dev_plaintext",
                RiskLevel::Danger,
                "高风险",
                "高风险：局域网明文开发模式",
                "仅供开发测试：非回环地址上的明文 HTTP，任何能访问该地址的设备都可能连接；切勿在生产环境使用。",
            ),
        ];
        for (mode, level, label, title, body) in cases {
            let risk = network_mode_risk(mode);
            assert_eq!(risk.mode, mode);
            assert_eq!(risk.level, level, "level for {mode}");
            assert_eq!(risk.level.label(), label, "label for {mode}");
            assert_eq!(risk.title, title, "title for {mode}");
            assert_eq!(risk.body, body, "body for {mode}");
        }
        let unknown = network_mode_risk("bogus");
        assert_eq!(unknown.level, RiskLevel::Danger);
        assert_eq!(unknown.title, "未知网络模式");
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
}