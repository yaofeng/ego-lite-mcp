//! 内网穿透 (embedded frps server) state model.
//!
//! Separate draft / applied configuration, multiple manually configured frpc
//! external access addresses, one-time frps token display, service/client
//! snapshots and confirmation flows. Platform independent so the GPUI views
//! and unit tests share the same validation and request builders.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::overview::StatusTone;

pub const FRP_DEFAULT_LISTEN_HOST: &str = "127.0.0.1";
pub const FRP_DEFAULT_LISTEN_PORT: u32 = 7000;
pub const FRP_MAX_LABEL_LEN: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FrpTabs {
    #[default]
    Services,
    Clients,
    Config,
}

impl FrpTabs {
    pub const ALL: [FrpTabs; 3] = [FrpTabs::Services, FrpTabs::Clients, FrpTabs::Config];

    pub fn id(&self) -> &'static str {
        match self {
            FrpTabs::Services => "services",
            FrpTabs::Clients => "clients",
            FrpTabs::Config => "config",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            FrpTabs::Services => "接入服务",
            FrpTabs::Clients => "客户端",
            FrpTabs::Config => "服务端配置",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrpAddressField {
    Label,
    Host,
    Port,
}

impl FrpAddressField {
    pub const ALL: [FrpAddressField; 3] = [
        FrpAddressField::Label,
        FrpAddressField::Host,
        FrpAddressField::Port,
    ];

    pub fn key(&self) -> &'static str {
        match self {
            FrpAddressField::Label => "label",
            FrpAddressField::Host => "host",
            FrpAddressField::Port => "port",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrpFormError {
    pub field: String,
    pub message: String,
}

impl FrpFormError {
    fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for FrpFormError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for FrpFormError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrpConfirm {
    Apply { start: bool },
    Restart,
    Stop,
    RestoreAndStart,
}

impl FrpConfirm {
    pub fn title(&self) -> &'static str {
        match self {
            FrpConfirm::Apply { .. } => "确认应用服务端配置？",
            FrpConfirm::Restart => "确认重启 frps？",
            FrpConfirm::Stop => "确认停止 frps？",
            FrpConfirm::RestoreAndStart => "恢复上次可用配置并启动？",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            FrpConfirm::Apply { .. } => "apply",
            FrpConfirm::Restart => "restart",
            FrpConfirm::Stop => "stop",
            FrpConfirm::RestoreAndStart => "restore",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ExternalAddress {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: u32,
    pub enabled: bool,
}

impl ExternalAddress {
    pub fn display_label(&self) -> String {
        if self.label.trim().is_empty() {
            format!("{}:{}", self.host, self.port)
        } else {
            self.label.trim().to_string()
        }
    }

    pub fn entry(&self) -> String {
        let host = self.host.trim();
        if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{}", self.port)
        } else {
            format!("{host}:{}", self.port)
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct FrpPublicConfig {
    pub listen_host: String,
    pub listen_port: u32,
    pub proxy_bind_host: String,
    pub token_configured: bool,
    pub tls_force: bool,
    pub allowed_ports: String,
    pub http_port: u32,
    pub https_port: u32,
    pub external_addresses: Vec<ExternalAddress>,
}

impl FrpPublicConfig {
    pub fn effective_addresses(&self) -> Vec<&ExternalAddress> {
        self.external_addresses
            .iter()
            .filter(|a| a.enabled && !a.host.trim().is_empty())
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
pub struct FrpProxyView {
    pub name: String,
    #[serde(rename = "type")]
    pub proxy_type: String,
    pub entry: String,
    pub entry_available: bool,
    pub private: bool,
    pub remote_port: u32,
    pub domains: Vec<String>,
    pub client_id: String,
    pub client_key: String,
    pub client_online: bool,
    pub client_known: bool,
    pub state: String,
    pub registered: bool,
    pub last_start_at: i64,
    pub last_close_at: i64,
    pub conns: i64,
    pub today_traffic_in: i64,
    pub today_traffic_out: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
pub struct FrpClientView {
    pub key: String,
    pub name: String,
    pub user: String,
    pub client_id: String,
    pub run_id: String,
    pub hostname: String,
    pub version: String,
    pub client_ip: String,
    pub wire_protocol: String,
    pub online: bool,
    pub first_connected_at: i64,
    pub last_connected_at: i64,
    pub disconnected_at: i64,
    pub registered: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
pub struct FrpMetricsView {
    pub online_clients: u32,
    pub registered_proxies: u32,
    pub offline_proxies: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
pub struct FrpEventView {
    pub at: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
struct FrpStateView {
    status: String,
    running: bool,
    dirty: bool,
    applied: Option<FrpPublicConfig>,
    draft: FrpPublicConfig,
    token_configured: bool,
    token_masked: String,
    version: String,
    started_at: String,
    last_error: String,
    snapshot_at: String,
    stale: bool,
    snapshot_error: String,
    proxies: Vec<FrpProxyView>,
    clients: Vec<FrpClientView>,
    metrics: FrpMetricsView,
    events: Vec<FrpEventView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressForm {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: String,
    pub enabled: bool,
}

impl AddressForm {
    pub fn from_address(addr: &ExternalAddress) -> Self {
        Self {
            id: addr.id.clone(),
            label: addr.label.clone(),
            host: addr.host.clone(),
            port: addr.port.to_string(),
            enabled: addr.enabled,
        }
    }

    pub fn empty() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            host: String::new(),
            port: String::new(),
            enabled: true,
        }
    }

    pub fn field_text(&self, field: FrpAddressField) -> &str {
        match field {
            FrpAddressField::Label => &self.label,
            FrpAddressField::Host => &self.host,
            FrpAddressField::Port => &self.port,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrpForm {
    pub listen_host: String,
    pub listen_port: String,
    pub proxy_bind_host: String,
    pub tls_force: bool,
    pub allowed_ports: String,
    pub http_port: String,
    pub https_port: String,
    pub external_addresses: Vec<AddressForm>,
}

impl Default for FrpForm {
    fn default() -> Self {
        Self {
            listen_host: FRP_DEFAULT_LISTEN_HOST.to_string(),
            listen_port: FRP_DEFAULT_LISTEN_PORT.to_string(),
            proxy_bind_host: FRP_DEFAULT_LISTEN_HOST.to_string(),
            tls_force: true,
            allowed_ports: String::new(),
            http_port: String::new(),
            https_port: String::new(),
            external_addresses: Vec::new(),
        }
    }
}

impl FrpForm {
    pub fn from_config(cfg: &FrpPublicConfig) -> Self {
        Self {
            listen_host: cfg.listen_host.clone(),
            listen_port: if cfg.listen_port > 0 {
                cfg.listen_port.to_string()
            } else {
                String::new()
            },
            proxy_bind_host: cfg.proxy_bind_host.clone(),
            tls_force: cfg.tls_force,
            allowed_ports: cfg.allowed_ports.clone(),
            http_port: if cfg.http_port > 0 {
                cfg.http_port.to_string()
            } else {
                String::new()
            },
            https_port: if cfg.https_port > 0 {
                cfg.https_port.to_string()
            } else {
                String::new()
            },
            external_addresses: cfg
                .external_addresses
                .iter()
                .map(AddressForm::from_address)
                .collect(),
        }
    }

    fn parse_port(text: &str, field: &str, label: &str) -> Result<u32, FrpFormError> {
        let trimmed = text.trim();
        let port: u32 = trimmed
            .parse()
            .map_err(|_| FrpFormError::new(field, format!("{label}需为 1..65535 的整数")))?;
        if !(1..=65535).contains(&port) {
            return Err(FrpFormError::new(field, format!("{label}需为 1..65535 的整数")));
        }
        Ok(port)
    }

    fn parse_optional_port(text: &str, field: &str, label: &str) -> Result<u32, FrpFormError> {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed == "0" {
            return Ok(0);
        }
        Self::parse_port(trimmed, field, label)
    }

    pub fn validate(&self, require_applied_fields: bool) -> Result<(), FrpFormError> {
        let listen_host = self.listen_host.trim();
        if listen_host.is_empty() {
            return Err(FrpFormError::new(
                "listen_host",
                "frps 接入监听地址不能为空",
            ));
        }
        let listen_ip: std::net::IpAddr = listen_host.parse().map_err(|_| {
            FrpFormError::new("listen_host", "frps 接入监听地址不是有效的 IP 地址")
        })?;
        if listen_ip.is_unspecified() {
            return Err(FrpFormError::new(
                "listen_host",
                "不能使用通配地址，请明确选择本机网卡地址",
            ));
        }
        let listen_port = Self::parse_port(&self.listen_port, "listen_port", "frpc 接入端口")?;
        let proxy_host = if self.proxy_bind_host.trim().is_empty() {
            listen_host
        } else {
            self.proxy_bind_host.trim()
        };
        let proxy_ip: std::net::IpAddr = proxy_host
            .parse()
            .map_err(|_| FrpFormError::new("proxy_bind_host", "代理监听地址不是有效的 IP 地址"))?;
        if proxy_ip.is_unspecified() {
            return Err(FrpFormError::new(
                "proxy_bind_host",
                "代理监听地址不能使用通配地址，请明确选择本机网卡地址",
            ));
        }
        let http_port = Self::parse_optional_port(&self.http_port, "http_port", "HTTP 入口端口")?;
        let https_port =
            Self::parse_optional_port(&self.https_port, "https_port", "HTTPS 入口端口")?;
        if http_port > 0 && http_port == listen_port {
            return Err(FrpFormError::new(
                "http_port",
                format!("监听端口冲突：listen_port 与 http_port 同为 {http_port}"),
            ));
        }
        if https_port > 0 && https_port == listen_port {
            return Err(FrpFormError::new(
                "https_port",
                format!("监听端口冲突：listen_port 与 https_port 同为 {https_port}"),
            ));
        }
        if http_port > 0 && http_port == https_port {
            return Err(FrpFormError::new(
                "https_port",
                format!("监听端口冲突：http_port 与 https_port 同为 {https_port}"),
            ));
        }
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        if !self.allowed_ports.trim().is_empty() {
            for part in self.allowed_ports.split(',') {
                let p = part.trim();
                if p.is_empty() {
                    return Err(FrpFormError::new("allowed_ports", "端口列表包含空项"));
                }
                let (start, end) = if let Some((a, b)) = p.split_once('-') {
                    if b.contains('-') {
                        return Err(FrpFormError::new(
                            "allowed_ports",
                            format!("端口范围 {p:?} 格式错误，应为 起始-结束"),
                        ));
                    }
                    let start: u32 = a.trim().parse().map_err(|_| {
                        FrpFormError::new("allowed_ports", format!("端口范围 {p:?} 不是有效数字"))
                    })?;
                    let end: u32 = b.trim().parse().map_err(|_| {
                        FrpFormError::new("allowed_ports", format!("端口范围 {p:?} 不是有效数字"))
                    })?;
                    (start, end)
                } else {
                    let port: u32 = p.parse().map_err(|_| {
                        FrpFormError::new("allowed_ports", format!("端口 {p:?} 不是有效数字"))
                    })?;
                    (port, port)
                };
                if start < 1 || end > 65535 || start > end {
                    return Err(FrpFormError::new(
                        "allowed_ports",
                        format!("端口范围 {p:?} 超出范围 1..65535 或起始大于结束"),
                    ));
                }
                ranges.push((start, end));
            }
            let check_port = |field: &str, port: u32| -> Result<(), FrpFormError> {
                if port > 0 && ranges.iter().any(|(s, e)| port >= *s && port <= *e) {
                    return Err(FrpFormError::new(
                        "allowed_ports",
                        format!("允许映射的端口范围包含监听端口 {field}={port}"),
                    ));
                }
                Ok(())
            };
            check_port("listen_port", listen_port)?;
            check_port("http_port", http_port)?;
            check_port("https_port", https_port)?;
        } else if require_applied_fields {
            return Err(FrpFormError::new(
                "allowed_ports",
                "请填写允许映射的端口范围，例如 6000-6100",
            ));
        }
        let mut seen = std::collections::HashSet::new();
        for (i, addr) in self.external_addresses.iter().enumerate() {
            let base = format!("external_addresses[{i}]");
            let label = addr.label.trim();
            if label.chars().count() > FRP_MAX_LABEL_LEN {
                return Err(FrpFormError::new(
                    format!("{base}.label"),
                    format!("接入地址名称不能超过 {FRP_MAX_LABEL_LEN} 个字符"),
                ));
            }
            let host = addr.host.trim();
            if host.is_empty() {
                return Err(FrpFormError::new(
                    format!("{base}.host"),
                    "接入地址主机名不能为空",
                ));
            }
            if host.contains("://")
                || host
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '/' | '\\' | '@'))
            {
                return Err(FrpFormError::new(
                    format!("{base}.host"),
                    format!("接入地址主机名 {host:?} 无效"),
                ));
            }
            let normalized_host = host.trim_start_matches('[').trim_end_matches(']');
            if normalized_host.parse::<std::net::IpAddr>().is_err() && !valid_hostname(normalized_host)
            {
                return Err(FrpFormError::new(
                    format!("{base}.host"),
                    format!("接入地址主机名 {host:?} 无效"),
                ));
            }
            let port = Self::parse_port(&addr.port, &format!("{base}.port"), "接入地址端口")?;
            let key = format!("{}:{port}", normalized_host.to_lowercase());
            if !seen.insert(key.clone()) {
                return Err(FrpFormError::new(
                    base,
                    format!("接入地址 {key} 重复"),
                ));
            }
        }
        Ok(())
    }

    pub fn to_params(&self) -> Result<Value, FrpFormError> {
        self.validate(false)?;
        let listen_port = Self::parse_port(&self.listen_port, "listen_port", "frpc 接入端口")?;
        let http_port = Self::parse_optional_port(&self.http_port, "http_port", "HTTP 入口端口")?;
        let https_port =
            Self::parse_optional_port(&self.https_port, "https_port", "HTTPS 入口端口")?;
        let mut addresses = Vec::with_capacity(self.external_addresses.len());
        for (i, addr) in self.external_addresses.iter().enumerate() {
            let port = Self::parse_port(
                &addr.port,
                &format!("external_addresses[{i}].port"),
                "接入地址端口",
            )?;
            addresses.push(ExternalAddress {
                id: addr.id.trim().to_string(),
                label: addr.label.trim().to_string(),
                host: addr.host.trim().to_string(),
                port,
                enabled: addr.enabled,
            });
        }
        Ok(json!({
            "listen_host": self.listen_host.trim(),
            "listen_port": listen_port,
            "proxy_bind_host": self.proxy_bind_host.trim(),
            "tls_force": self.tls_force,
            "allowed_ports": self.allowed_ports.trim(),
            "http_port": http_port,
            "https_port": https_port,
            "external_addresses": addresses,
        }))
    }
}

fn valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrpState {
    pub loaded: bool,
    pub status: String,
    pub running: bool,
    pub dirty: bool,
    pub applied: Option<FrpPublicConfig>,
    pub draft: FrpPublicConfig,
    pub token_configured: bool,
    pub token_masked: String,
    pub version: String,
    pub started_at: String,
    pub state_last_error: String,
    pub snapshot_at: String,
    pub stale: bool,
    pub snapshot_error: String,
    pub proxies: Vec<FrpProxyView>,
    pub clients: Vec<FrpClientView>,
    pub metrics: FrpMetricsView,
    pub events: Vec<FrpEventView>,
    pub form: FrpForm,
    pub form_dirty: bool,
    pub active_tab: FrpTabs,
    /// Per-tab collapse state for the history rows. Both default to collapsed,
    /// persist across tab switches and same-run refreshes, and reset when the
    /// history set is cleared or a new frps run replaces `started_at`.
    pub services_history_expanded: bool,
    pub clients_history_expanded: bool,
    pub one_time_token: Option<String>,
    pub apply_start: bool,
    pub pending_confirm: Option<FrpConfirm>,
    pub error: Option<String>,
    pub error_field: Option<String>,
    pub last_result: Option<String>,
}

impl Default for FrpState {
    fn default() -> Self {
        Self {
            loaded: false,
            status: "disabled".into(),
            running: false,
            dirty: false,
            applied: None,
            draft: FrpPublicConfig::default(),
            token_configured: false,
            token_masked: String::new(),
            version: String::new(),
            started_at: String::new(),
            state_last_error: String::new(),
            snapshot_at: String::new(),
            stale: false,
            snapshot_error: String::new(),
            proxies: Vec::new(),
            clients: Vec::new(),
            metrics: FrpMetricsView::default(),
            events: Vec::new(),
            form: FrpForm::default(),
            form_dirty: false,
            active_tab: FrpTabs::Services,
            services_history_expanded: false,
            clients_history_expanded: false,
            one_time_token: None,
            apply_start: true,
            pending_confirm: None,
            error: None,
            error_field: None,
            last_result: None,
        }
    }
}

impl FrpState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status_label(&self) -> &'static str {
        frp_status_label(&self.status)
    }

    pub fn status_tone(&self) -> StatusTone {
        frp_status_tone(&self.status)
    }

    pub fn is_first_enable(&self) -> bool {
        self.loaded && self.applied.is_none()
    }

    pub fn applied_summary(&self) -> String {
        match &self.applied {
            None => "尚未应用配置（内网穿透未启用）".to_string(),
            Some(cfg) => {
                let addrs = cfg.effective_addresses().len();
                format!(
                    "当前生效：监听 {}:{} · TLS {} · 允许端口 {} · 接入地址 {} 个",
                    if cfg.listen_host.is_empty() {
                        "?"
                    } else {
                        &cfg.listen_host
                    },
                    cfg.listen_port,
                    if cfg.tls_force { "仅 TLS" } else { "可选" },
                    if cfg.allowed_ports.trim().is_empty() {
                        "未设置"
                    } else {
                        cfg.allowed_ports.trim()
                    },
                    addrs
                )
            }
        }
    }

    pub fn apply_state_value(&mut self, value: &Value, sync_form: bool) -> Result<(), String> {
        let state_value = value.get("state").unwrap_or(value);
        let view: FrpStateView = serde_json::from_value(state_value.clone())
            .map_err(|e| format!("invalid frp state: {e}"))?;
        let previous_started_at = self.started_at.clone();
        self.loaded = true;
        self.status = if view.status.trim().is_empty() {
            "disabled".into()
        } else {
            view.status
        };
        self.running = view.running;
        self.dirty = view.dirty;
        self.applied = view.applied;
        self.draft = view.draft;
        self.token_configured = view.token_configured;
        self.token_masked = view.token_masked;
        self.version = view.version;
        self.started_at = view.started_at;
        self.state_last_error = view.last_error;
        self.snapshot_at = view.snapshot_at;
        self.stale = view.stale;
        self.snapshot_error = view.snapshot_error;
        self.proxies = view.proxies;
        self.clients = view.clients;
        self.metrics = view.metrics;
        self.events = view.events;
        // A new frps run invalidates the previous run's history set; collapse
        // both history sections so the next run starts from the default.
        let restarted = !previous_started_at.is_empty()
            && !self.started_at.is_empty()
            && previous_started_at != self.started_at;
        if restarted {
            self.services_history_expanded = false;
            self.clients_history_expanded = false;
        }
        // Once a page's history empties, hide its entry and reset to collapsed.
        if !self.proxies.iter().any(proxy_is_history) {
            self.services_history_expanded = false;
        }
        if !self.clients.iter().any(client_is_history) {
            self.clients_history_expanded = false;
        }
        if sync_form || !self.form_dirty {
            self.form = FrpForm::from_config(&self.draft);
            self.form_dirty = false;
        }
        Ok(())
    }

    pub fn apply_generate_token_result(&mut self, value: &Value) -> Result<(), String> {
        let token = value
            .get("token")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| "frp.generate_token response missing token".to_string())?
            .to_string();
        self.apply_state_value(value, false)?;
        self.one_time_token = Some(token);
        Ok(())
    }

    pub fn validate(&self, require_applied: bool) -> Result<(), FrpFormError> {
        if require_applied && !self.token_configured {
            return Err(FrpFormError::new(
                "token",
                "请先生成接入令牌 Token 再应用配置",
            ));
        }
        self.form.validate(require_applied)
    }

    pub fn form_params(&self) -> Result<Value, FrpFormError> {
        self.form.to_params()
    }

    pub fn on_form_edited(&mut self) {
        self.form_dirty = true;
        self.error = None;
        self.error_field = None;
    }

    pub fn field_text(&self, id: super::TextFieldId) -> Option<&str> {
        use super::TextFieldId;
        Some(match id {
            TextFieldId::FrpListenHost => &self.form.listen_host,
            TextFieldId::FrpListenPort => &self.form.listen_port,
            TextFieldId::FrpProxyBindHost => &self.form.proxy_bind_host,
            TextFieldId::FrpAllowedPorts => &self.form.allowed_ports,
            TextFieldId::FrpHttpPort => &self.form.http_port,
            TextFieldId::FrpHttpsPort => &self.form.https_port,
            _ => return None,
        })
    }

    pub fn edit_field(&mut self, id: super::TextFieldId, edit: impl FnOnce(&mut String)) {
        use super::TextFieldId;
        let buffer = match id {
            TextFieldId::FrpListenHost => &mut self.form.listen_host,
            TextFieldId::FrpListenPort => &mut self.form.listen_port,
            TextFieldId::FrpProxyBindHost => &mut self.form.proxy_bind_host,
            TextFieldId::FrpAllowedPorts => &mut self.form.allowed_ports,
            TextFieldId::FrpHttpPort => &mut self.form.http_port,
            TextFieldId::FrpHttpsPort => &mut self.form.https_port,
            _ => return,
        };
        edit(buffer);
        self.on_form_edited();
    }

    pub fn toggle_tls_force(&mut self) {
        self.form.tls_force = !self.form.tls_force;
        self.on_form_edited();
    }

    pub fn toggle_address_enabled(&mut self, index: usize) {
        if let Some(addr) = self.form.external_addresses.get_mut(index) {
            addr.enabled = !addr.enabled;
            self.on_form_edited();
        }
    }

    pub fn add_address(&mut self) {
        self.form.external_addresses.push(AddressForm::empty());
        self.on_form_edited();
    }

    pub fn remove_address(&mut self, index: usize) {
        if index < self.form.external_addresses.len() {
            self.form.external_addresses.remove(index);
            self.on_form_edited();
        }
    }

    pub fn address_text(&self, index: usize, field: FrpAddressField) -> String {
        self.form
            .external_addresses
            .get(index)
            .map(|a| a.field_text(field).to_string())
            .unwrap_or_default()
    }

    pub fn apply_address_key(
        &mut self,
        index: usize,
        field: FrpAddressField,
        key: &str,
        key_char: Option<&str>,
    ) -> bool {
        let Some(addr) = self.form.external_addresses.get_mut(index) else {
            return false;
        };
        let buffer = match field {
            FrpAddressField::Label => &mut addr.label,
            FrpAddressField::Host => &mut addr.host,
            FrpAddressField::Port => &mut addr.port,
        };
        let mut changed = false;
        match key {
            "backspace" => {
                if buffer.pop().is_some() {
                    changed = true;
                }
            }
            "enter" | "escape" | "tab" | "up" | "down" | "left" | "right" => {}
            _ => {
                if let Some(ch) = key_char {
                    if !ch.is_empty() && !ch.chars().any(|c| c.is_control()) {
                        buffer.push_str(ch);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.on_form_edited();
        }
        changed
    }

    /// Replace a UTF-8 byte range inside one external address input. Returns
    /// true when the text changed.
    pub fn replace_address_range(
        &mut self,
        index: usize,
        field: FrpAddressField,
        range: std::ops::Range<usize>,
        replacement: &str,
    ) -> bool {
        let Some(addr) = self.form.external_addresses.get_mut(index) else {
            return false;
        };
        let buffer = match field {
            FrpAddressField::Label => &mut addr.label,
            FrpAddressField::Host => &mut addr.host,
            FrpAddressField::Port => &mut addr.port,
        };
        let changed = crate::text_edit::replace_in_string(buffer, range, replacement);
        if changed {
            self.on_form_edited();
        }
        changed
    }

    pub fn field_has_error(&self, field: &str) -> bool {
        self.error_field.as_deref().is_some_and(|f| {
            f == field || f.starts_with(&format!("{field}[")) || f.starts_with(&format!("{field}."))
        })
    }

    pub fn address_error(&self, index: usize) -> Option<&str> {
        let prefix = format!("external_addresses[{index}]");
        self.error_field
            .as_deref()
            .filter(|f| *f == prefix || f.starts_with(&format!("{prefix}.")))
            .map(|_| self.error.as_deref().unwrap_or(""))
    }

    pub fn error_for(&self, field: &str) -> Option<&str> {
        if self.field_has_error(field) {
            self.error.as_deref()
        } else {
            None
        }
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.error_field = None;
        self.last_result = None;
    }

    pub fn set_error_with_field(
        &mut self,
        field: Option<String>,
        message: impl Into<String>,
    ) {
        self.error = Some(message.into());
        self.error_field = field;
        self.last_result = None;
    }

    /// User-facing error text for the workspace banner. The operation error
    /// and frps's last startup error usually describe the same cause; merge
    /// them into one message so the same failure is not shown twice, while
    /// preserving both the localized field error and the underlying reason.
    pub fn display_error(&self) -> Option<String> {
        let primary = self
            .error
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let last = self.state_last_error.trim();
        match (primary, last.is_empty()) {
            (Some(primary), false) if !primary.contains(last) => {
                Some(format!("{primary}；最近错误：{last}"))
            }
            (Some(primary), _) => Some(primary.to_string()),
            (None, false) => Some(format!("frps 最近错误：{last}")),
            (None, true) => None,
        }
    }

    pub fn take_one_time_token(&mut self) -> Option<String> {
        let token = self.one_time_token.take();
        if token.is_some() {
            self.last_result = Some("已复制 frpc 接入令牌并清除界面显示（仅显示一次）".into());
        }
        token
    }

    pub fn clear_one_time_token(&mut self) {
        if self.one_time_token.take().is_some() {
            self.last_result = Some("已关闭 frpc 接入令牌的一次性显示".into());
        }
    }

    pub fn current_proxies(&self) -> Vec<&FrpProxyView> {
        self.proxies
            .iter()
            .filter(|proxy| !proxy_is_history(proxy))
            .collect()
    }

    pub fn history_proxies(&self) -> Vec<&FrpProxyView> {
        self.proxies
            .iter()
            .filter(|proxy| proxy_is_history(proxy))
            .collect()
    }

    pub fn current_clients(&self) -> Vec<&FrpClientView> {
        self.clients
            .iter()
            .filter(|client| !client_is_history(client))
            .collect()
    }

    pub fn history_clients(&self) -> Vec<&FrpClientView> {
        self.clients
            .iter()
            .filter(|client| client_is_history(client))
            .collect()
    }

    pub fn set_services_history_expanded(&mut self, expanded: bool) {
        self.services_history_expanded = expanded;
    }

    pub fn set_clients_history_expanded(&mut self, expanded: bool) {
        self.clients_history_expanded = expanded;
    }

    pub fn toggle_services_history(&mut self) -> bool {
        self.services_history_expanded = !self.services_history_expanded;
        self.services_history_expanded
    }

    pub fn toggle_clients_history(&mut self) -> bool {
        self.clients_history_expanded = !self.clients_history_expanded;
        self.clients_history_expanded
    }

    pub fn proxy_client_name(&self, proxy: &FrpProxyView) -> String {
        if proxy.client_known {
            if let Some(c) = self.clients.iter().find(|c| c.key == proxy.client_key) {
                if !c.name.trim().is_empty() {
                    return c.name.clone();
                }
            }
        }
        if !proxy.client_id.trim().is_empty() {
            proxy.client_id.clone()
        } else {
            "—".to_string()
        }
    }

    pub fn client_proxy_names(&self, client: &FrpClientView) -> Vec<String> {
        self.proxies
            .iter()
            .filter(|p| p.client_key == client.key)
            .map(|p| p.name.clone())
            .collect()
    }
}

pub fn frp_status_label(status: &str) -> &'static str {
    match status {
        "disabled" | "" => "未启用",
        "starting" => "启动中",
        "running" => "运行中",
        "stopped" => "已停止",
        "failed" => "启动失败",
        _ => "未知",
    }
}

pub fn frp_status_tone(status: &str) -> StatusTone {
    match status {
        "running" => StatusTone::Success,
        "failed" => StatusTone::Danger,
        "starting" | "stopped" => StatusTone::Warning,
        _ => StatusTone::Neutral,
    }
}

pub fn proxy_state_label(proxy: &FrpProxyView) -> &'static str {
    match proxy.state.as_str() {
        "online" => "已注册",
        "offline" => "已下线",
        "registration_failed" | "failed" => "注册失败",
        _ => {
            if proxy.registered {
                "已注册"
            } else {
                "未知"
            }
        }
    }
}

pub fn proxy_state_tone(proxy: &FrpProxyView) -> StatusTone {
    match proxy_state_label(proxy) {
        "已注册" => StatusTone::Success,
        "注册失败" => StatusTone::Danger,
        "已下线" => StatusTone::Warning,
        _ => StatusTone::Neutral,
    }
}

pub fn proxy_protocol_label(proxy: &FrpProxyView) -> String {
    if proxy.proxy_type.trim().is_empty() {
        "—".to_string()
    } else {
        proxy.proxy_type.trim().to_uppercase()
    }
}

/// Services are grouped as history only when the proxy itself is offline.
/// Client disconnects and a zero connection count never take a service out of
/// the current section on their own.
pub fn proxy_is_history(proxy: &FrpProxyView) -> bool {
    proxy.state.trim() == "offline"
}

/// Clients are grouped as history only when they are disconnected after having
/// connected at least once in this frps run. Unknown clients stay current.
pub fn client_is_history(client: &FrpClientView) -> bool {
    !client.online && (client.first_connected_at > 0 || client.disconnected_at > 0)
}

pub fn client_state_label(client: &FrpClientView) -> &'static str {
    if client.online {
        "已连接"
    } else if client.first_connected_at > 0 || client.disconnected_at > 0 {
        "已断开"
    } else {
        "未知"
    }
}

pub fn client_state_tone(client: &FrpClientView) -> StatusTone {
    if client.online {
        StatusTone::Success
    } else if client.first_connected_at > 0 || client.disconnected_at > 0 {
        StatusTone::Neutral
    } else {
        StatusTone::Warning
    }
}

/// Format a Unix seconds timestamp as local HH:MM:SS using the supplied offset.
pub fn format_unix_hms(ts: i64, utc_offset_seconds: i64) -> String {
    if ts <= 0 {
        return "—".to_string();
    }
    let local = ts.saturating_add(utc_offset_seconds);
    let rem = local.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state() -> Value {
        json!({
            "state": {
                "status": "running",
                "running": true,
                "dirty": false,
                "applied": {
                    "listen_host": "127.0.0.1",
                    "listen_port": 7000,
                    "proxy_bind_host": "127.0.0.1",
                    "token_configured": true,
                    "tls_force": true,
                    "allowed_ports": "6000-6100",
                    "http_port": 0,
                    "https_port": 0,
                    "external_addresses": [
                        {"id": "addr_1", "label": "公网 A", "host": "frp.example.com", "port": 7000, "enabled": true},
                        {"id": "addr_2", "label": "备用", "host": "backup.example.com", "port": 7001, "enabled": false}
                    ]
                },
                "draft": {
                    "listen_host": "127.0.0.1",
                    "listen_port": 7000,
                    "proxy_bind_host": "127.0.0.1",
                    "token_configured": true,
                    "tls_force": true,
                    "allowed_ports": "6000-6100",
                    "http_port": 0,
                    "https_port": 0,
                    "external_addresses": []
                },
                "token_configured": true,
                "token_masked": "••••••••••••",
                "version": "0.72.1",
                "proxies": [{
                    "name": "web", "type": "tcp", "entry": "frp.example.com:6000",
                    "entry_available": true, "client_id": "c1", "client_key": "c1",
                    "client_online": true, "client_known": true, "state": "online",
                    "registered": true, "today_traffic_in": 10, "today_traffic_out": 20
                }],
                "clients": [{
                    "key": "c1", "name": "office-pc", "client_id": "c1",
                    "online": true, "registered": 1, "total": 1
                }],
                "metrics": {"online_clients": 1, "registered_proxies": 1, "offline_proxies": 0},
                "events": []
            }
        })
    }

    #[test]
    fn test_state_parse_labels_and_form_sync() {
        let mut state = FrpState::new();
        assert_eq!(state.status_label(), "未启用");
        state.apply_state_value(&sample_state(), true).expect("state");
        assert_eq!(state.status_label(), "运行中");
        assert_eq!(state.status_tone(), StatusTone::Success);
        assert_eq!(state.form.listen_host, "127.0.0.1");
        assert_eq!(state.form.listen_port, "7000");
        assert_eq!(state.form.allowed_ports, "6000-6100");
        assert!(state.form.external_addresses.is_empty(), "form follows draft");
        assert_eq!(state.applied.as_ref().unwrap().effective_addresses().len(), 1);
        assert!(state.applied_summary().contains("接入地址 1 个"));
        assert_eq!(state.status_label(), "运行中");
        assert_eq!(proxy_state_label(&state.proxies[0]), "已注册");
        assert_eq!(proxy_protocol_label(&state.proxies[0]), "TCP");
        assert_eq!(client_state_label(&state.clients[0]), "已连接");
        assert_eq!(state.proxy_client_name(&state.proxies[0]), "office-pc");
        assert_eq!(state.client_proxy_names(&state.clients[0]), vec!["web"]);

        // Local edits survive background state sync unless a form-forcing
        // response is applied.
        state.form.listen_port = "7002".into();
        state.on_form_edited();
        state.apply_state_value(&sample_state(), false).expect("background");
        assert_eq!(state.form.listen_port, "7002");
        assert!(state.form_dirty);
        state.apply_state_value(&sample_state(), true).expect("forced");
        assert_eq!(state.form.listen_port, "7000");
        assert!(!state.form_dirty);
    }

    #[test]
    fn test_generate_token_is_one_time_and_not_persisted() {
        let mut state = FrpState::new();
        let value = json!({
            "state": {
                "status": "disabled", "running": false, "dirty": false, "applied": null,
                "draft": {"listen_host": "127.0.0.1", "listen_port": 7000, "proxy_bind_host": "127.0.0.1",
                    "tls_force": true, "allowed_ports": "", "http_port": 0, "https_port": 0,
                    "external_addresses": []},
                "token_configured": true, "token_masked": "••••••••••••",
                "proxies": [], "clients": [], "metrics": {}, "events": []
            },
            "token": "egofrp_secret_once"
        });
        state.apply_generate_token_result(&value).expect("token");
        assert_eq!(state.one_time_token.as_deref(), Some("egofrp_secret_once"));
        assert_eq!(state.take_one_time_token().as_deref(), Some("egofrp_secret_once"));
        assert_eq!(state.one_time_token, None);
        // A later state refresh never restores the token.
        state.apply_state_value(&value, false).expect("refresh");
        assert_eq!(state.one_time_token, None);
    }

    #[test]
    fn test_form_validation_localizes_fields() {
        let mut form = FrpForm::default();
        form.listen_port = "7000".into();
        assert!(form.validate(false).is_ok());
        form.listen_host = "0.0.0.0".into();
        let err = form.validate(false).unwrap_err();
        assert_eq!(err.field, "listen_host");
        form.listen_host = "127.0.0.1".into();
        form.http_port = "7000".into();
        let err = form.validate(false).unwrap_err();
        assert_eq!(err.field, "http_port");
        form.http_port.clear();
        form.external_addresses.push(AddressForm {
            id: String::new(),
            label: "home".into(),
            host: "frp.example.com".into(),
            port: "7000".into(),
            enabled: true,
        });
        form.external_addresses.push(AddressForm {
            id: String::new(),
            label: "dup".into(),
            host: "FRP.example.com".into(),
            port: "7000".into(),
            enabled: true,
        });
        let err = form.validate(false).unwrap_err();
        assert_eq!(err.field, "external_addresses[1]");
        assert!(err.message.contains("重复"), "{}", err.message);

        // Applied validation requires allowed ports and token on the state.
        form.external_addresses.pop();
        let mut state = FrpState::new();
        state.form = form;
        let err = state.validate(true).unwrap_err();
        assert_eq!(err.field, "token");
        state.token_configured = true;
        let err = state.validate(true).unwrap_err();
        assert_eq!(err.field, "allowed_ports");
        state.form.allowed_ports = "6000-6100".into();
        assert!(state.validate(true).is_ok());
        let params = state.form_params().expect("params");
        assert_eq!(params["listen_port"], 7000);
        assert_eq!(params["external_addresses"][0]["host"], "frp.example.com");
    }

    #[test]
    fn test_address_form_editing_and_error_matching() {
        let mut state = FrpState::new();
        state.add_address();
        assert_eq!(state.form.external_addresses.len(), 1);
        for ch in ["f", "r", "p"] {
            assert!(state.apply_address_key(0, FrpAddressField::Host, ch, Some(ch)));
        }
        assert_eq!(state.address_text(0, FrpAddressField::Host), "frp");
        assert!(state.apply_address_key(0, FrpAddressField::Host, "backspace", None));
        assert_eq!(state.address_text(0, FrpAddressField::Host), "fr");
        state.set_error_with_field(Some("external_addresses[0].port".into()), "bad port");
        assert!(state.address_error(0).is_some());
        assert!(state.field_has_error("external_addresses"));
        assert!(state.error_for("external_addresses[0].port").is_some());
        state.remove_address(0);
        assert!(state.form.external_addresses.is_empty());
    }
    fn state_with_records(
        started_at: &str,
        proxies: Vec<Value>,
        clients: Vec<Value>,
    ) -> Value {
        json!({
            "state": {
                "status": "running",
                "running": true,
                "dirty": false,
                "applied": {
                    "listen_host": "127.0.0.1",
                    "listen_port": 7000,
                    "proxy_bind_host": "127.0.0.1",
                    "token_configured": true,
                    "tls_force": true,
                    "allowed_ports": "6000-6100",
                    "http_port": 0,
                    "https_port": 0,
                    "external_addresses": []
                },
                "draft": {
                    "listen_host": "127.0.0.1",
                    "listen_port": 7000,
                    "proxy_bind_host": "127.0.0.1",
                    "token_configured": true,
                    "tls_force": true,
                    "allowed_ports": "6000-6100",
                    "http_port": 0,
                    "https_port": 0,
                    "external_addresses": []
                },
                "token_configured": true,
                "token_masked": "••••••••••••",
                "version": "0.72.1",
                "started_at": started_at,
                "proxies": proxies,
                "clients": clients,
                "metrics": {},
                "events": []
            }
        })
    }

    fn proxy(name: &str, state: &str) -> Value {
        json!({
            "name": name, "type": "tcp", "entry": "frp.example.com:6000",
            "entry_available": true, "client_id": "c1", "client_key": "c1",
            "client_online": true, "client_known": true, "state": state,
            "registered": state != "offline", "today_traffic_in": 0, "today_traffic_out": 0
        })
    }

    fn client(key: &str, online: bool, first_connected_at: i64, disconnected_at: i64) -> Value {
        json!({
            "key": key, "name": key, "client_id": key,
            "online": online,
            "first_connected_at": first_connected_at,
            "disconnected_at": disconnected_at,
            "registered": 0, "total": 0
        })
    }

    #[test]
    fn test_history_grouping_and_order_are_stable() {
        let mut state = FrpState::new();
        state
            .apply_state_value(
                &state_with_records(
                    "2026-12-21T10:00:00Z",
                    vec![
                        proxy("offline-a", "offline"),
                        proxy("online-b", "online"),
                        proxy("failed-c", "registration_failed"),
                        proxy("unknown-d", "something_else"),
                        proxy("offline-e", "offline"),
                    ],
                    vec![
                        client("connected", true, 100, 0),
                        client("disconnected-first", false, 100, 0),
                        client("disconnected-close", false, 0, 200),
                        client("unknown", false, 0, 0),
                        client("connected-no-proxy", true, 0, 0),
                    ],
                ),
                true,
            )
            .expect("state");

        let current_services: Vec<&str> = state
            .current_proxies()
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        let history_services: Vec<&str> = state
            .history_proxies()
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(current_services, vec!["online-b", "failed-c", "unknown-d"]);
        assert_eq!(history_services, vec!["offline-a", "offline-e"]);

        let current_clients: Vec<&str> = state
            .current_clients()
            .iter()
            .map(|c| c.key.as_str())
            .collect();
        let history_clients: Vec<&str> = state
            .history_clients()
            .iter()
            .map(|c| c.key.as_str())
            .collect();
        assert_eq!(
            current_clients,
            vec!["connected", "unknown", "connected-no-proxy"]
        );
        assert_eq!(
            history_clients,
            vec!["disconnected-first", "disconnected-close"]
        );
        assert!(!state.services_history_expanded);
        assert!(!state.clients_history_expanded);
    }

    #[test]
    fn test_history_expansion_persists_on_refresh_and_resets_when_cleared_or_restarted() {
        let initial = state_with_records(
            "2026-12-21T10:00:00Z",
            vec![proxy("offline-a", "offline"), proxy("online-b", "online")],
            vec![client("gone", false, 100, 200), client("here", true, 100, 0)],
        );
        let mut state = FrpState::new();
        state.apply_state_value(&initial, true).expect("initial");
        state.set_services_history_expanded(true);
        state.set_clients_history_expanded(true);
        assert!(state.services_history_expanded);
        assert!(state.clients_history_expanded);

        // Same-run refresh keeps both expansion states even after switching tab.
        state.active_tab = FrpTabs::Clients;
        state.apply_state_value(&initial, false).expect("refresh");
        assert!(state.services_history_expanded);
        assert!(state.clients_history_expanded);

        // Clearing services history resets only the services collapse state.
        state
            .apply_state_value(
                &state_with_records(
                    "2026-12-21T10:00:00Z",
                    vec![proxy("online-b", "online")],
                    vec![client("gone", false, 100, 200), client("here", true, 100, 0)],
                ),
                false,
            )
            .expect("services cleared");
        assert!(!state.services_history_expanded);
        assert!(state.clients_history_expanded);

        // A new frps run resets both even if history is immediately present.
        state.set_services_history_expanded(true);
        state
            .apply_state_value(
                &state_with_records(
                    "2026-12-21T11:00:00Z",
                    vec![proxy("offline-new", "offline")],
                    vec![client("gone", false, 100, 200)],
                ),
                false,
            )
            .expect("restarted");
        assert!(!state.services_history_expanded);
        assert!(!state.clients_history_expanded);
    }

    #[test]
    fn test_reonline_moves_record_from_history_to_current_without_duplicate() {
        let mut state = FrpState::new();
        state
            .apply_state_value(
                &state_with_records(
                    "2026-12-21T10:00:00Z",
                    vec![proxy("test-html", "offline")],
                    vec![client("c1", false, 100, 200)],
                ),
                true,
            )
            .expect("history only");
        assert!(state.current_proxies().is_empty());
        assert_eq!(state.history_proxies().len(), 1);
        assert!(state.current_clients().is_empty());
        assert_eq!(state.history_clients().len(), 1);
        state.set_services_history_expanded(true);
        state.set_clients_history_expanded(true);

        state
            .apply_state_value(
                &state_with_records(
                    "2026-12-21T10:00:00Z",
                    vec![proxy("test-html", "online")],
                    vec![client("c1", true, 100, 0)],
                ),
                false,
            )
            .expect("re-online");
        assert_eq!(
            state
                .current_proxies()
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec!["test-html"]
        );
        assert!(state.history_proxies().is_empty());
        assert_eq!(
            state
                .current_clients()
                .iter()
                .map(|c| c.key.as_str())
                .collect::<Vec<_>>(),
            vec!["c1"]
        );
        assert!(state.history_clients().is_empty());
        assert!(!state.services_history_expanded);
        assert!(!state.clients_history_expanded);
    }

    #[test]
    fn test_display_error_merges_duplicate_state_error() {
        let mut state = FrpState::new();
        assert_eq!(state.display_error(), None);

        let reason = "frps 启动失败：listen tcp 127.0.0.1:7000: bind: address already in use";
        let primary = format!(
            "应用配置并重启 frps 失败：{reason}；已保留草稿，可恢复上次可用配置并启动"
        );
        state.set_error_with_field(Some("listen_port".into()), primary.clone());
        state.state_last_error = reason.into();
        assert_eq!(state.error_field.as_deref(), Some("listen_port"));
        let merged = state.display_error().expect("merged error");
        assert_eq!(merged, primary);
        assert!(!merged.contains("最近错误"), "duplicate state error must be folded: {merged}");

        // Distinct secondary detail is appended into the same single banner.
        state.state_last_error = "额外原因".into();
        let merged = state.display_error().expect("combined error");
        assert!(merged.starts_with(&primary));
        assert!(merged.contains("最近错误：额外原因"), "{merged}");

        // Without an operation error the persisted frps error still shows.
        state.error = None;
        state.error_field = None;
        state.state_last_error = reason.into();
        assert_eq!(
            state.display_error().as_deref(),
            Some(format!("frps 最近错误：{reason}").as_str())
        );
    }

}