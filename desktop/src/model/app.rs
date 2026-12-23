//! Top-level desktop management state model (Task 17).
//!
//! Platform independent: unit tests and the real-sidecar integration test
//! drive the same request builders and result appliers that the GPUI views use.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

use crate::ipc::Event;
use crate::notifications::{NotificationCenter, NotificationLevel};
use crate::sidecar::{
    DEFAULT_REQUEST_TIMEOUT, PROFILE_CREATE_REQUEST_TIMEOUT, SidecarError, SidecarState,
};

use super::audit::{AuditRecord, AuditStats, AuditState, PageApplyMode};
use super::keys::{
    KeySubmitAction, KeysState, ProfileCreateDialog, ProfileCreateDialogState, ProfileCreatedFlow,
    ProfileDropdownState, ProfileField, ProfileLoadState, ProfileMatch, PROFILE_AMBIGUOUS_HINT,
    PROFILE_CREATED_KEY_FAILED_TEXT,
};
use super::frp::{FrpFormError, FrpState};
use super::sessions::{ApprovalDialogView, SessionsState};
use super::settings::SettingsState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Workspace {
    Overview,
    Keys,
    Settings,
    Tunnel,
    History,
}

impl Workspace {
    pub const ALL: [Workspace; 5] = [
        Workspace::Overview,
        Workspace::Keys,
        Workspace::Settings,
        Workspace::Tunnel,
        Workspace::History,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Workspace::Overview => "概览",
            Workspace::Keys => "API Key 与接入端",
            Workspace::Settings => "监听与权限",
            Workspace::Tunnel => "内网穿透",
            Workspace::History => "活动历史与会话",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Workspace::Overview => "overview",
            Workspace::Keys => "keys",
            Workspace::Settings => "settings",
            Workspace::Tunnel => "tunnel",
            Workspace::History => "history",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextFieldId {
    KeyName,
    KeyProfile,
    KeyDomains,
    KeyEditProfile,
    KeyEditDomains,
    SettingsHost,
    SettingsPort,
    SettingsExternalUrl,
    SettingsRetention,
    SettingsUploadRoots,
    SettingsDownloadRoot,
    SettingsMaxUpload,
    SettingsMaxDownloadFile,
    SettingsMaxDownloadSession,
    SettingsAllowedHosts,
    SettingsAllowedOrigins,
    AuditTool,
    AuditKeyId,
    AuditSessionId,
    FrpListenHost,
    FrpListenPort,
    FrpProxyBindHost,
    FrpAllowedPorts,
    FrpHttpPort,
    FrpHttpsPort,
}

impl TextFieldId {
    pub fn key(&self) -> &'static str {
        match self {
            TextFieldId::KeyName => "key-name",
            TextFieldId::KeyProfile => "key-profile",
            TextFieldId::KeyDomains => "key-domains",
            TextFieldId::KeyEditProfile => "key-edit-profile",
            TextFieldId::KeyEditDomains => "key-edit-domains",
            TextFieldId::SettingsHost => "settings-host",
            TextFieldId::SettingsPort => "settings-port",
            TextFieldId::SettingsExternalUrl => "settings-external-url",
            TextFieldId::SettingsRetention => "settings-retention",
            TextFieldId::SettingsUploadRoots => "settings-upload-roots",
            TextFieldId::SettingsDownloadRoot => "settings-download-root",
            TextFieldId::SettingsMaxUpload => "settings-max-upload",
            TextFieldId::SettingsMaxDownloadFile => "settings-max-download-file",
            TextFieldId::SettingsMaxDownloadSession => "settings-max-download-session",
            TextFieldId::SettingsAllowedHosts => "settings-allowed-hosts",
            TextFieldId::SettingsAllowedOrigins => "settings-allowed-origins",
            TextFieldId::AuditTool => "audit-tool",
            TextFieldId::AuditKeyId => "audit-key-id",
            TextFieldId::AuditSessionId => "audit-session-id",
            TextFieldId::FrpListenHost => "frp-listen-host",
            TextFieldId::FrpListenPort => "frp-listen-port",
            TextFieldId::FrpProxyBindHost => "frp-proxy-bind-host",
            TextFieldId::FrpAllowedPorts => "frp-allowed-ports",
            TextFieldId::FrpHttpPort => "frp-http-port",
            TextFieldId::FrpHttpsPort => "frp-https-port",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionId {
    RefreshOverview,
    Doctor,
    TogglePause,
    CopyUrl,
    RestartSidecar,
    KeysRefresh,
    KeysToggleWizard,
    KeysCreate,
    KeysRotate,
    KeysToggleDisabled,
    KeysRevoke,
    KeysSaveEdit,
    KeysCopySecret,
    KeysClearSecret,
    SettingsRefresh,
    SettingsSave,
    AuditQuery,
    AuditNext,
    AuditPrev,
    AuditStats,
    AuditLoadScreenshot,
    SessionsRefresh,
    SessionOpen,
    SessionAuditLoad,
    SessionCancel,
    SessionClose,
    SessionRecover,
    ApprovalOpen,
    ApprovalApprove,
    ApprovalReject,
    ApprovalClose,
    FrpRefresh,
    FrpSaveDraft,
    FrpDiscardDraft,
    FrpGenerateToken,
    FrpApply,
    FrpStart,
    FrpStop,
    FrpRestart,
    FrpRestoreAndStart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestKind {
    Status,
    Doctor,
    Pause,
    OverviewTodayStats,
    OverviewYesterdayStats,
    OverviewRecent,
    KeysList,
    ProfilesList,
    ProfileCreate { name: String },
    KeyCreate,
    KeyRotate { id: String },
    KeySetDisabled { id: String, disabled: bool },
    KeyUpdate,
    KeyRevoke { id: String },
    SettingsGet,
    SettingsUpdate,
    AuditQuery,
    AuditNextPage,
    AuditPrevPage,
    AuditRefresh,
    AuditStats,
    Screenshot { id: String },
    SessionsList,
    ApprovalsList,
    SessionDetail { id: String },
    SessionAudit { id: String },
    ApprovalDecide { id: String, approve: bool },
    SessionCancel { id: String },
    SessionClose { id: String },
    SessionRecover { id: String },
    FrpGet,
    FrpRefresh,
    FrpSaveDraft,
    FrpDiscardDraft,
    FrpGenerateToken,
    FrpApply { start: bool },
    FrpStart,
    FrpStop,
    FrpRestart,
    FrpRestoreAndStart,
}

impl RequestKind {
    /// Stable variant name used by acceptance logs/assertions.
    pub fn name(&self) -> &'static str {
        match self {
            RequestKind::Status => "Status",
            RequestKind::Doctor => "Doctor",
            RequestKind::Pause => "Pause",
            RequestKind::OverviewTodayStats => "OverviewTodayStats",
            RequestKind::OverviewYesterdayStats => "OverviewYesterdayStats",
            RequestKind::OverviewRecent => "OverviewRecent",
            RequestKind::KeysList => "KeysList",
            RequestKind::ProfilesList => "ProfilesList",
            RequestKind::ProfileCreate { .. } => "ProfileCreate",
            RequestKind::KeyCreate => "KeyCreate",
            RequestKind::KeyRotate { .. } => "KeyRotate",
            RequestKind::KeySetDisabled { .. } => "KeySetDisabled",
            RequestKind::KeyUpdate => "KeyUpdate",
            RequestKind::KeyRevoke { .. } => "KeyRevoke",
            RequestKind::SettingsGet => "SettingsGet",
            RequestKind::SettingsUpdate => "SettingsUpdate",
            RequestKind::AuditQuery => "AuditQuery",
            RequestKind::AuditNextPage => "AuditNextPage",
            RequestKind::AuditPrevPage => "AuditPrevPage",
            RequestKind::AuditRefresh => "AuditRefresh",
            RequestKind::AuditStats => "AuditStats",
            RequestKind::Screenshot { .. } => "Screenshot",
            RequestKind::SessionsList => "SessionsList",
            RequestKind::ApprovalsList => "ApprovalsList",
            RequestKind::SessionDetail { .. } => "SessionDetail",
            RequestKind::SessionAudit { .. } => "SessionAudit",
            RequestKind::ApprovalDecide { .. } => "ApprovalDecide",
            RequestKind::SessionCancel { .. } => "SessionCancel",
            RequestKind::SessionClose { .. } => "SessionClose",
            RequestKind::SessionRecover { .. } => "SessionRecover",
            RequestKind::FrpGet => "FrpGet",
            RequestKind::FrpRefresh => "FrpRefresh",
            RequestKind::FrpSaveDraft => "FrpSaveDraft",
            RequestKind::FrpDiscardDraft => "FrpDiscardDraft",
            RequestKind::FrpGenerateToken => "FrpGenerateToken",
            RequestKind::FrpApply { .. } => "FrpApply",
            RequestKind::FrpStart => "FrpStart",
            RequestKind::FrpStop => "FrpStop",
            RequestKind::FrpRestart => "FrpRestart",
            RequestKind::FrpRestoreAndStart => "FrpRestoreAndStart",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOrigin {
    /// Explicit user action: its latest success/error feedback must remain
    /// visible even when background refreshes or older responses arrive later.
    User,
    /// Background refresh triggered by events/polling/initial load: updates
    /// state silently without overwriting recent user operation feedback.
    Background,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestSpec {
    pub method: &'static str,
    pub params: Value,
    pub kind: RequestKind,
    pub origin: RequestOrigin,
    /// Monotonic request sequence assigned by `AppModel::issue_request`.
    /// Zero means an unsequenced direct call (legacy/tests).
    pub seq: u64,
}

impl RequestSpec {
    pub fn background(mut self) -> Self {
        self.origin = RequestOrigin::Background;
        self
    }

    pub fn user(mut self) -> Self {
        self.origin = RequestOrigin::User;
        self
    }

    /// Per-request timeout used when dispatching to the sidecar. Profile
    /// creation runs a slow runtime call on the Go side (15s deadline), so
    /// it waits longer than the default; everything else keeps the default.
    pub fn request_timeout(&self) -> Duration {
        match self.kind {
            RequestKind::ProfileCreate { .. } => PROFILE_CREATE_REQUEST_TIMEOUT,
            _ => DEFAULT_REQUEST_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEntry {
    pub seq: u64,
    pub name: String,
    pub data: String,
}

/// Sidecar event log with sequence idempotency and strict ordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLog {
    pub entries: Vec<EventEntry>,
    pub last_seq: u64,
    pub max: usize,
}

impl Default for EventLog {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            last_seq: 0,
            max: 50,
        }
    }
}

impl EventLog {
    pub fn new(max: usize) -> Self {
        Self {
            entries: Vec::new(),
            last_seq: 0,
            max: max.max(1),
        }
    }

    /// Accept an event only once and only in increasing sequence order.
    /// Returns true when the event was accepted.
    pub fn push(&mut self, event: &Event) -> bool {
        if event.seq == 0 || event.seq <= self.last_seq {
            return false;
        }
        self.last_seq = event.seq;
        let data = event
            .data
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_default();
        self.entries.push(EventEntry {
            seq: event.seq,
            name: event.event.clone(),
            data,
        });
        if self.entries.len() > self.max {
            let overflow = self.entries.len() - self.max;
            self.entries.drain(0..overflow);
        }
        true
    }

    pub fn reset(&mut self) {
        self.entries.clear();
        self.last_seq = 0;
    }

    pub fn lines(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|e| format!("#{} {} {}", e.seq, e.name, e.data))
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
pub struct StatusInfo {
    pub version: String,
    pub commit: String,
    pub pid: u64,
    pub active_children: u64,
    pub ego_browser_path: String,
    pub url: String,
    pub listen_addr: String,
    pub network_mode: String,
    pub paused: bool,
    pub data_dir: String,
    pub go_version: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
pub struct DoctorCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(default)]
pub struct DoctorReport {
    pub cli_path: String,
    pub cli_available: bool,
    pub run_version: String,
    pub disk_version: String,
    pub skill_version: String,
    pub skill_compatible: bool,
    pub probe_ok: bool,
    pub compatible: bool,
    pub warnings: Vec<String>,
    pub checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    pub fn issues(&self) -> Vec<String> {
        let mut out = self.warnings.clone();
        for check in &self.checks {
            if !check.ok {
                let line = format!("{}: {}", check.name, check.detail);
                if !out.iter().any(|w| w.contains(&check.name) || w.contains(&check.detail)) {
                    out.push(line);
                }
            }
        }
        out
    }

    pub fn summary(&self) -> String {
        if self.compatible {
            format!(
                "Doctor：兼容（CLI {}，skill {}，probe 正常）",
                if self.run_version.is_empty() { "?" } else { &self.run_version },
                if self.skill_version.is_empty() { "?" } else { &self.skill_version }
            )
        } else {
            let issues = self.issues();
            if issues.is_empty() {
                "Doctor：不兼容（未返回详细信息）".into()
            } else {
                format!("Doctor：不兼容（{} 项问题）", issues.len())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OverviewState {
    pub status: Option<StatusInfo>,
    pub doctor: Option<DoctorReport>,
    pub summary_line: String,
    pub last_result: Option<String>,
    pub error: Option<String>,
    pub today_stats: Option<AuditStats>,
    pub yesterday_stats: Option<AuditStats>,
    pub recent: Vec<AuditRecord>,
    /// Local Unix seconds of the last successful browser diagnostic (doctor).
    pub doctor_checked_unix: Option<i64>,
    /// Local Unix seconds of the last successful MCP status poll.
    pub status_last_success_unix: Option<i64>,
    /// Latest background status poll failed while the sidecar is running;
    /// keep the last card values and render the amber stale state.
    pub mcp_stale: bool,
    /// Local Unix seconds of the last successful FRP state apply.
    pub frp_last_success_unix: Option<i64>,
    /// Latest background frp.get/frp.refresh failed; the FRP card keeps the
    /// last snapshot dimmed until a refresh succeeds again.
    pub frp_refresh_failed: bool,
}

impl OverviewState {
    pub fn apply_status_value(&mut self, value: &Value) -> Result<StatusInfo, String> {
        let status: StatusInfo =
            serde_json::from_value(value.clone()).map_err(|e| format!("invalid status: {e}"))?;
        self.summary_line = format!(
            "版本 {} · pid {} · 活跃子进程 {} · ego-browser: {}",
            if status.version.is_empty() { "?" } else { &status.version },
            status.pid,
            status.active_children,
            if status.ego_browser_path.is_empty() {
                "(未配置)"
            } else {
                &status.ego_browser_path
            }
        );
        self.status = Some(status.clone());
        self.error = None;
        Ok(status)
    }

    pub fn apply_doctor_value(&mut self, value: &Value) -> Result<DoctorReport, String> {
        let report: DoctorReport =
            serde_json::from_value(value.clone()).map_err(|e| format!("invalid doctor report: {e}"))?;
        self.summary_line = report.summary();
        self.doctor = Some(report.clone());
        self.error = None;
        Ok(report)
    }

    pub fn apply_today_stats(&mut self, value: &Value) -> Result<AuditStats, String> {
        let stats = AuditStats::from_value(value)?;
        self.today_stats = Some(stats.clone());
        Ok(stats)
    }

    pub fn apply_yesterday_stats(&mut self, value: &Value) -> Result<AuditStats, String> {
        let stats = AuditStats::from_value(value)?;
        self.yesterday_stats = Some(stats.clone());
        Ok(stats)
    }

    pub fn apply_recent(&mut self, value: &Value) -> Result<Vec<AuditRecord>, String> {
        let arr = value
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| "audit query response missing items".to_string())?;
        let mut rows = Vec::with_capacity(arr.len());
        for item in arr.iter().take(5) {
            rows.push(
                serde_json::from_value::<AuditRecord>(item.clone())
                    .map_err(|e| format!("invalid recent audit row: {e}"))?,
            );
        }
        self.recent = rows.clone();
        Ok(rows)
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.last_result = None;
    }
}

#[derive(Debug, Clone)]
struct FeedbackSnapshot {
    last_action: Option<String>,
    last_action_is_error: bool,
    last_non_error_action: Option<String>,
    last_error: Option<String>,
    overview_last_result: Option<String>,
    overview_error: Option<String>,
    keys_last_result: Option<String>,
    keys_error: Option<String>,
    settings_last_result: Option<String>,
    settings_error: Option<String>,
    audit_last_result: Option<String>,
    audit_error: Option<String>,
    sessions_last_result: Option<String>,
    sessions_error: Option<String>,
    frp_last_result: Option<String>,
    frp_error: Option<String>,
    frp_error_field: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefreshHealth {
    pub consecutive_failures: u32,
    pub last_error: String,
}

/// Consecutive background refresh failures per page/domain. Only background
/// page refreshes are tracked; the UI renders a page-level status hint once
/// the same refresh fails repeatedly instead of raising toasts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AutoRefreshState {
    pub failures: std::collections::BTreeMap<&'static str, RefreshHealth>,
}

impl AutoRefreshState {
    fn note_success(&mut self, key: &'static str) {
        self.failures.remove(key);
    }

    fn note_failure(&mut self, key: &'static str, message: String) {
        let entry = self.failures.entry(key).or_default();
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        entry.last_error = message;
    }

    fn clear(&mut self) {
        self.failures.clear();
    }

    fn hint(&self, prefix: &str, keys: &[&'static str]) -> Option<String> {
        let (key, health) = keys
            .iter()
            .filter_map(|key| self.failures.get(key).map(|h| (*key, h)))
            .filter(|(_, h)| h.consecutive_failures >= AppModel::AUTO_REFRESH_FAILURE_HINT_THRESHOLD)
            .max_by_key(|(_, h)| h.consecutive_failures)?;
        let scope = match key {
            "tunnel" => "状态",
            "history.records" => "请求记录",
            "history.stats" => "统计",
            "history.sessions" => "会话",
            "history.approvals" => "审批",
            _ => "",
        };
        let scope = if scope.is_empty() {
            String::new()
        } else {
            format!("{scope}刷新")
        };
        Some(format!(
            "{prefix}自动{scope}连续失败 {} 次：{}；将自动重试。",
            health.consecutive_failures, health.last_error
        ))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppModel {
    pub workspace: Workspace,
    pub tray_line: String,
    pub sidecar_line: String,
    pub status_line: String,
    pub sidecar_running: bool,
    pub initial_loaded: bool,
    pub events: EventLog,
    pub overview: OverviewState,
    pub keys: KeysState,
    pub settings: SettingsState,
    pub frp: FrpState,
    pub audit: AuditState,
    pub sessions: SessionsState,
    pub connection_url: String,
    /// Unified notification history (toasts + message center, persisted by the
    /// desktop shell).
    pub notifications: NotificationCenter,
    pub clipboard_notice: Option<String>,
    pub last_action: Option<String>,
    /// Whether `last_action` is an error banner rather than explicit success
    /// feedback. Used so a later silent success can clear a stale failure
    /// banner without clobbering earlier explicit operation feedback.
    pub last_action_is_error: bool,
    /// Most recent non-error `last_action`, restored when a newer success
    /// resolves a transient failure banner.
    pub last_non_error_action: Option<String>,
    pub last_error: Option<String>,
    /// Monotonic request sequence counter (user + background requests).
    pub next_request_seq: u64,
    /// Sequence of the latest applied user-operation feedback. Older user
    /// responses arriving late cannot overwrite it.
    pub last_feedback_seq: u64,
    /// Per-domain latest applied state sequence: older responses for the same
    /// domain are ignored so state never regresses on out-of-order replies.
    pub domain_seq: std::collections::BTreeMap<&'static str, u64>,
    /// Number of status polls since (re)start; every 4th poll refreshes the
    /// current page (overview / tunnel / history, ~6s at 1.5s polling).
    pub status_poll_count: u32,
    /// Consecutive background refresh failure health for page hints.
    pub auto_refresh: AutoRefreshState,
    /// Background auto-refresh request kinds currently in flight, keyed by
    /// domain, so event/polling/page-entry paths coalesce duplicate requests.
    auto_refresh_pending: std::collections::BTreeMap<&'static str, u64>,
    /// Deterministic clock/UTC offset overrides used only by the UI fixture
    /// (`desktop/testdata/ui_fixture.json`) so paired screenshots and countdown
    /// states are identical regardless of wall-clock time or host timezone.
    pub clock_unix_override: Option<i64>,
    pub utc_offset_override: Option<i64>,
    /// Requests queued by model state transitions (e.g. profile creation
    /// continuation) to be issued by the view layer in order.
    queued_requests: Vec<RequestSpec>,
    /// Recent requests retained by the offscreen driver so acceptance checks
    /// can verify the operation produced by a real control click and apply a
    /// deterministic fixture response.
    #[cfg(feature = "acceptance")]
    pub request_log: Vec<RequestSpec>,
}

impl Default for AppModel {
    fn default() -> Self {
        Self::new("托盘：已创建（显示窗口 / 退出）")
    }
}

impl AppModel {
    pub fn new(tray_line: impl Into<String>) -> Self {
        Self {
            workspace: Workspace::Overview,
            tray_line: tray_line.into(),
            sidecar_line: "sidecar: 启动中…".into(),
            status_line: "正在通过 IPC 查询 sidecar 状态…".into(),
            sidecar_running: false,
            initial_loaded: false,
            events: EventLog::default(),
            overview: OverviewState::default(),
            keys: KeysState::new(),
            settings: SettingsState::new(),
            frp: FrpState::new(),
            audit: AuditState::new(),
            sessions: SessionsState::new(),
            connection_url: String::new(),
            notifications: NotificationCenter::new(),
            clipboard_notice: None,
            last_action: None,
            last_action_is_error: false,
            last_non_error_action: None,
            last_error: None,
            next_request_seq: 0,
            last_feedback_seq: 0,
            domain_seq: std::collections::BTreeMap::new(),
            status_poll_count: 0,
            auto_refresh: AutoRefreshState::default(),
            auto_refresh_pending: std::collections::BTreeMap::new(),
            clock_unix_override: None,
            utc_offset_override: None,
            queued_requests: Vec::new(),
            #[cfg(feature = "acceptance")]
            request_log: Vec::new(),
        }
    }

    /// Current Unix seconds for countdown/expiry calculations (fixture clock
    /// when set, real wall clock otherwise).
    pub fn now_unix(&self) -> i64 {
        self.clock_unix_override.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        })
    }

    /// Current Unix time in milliseconds (fixture clock override when set).
    pub fn now_unix_ms(&self) -> i64 {
        self.clock_unix_override
            .map(|secs| secs.saturating_mul(1000))
            .unwrap_or_else(unix_now_ms)
    }

    /// Push one notification into the unified queue.
    pub fn notify(&mut self, level: NotificationLevel, source: &str, body: impl Into<String>) {
        let now_ms = self.now_unix_ms();
        self.notifications.push(level, source, &body.into(), now_ms);
    }

    fn workspace_source(workspace: Workspace) -> &'static str {
        match workspace {
            Workspace::Overview => "概览",
            Workspace::Keys => "API Key",
            Workspace::Settings => "监听与权限",
            Workspace::Tunnel => "内网穿透",
            Workspace::History => "活动历史",
        }
    }

    fn kind_source(kind: &RequestKind) -> &'static str {
        match kind {
            RequestKind::Status
            | RequestKind::Doctor
            | RequestKind::Pause
            | RequestKind::OverviewTodayStats
            | RequestKind::OverviewYesterdayStats
            | RequestKind::OverviewRecent => "概览",
            RequestKind::KeysList
            | RequestKind::ProfilesList
            | RequestKind::ProfileCreate { .. }
            | RequestKind::KeyCreate
            | RequestKind::KeyRotate { .. }
            | RequestKind::KeySetDisabled { .. }
            | RequestKind::KeyUpdate
            | RequestKind::KeyRevoke { .. } => "API Key",
            RequestKind::SettingsGet | RequestKind::SettingsUpdate => "监听与权限",
            RequestKind::FrpGet
            | RequestKind::FrpRefresh
            | RequestKind::FrpSaveDraft
            | RequestKind::FrpDiscardDraft
            | RequestKind::FrpGenerateToken
            | RequestKind::FrpApply { .. }
            | RequestKind::FrpStart
            | RequestKind::FrpStop
            | RequestKind::FrpRestart
            | RequestKind::FrpRestoreAndStart => "内网穿透",
            RequestKind::AuditQuery
            | RequestKind::AuditNextPage
            | RequestKind::AuditPrevPage
            | RequestKind::AuditRefresh
            | RequestKind::AuditStats
            | RequestKind::Screenshot { .. } => "活动历史",
            RequestKind::SessionsList
            | RequestKind::ApprovalsList
            | RequestKind::SessionDetail { .. }
            | RequestKind::SessionAudit { .. }
            | RequestKind::ApprovalDecide { .. }
            | RequestKind::SessionCancel { .. }
            | RequestKind::SessionClose { .. }
            | RequestKind::SessionRecover { .. } => "会话与审批",
        }
    }

    fn is_frp_kind(kind: &RequestKind) -> bool {
        matches!(
            kind,
            RequestKind::FrpGet
                | RequestKind::FrpRefresh
                | RequestKind::FrpSaveDraft
                | RequestKind::FrpDiscardDraft
                | RequestKind::FrpGenerateToken
                | RequestKind::FrpApply { .. }
                | RequestKind::FrpStart
                | RequestKind::FrpStop
                | RequestKind::FrpRestart
                | RequestKind::FrpRestoreAndStart
        )
    }

    /// User-facing message for a failed request. FRP errors already carry a
    /// descriptive Chinese message and localized field; drop the internal IPC
    /// error code prefix from banners and notifications while keeping the
    /// reason intact.
    fn error_message_for_kind(kind: &RequestKind, err: &SidecarError) -> String {
        if Self::is_frp_kind(kind) {
            if let SidecarError::Remote(remote) = err {
                let message = remote.message.trim();
                if !message.is_empty() {
                    return message.to_string();
                }
            }
        }
        err.to_string()
    }

    fn screenshot_error_message(err: &SidecarError) -> String {
        match err {
            SidecarError::Remote(remote) if remote.code == "screenshot_not_found" => {
                "截图原图已不存在，可能已被清理、会话已结束或未持久化保存；请确认截图存储设置后重新截图。".to_string()
            }
            SidecarError::Remote(remote) => {
                let detail = remote.message.trim();
                if detail.is_empty() {
                    format!("加载截图失败（{}）", remote.code)
                } else {
                    format!("加载截图失败：{detail}")
                }
            }
            other => format!("加载截图失败：{other}"),
        }
    }

    /// Local UTC offset in seconds (fixture override when set).
    pub fn utc_offset_seconds(&self) -> i64 {
        self.utc_offset_override
            .unwrap_or_else(|| super::overview::local_utc_offset_seconds(self.now_unix()))
    }

    pub const AUTO_REFRESH_FAILURE_HINT_THRESHOLD: u32 = 2;

    /// Switch the active workspace. Returns true when it changed; switching
    /// clears stale page refresh failure hints.
    pub fn select_workspace(&mut self, workspace: Workspace) -> bool {
        let changed = self.workspace != workspace;
        if changed {
            self.workspace = workspace;
            self.auto_refresh.clear();
        }
        changed
    }

    pub fn tunnel_refresh_hint(&self) -> Option<String> {
        self.auto_refresh.hint("内网穿透", &["tunnel"])
    }

    pub fn history_refresh_hint(&self) -> Option<String> {
        self.auto_refresh.hint(
            "活动历史",
            &[
                "history.records",
                "history.stats",
                "history.sessions",
                "history.approvals",
            ],
        )
    }

    pub fn current_url(&self) -> String {
        // Once settings are loaded they are authoritative, including an empty
        // (pending) URL for wildcard / unset reverse_proxy — never fall back
        // to a stale loopback URL from earlier status polls.
        if self.settings.loaded {
            return self.settings.effective_url();
        }
        let settings_url = self.settings.effective_url();
        if !settings_url.is_empty() {
            return settings_url;
        }
        if !self.connection_url.is_empty() {
            return self.connection_url.clone();
        }
        self.overview
            .status
            .as_ref()
            .map(|s| s.url.clone())
            .unwrap_or_default()
    }

    /// Copy helper used by the UI after writing to the clipboard; returns the
    /// URL so tests can verify the copied value.
    pub fn copy_connection_url(&mut self) -> Option<String> {
        let url = self.current_url();
        if url.is_empty() {
            let msg = "未设置可复制的接入 URL，请先在“监听与权限”中配置监听模式与外部接入 URL。";
            self.clipboard_notice = Some(msg.to_string());
            self.notify(NotificationLevel::Warning, "剪贴板", msg);
            return None;
        }
        let msg = format!("已复制接入 URL：{url}");
        self.clipboard_notice = Some(msg.clone());
        self.notifications
            .push(NotificationLevel::Info, "剪贴板", &msg, self.now_unix_ms());
        Some(url)
    }

    pub fn note_clipboard(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.clipboard_notice = Some(message.clone());
        self.notifications
            .push(NotificationLevel::Info, "剪贴板", &message, self.now_unix_ms());
    }

    pub fn push_event(&mut self, event: &Event) -> bool {
        let accepted = self.events.push(event);
        if accepted {
            self.sessions.observe_event(event);
            if event.event == "audit.updated" {
                let data = event.data.as_ref();
                let field = |key: &str| {
                    data.and_then(|d| d.get(key))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                };
                let tool = field("tool");
                let method = field("mcp_method");
                let status = field("result_status");
                if method != "ipc" {
                    let label = if !tool.is_empty() {
                        tool
                    } else if !method.is_empty() {
                        method
                    } else {
                        "请求"
                    };
                    let level = match status {
                        "success" => NotificationLevel::Success,
                        "error" | "denied" | "timeout" | "interrupted_unknown" => {
                            NotificationLevel::Error
                        }
                        _ => NotificationLevel::Info,
                    };
                    let body = if status.is_empty() {
                        format!("{label} 已完成")
                    } else {
                        format!("{label} · {status}")
                    };
                    self.notify(level, "实时请求", body);
                }
            }
        }
        accepted
    }

    pub fn reset_event_stream(&mut self) {
        self.events.reset();
    }

    pub fn note_sidecar_restarting(&mut self) {
        self.sidecar_line = "sidecar: 正在重新启动…".into();
        self.status_line = "正在启动新的 sidecar 进程…".into();
        self.sidecar_running = false;
        self.initial_loaded = false;
        self.status_poll_count = 0;
        let now_ms = self.now_unix_ms();
        self.notifications.push_sticky(
            NotificationLevel::Info,
            "服务",
            "sidecar 正在重新启动…",
            now_ms,
        );
    }

    pub fn note_sidecar_restart_submitted(&mut self) {
        self.sidecar_line = "sidecar: 启动中…".into();
        self.status_line = "正在通过 IPC 查询 sidecar 状态…".into();
        self.overview.error = None;
    }

    pub fn note_sidecar_restart_failed(&mut self, reason: &str) {
        self.notifications.resolve_sticky("服务");
        self.sidecar_line = "sidecar: 已停止（重新启动失败）".into();
        self.status_line = format!("重新启动 sidecar 失败：{reason}");
        self.last_error = Some(self.status_line.clone());
        self.last_action = Some(self.status_line.clone());
        self.last_action_is_error = true;
        self.notify(NotificationLevel::Error, "服务", self.status_line.clone());
    }

    /// Called by the status polling loop. Returns true the first time the
    /// sidecar becomes reachable (or after a restart) so the UI can load the
    /// four workspaces once.
    pub fn apply_status_poll(
        &mut self,
        state: SidecarState,
        result: Result<Value, SidecarError>,
    ) -> bool {
        match state {
            SidecarState::Running => {
                self.sidecar_running = true;
                self.sidecar_line = "sidecar: 运行中".into();
                self.notifications.resolve_sticky("服务");
                match result {
                    Ok(value) => {
                        if let Err(err) = self.apply_status_value_quiet(&value) {
                            self.status_line = format!("状态解析失败: {err}");
                        }
                        self.overview.mcp_stale = false;
                        self.overview.status_last_success_unix = Some(self.now_unix());
                        self.status_poll_count = self.status_poll_count.saturating_add(1);
                        if !self.initial_loaded {
                            self.initial_loaded = true;
                            return true;
                        }
                    }
                    Err(err) => {
                        self.status_line = format!("状态查询失败: {err}");
                        if self.overview.status.is_some() {
                            self.overview.mcp_stale = true;
                        }
                    }
                }
            }
            SidecarState::Stopped { reason } => {
                self.notifications.resolve_sticky("服务");
                let already_stopped = self.sidecar_line.contains("已停止");
                self.sidecar_running = false;
                self.overview.mcp_stale = false;
                self.initial_loaded = false;
                self.sidecar_line = format!("sidecar: 已停止（{reason}）");
                self.status_line =
                    "sidecar 已退出；可点击“重新启动服务”或退出并重新启动应用。".into();
                if !already_stopped {
                    self.notify(
                        NotificationLevel::Error,
                        "服务",
                        format!("sidecar 已停止（{reason}）"),
                    );
                }
            }
        }
        false
    }

    fn apply_status_value_quiet(&mut self, value: &Value) -> Result<(), String> {
        // Background polling updates live status without clearing user-facing
        // feedback fields (overview.last_result/error are preserved).
        let last_result = self.overview.last_result.clone();
        let error = self.overview.error.clone();
        let status = self.overview.apply_status_value(value)?;
        self.overview.last_result = last_result;
        self.overview.error = error;
        self.status_line = self.overview.summary_line.clone();
        if self.settings.url.is_empty() {
            self.connection_url = status.url.clone();
        }
        Ok(())
    }

    // ---- text field buffers -------------------------------------------------

    pub fn field_text(&self, id: TextFieldId) -> String {
        match id {
            TextFieldId::KeyName => self.keys.wizard.name.clone(),
            TextFieldId::KeyProfile => self.keys.wizard.profile.clone(),
            TextFieldId::KeyDomains => self.keys.wizard.allowed_domains.clone(),
            TextFieldId::KeyEditProfile => self.keys.edit.profile.clone(),
            TextFieldId::KeyEditDomains => self.keys.edit.allowed_domains.clone(),
            TextFieldId::SettingsHost => self.settings.form.listen_host.clone(),
            TextFieldId::SettingsPort => self.settings.form.listen_port.clone(),
            TextFieldId::SettingsExternalUrl => self.settings.form.external_url.clone(),
            TextFieldId::SettingsRetention => self.settings.form.retention_days.clone(),
            TextFieldId::SettingsUploadRoots => self.settings.form.upload_roots.clone(),
            TextFieldId::SettingsDownloadRoot => self.settings.form.download_root.clone(),
            TextFieldId::SettingsMaxUpload => self.settings.form.max_upload_bytes.clone(),
            TextFieldId::SettingsMaxDownloadFile => self.settings.form.max_download_file_bytes.clone(),
            TextFieldId::SettingsMaxDownloadSession => {
                self.settings.form.max_download_session_bytes.clone()
            }
            TextFieldId::SettingsAllowedHosts => self.settings.form.allowed_hosts.clone(),
            TextFieldId::SettingsAllowedOrigins => self.settings.form.allowed_origins.clone(),
            TextFieldId::AuditTool => self.audit.filter_form.tool.clone(),
            TextFieldId::AuditKeyId => self.audit.filter_form.key_id.clone(),
            TextFieldId::AuditSessionId => self.audit.filter_form.session_id.clone(),
            TextFieldId::FrpListenHost => self.frp.form.listen_host.clone(),
            TextFieldId::FrpListenPort => self.frp.form.listen_port.clone(),
            TextFieldId::FrpProxyBindHost => self.frp.form.proxy_bind_host.clone(),
            TextFieldId::FrpAllowedPorts => self.frp.form.allowed_ports.clone(),
            TextFieldId::FrpHttpPort => self.frp.form.http_port.clone(),
            TextFieldId::FrpHttpsPort => self.frp.form.https_port.clone(),
        }
    }

    pub fn edit_field(&mut self, id: TextFieldId, edit: impl FnOnce(&mut String)) {
        let buffer = match id {
            TextFieldId::KeyName => &mut self.keys.wizard.name,
            TextFieldId::KeyProfile => &mut self.keys.wizard.profile,
            TextFieldId::KeyDomains => &mut self.keys.wizard.allowed_domains,
            TextFieldId::KeyEditProfile => &mut self.keys.edit.profile,
            TextFieldId::KeyEditDomains => &mut self.keys.edit.allowed_domains,
            TextFieldId::SettingsHost => &mut self.settings.form.listen_host,
            TextFieldId::SettingsPort => &mut self.settings.form.listen_port,
            TextFieldId::SettingsExternalUrl => &mut self.settings.form.external_url,
            TextFieldId::SettingsRetention => &mut self.settings.form.retention_days,
            TextFieldId::SettingsUploadRoots => &mut self.settings.form.upload_roots,
            TextFieldId::SettingsDownloadRoot => &mut self.settings.form.download_root,
            TextFieldId::SettingsMaxUpload => &mut self.settings.form.max_upload_bytes,
            TextFieldId::SettingsMaxDownloadFile => &mut self.settings.form.max_download_file_bytes,
            TextFieldId::SettingsMaxDownloadSession => {
                &mut self.settings.form.max_download_session_bytes
            }
            TextFieldId::SettingsAllowedHosts => &mut self.settings.form.allowed_hosts,
            TextFieldId::SettingsAllowedOrigins => &mut self.settings.form.allowed_origins,
            TextFieldId::AuditTool => &mut self.audit.filter_form.tool,
            TextFieldId::AuditKeyId => &mut self.audit.filter_form.key_id,
            TextFieldId::AuditSessionId => &mut self.audit.filter_form.session_id,
            TextFieldId::FrpListenHost => &mut self.frp.form.listen_host,
            TextFieldId::FrpListenPort => &mut self.frp.form.listen_port,
            TextFieldId::FrpProxyBindHost => &mut self.frp.form.proxy_bind_host,
            TextFieldId::FrpAllowedPorts => &mut self.frp.form.allowed_ports,
            TextFieldId::FrpHttpPort => &mut self.frp.form.http_port,
            TextFieldId::FrpHttpsPort => &mut self.frp.form.https_port,
        };
        edit(buffer);
        if matches!(
            id,
            TextFieldId::FrpListenHost
                | TextFieldId::FrpListenPort
                | TextFieldId::FrpProxyBindHost
                | TextFieldId::FrpAllowedPorts
                | TextFieldId::FrpHttpPort
                | TextFieldId::FrpHttpsPort
        ) {
            self.frp.on_form_edited();
        }
    }

    /// Apply one key event to a text buffer; returns true when the text changed.
    pub fn apply_text_key(&mut self, id: TextFieldId, key: &str, key_char: Option<&str>) -> bool {
        if id == TextFieldId::SettingsHost {
            return self.settings.form.apply_listen_host_key(key, key_char);
        }
        let mut changed = false;
        self.edit_field(id, |buf| match key {
            "backspace" => {
                if buf.pop().is_some() {
                    changed = true;
                }
            }
            "enter" | "escape" | "tab" | "up" | "down" | "left" | "right" => {}
            _ => {
                if let Some(ch) = key_char {
                    if !ch.is_empty() && !ch.chars().any(|c| c.is_control()) {
                        buf.push_str(ch);
                        changed = true;
                    }
                }
            }
        });
        if changed {
            match id {
                TextFieldId::KeyProfile => self.keys.on_profile_text_changed(ProfileField::Create),
                TextFieldId::KeyEditProfile => self.keys.on_profile_text_changed(ProfileField::Edit),
                _ => {}
            }
        }
        changed
    }

    /// Replace a UTF-8 byte range inside a text field buffer (caret/selection
    /// editing and IME composition commits). Returns true when the text
    /// changed. Ranges are clamped to character boundaries.
    pub fn replace_field_range(
        &mut self,
        id: TextFieldId,
        range: std::ops::Range<usize>,
        replacement: &str,
    ) -> bool {
        if id == TextFieldId::SettingsHost {
            return self
                .settings
                .form
                .replace_listen_host_range(range, replacement);
        }
        let mut changed = false;
        self.edit_field(id, |buf| {
            changed = crate::text_edit::replace_in_string(buf, range, replacement);
        });
        if changed {
            match id {
                TextFieldId::KeyProfile => self.keys.on_profile_text_changed(ProfileField::Create),
                TextFieldId::KeyEditProfile => self.keys.on_profile_text_changed(ProfileField::Edit),
                _ => {}
            }
        }
        changed
    }

    // ---- request builders ---------------------------------------------------

    pub fn overview_today_request(now_ms: i64) -> RequestSpec {
        let offset = super::overview::local_utc_offset_seconds(now_ms / 1000);
        let (from_ms, to_ms) = super::overview::local_day_bounds_ms(now_ms, offset);
        RequestSpec {
            method: "audit.stats",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"from_ms": from_ms, "to_ms": to_ms}),
            kind: RequestKind::OverviewTodayStats,
        }
    }

    pub fn overview_yesterday_request(now_ms: i64) -> RequestSpec {
        let prev_ms = now_ms.saturating_sub(super::overview::DAY_MS);
        let offset = super::overview::local_utc_offset_seconds(prev_ms / 1000);
        let (from_ms, to_ms) = super::overview::local_day_bounds_ms(prev_ms, offset);
        RequestSpec {
            method: "audit.stats",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"from_ms": from_ms, "to_ms": to_ms}),
            kind: RequestKind::OverviewYesterdayStats,
        }
    }

    pub fn overview_recent_request() -> RequestSpec {
        RequestSpec {
            method: "audit.query",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"limit": 5}),
            kind: RequestKind::OverviewRecent,
        }
    }

    /// Background overview queries (today stats, yesterday comparison, recent
    /// activity). Used by initial load, poll cadence and event refreshes.
    pub fn overview_refresh_requests(now_ms: i64) -> Vec<RequestSpec> {
        vec![
            Self::overview_today_request(now_ms).background(),
            Self::overview_yesterday_request(now_ms).background(),
            Self::overview_recent_request().background(),
        ]
    }

    /// Full background refresh batch for the Overview page: MCP metrics,
    /// recent activity, FRP state (new service card), sessions and approvals.
    pub fn overview_page_requests(now_ms: i64) -> Vec<RequestSpec> {
        let mut specs = Self::overview_refresh_requests(now_ms);
        specs.push(Self::frp_get_request().background());
        specs.push(Self::sessions_list_request().background());
        specs.push(Self::approvals_list_request().background());
        specs
    }

    /// Background refresh batch for the History page: request records, stats,
    /// sessions and approvals all use the existing event builders so polling
    /// shares the same silent apply paths.
    pub fn history_refresh_requests(&self) -> Vec<RequestSpec> {
        vec![
            self.audit_refresh_request(),
            self.audit_stats_request().background(),
            Self::sessions_list_request().background(),
            Self::approvals_list_request().background(),
        ]
    }

    /// One-shot background refresh when entering a workspace. Overview
    /// refreshes immediately on entry/return; Tunnel and History keep their
    /// existing one-shot batches; Keys/Settings stay manual.
    pub fn enter_workspace_requests(&mut self) -> Vec<RequestSpec> {
        match self.workspace {
            Workspace::Overview => Self::overview_page_requests(self.now_unix_ms()),
            Workspace::Tunnel => vec![Self::frp_get_request().background()],
            Workspace::History => self.history_refresh_requests(),
            Workspace::Keys | Workspace::Settings => Vec::new(),
        }
    }

    /// Called from the 1.5s status loop; every 4th poll refreshes the current
    /// workspace (~6s cadence): overview metrics/FRP/sessions/approvals,
    /// Tunnel FRP state or History records/stats/sessions/approvals. Browser
    /// diagnostics refresh about once a minute on the overview page.
    /// Switched-away pages stop polling.
    pub fn overview_poll_requests(&mut self, now_ms: i64) -> Vec<RequestSpec> {
        if self.status_poll_count == 0 || self.status_poll_count % 4 != 0 {
            return Vec::new();
        }
        match self.workspace {
            Workspace::Overview => {
                let mut specs = Self::overview_page_requests(now_ms);
                if self.status_poll_count % 40 == 0 {
                    specs.push(Self::doctor_request().background());
                }
                specs
            }
            Workspace::Tunnel => vec![Self::frp_get_request().background()],
            Workspace::History => self.history_refresh_requests(),
            Workspace::Keys | Workspace::Settings => Vec::new(),
        }
    }

    pub fn status_request() -> RequestSpec {
        RequestSpec {
            method: "system.status",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::Status,
        }
    }

    pub fn doctor_request() -> RequestSpec {
        RequestSpec {
            method: "system.doctor",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::Doctor,
        }
    }

    pub fn pause_request(paused: bool) -> RequestSpec {
        RequestSpec {
            method: "system.pause",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"paused": paused}),
            kind: RequestKind::Pause,
        }
    }

    pub fn keys_list_request() -> RequestSpec {
        RequestSpec {
            method: "keys.list",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::KeysList,
        }
    }

    pub fn profiles_request() -> RequestSpec {
        RequestSpec {
            method: "profiles.list",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::ProfilesList,
        }
    }

    pub fn profile_create_request(name: &str) -> RequestSpec {
        RequestSpec {
            method: "profiles.create",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"name": name.trim()}),
            kind: RequestKind::ProfileCreate {
                name: name.trim().to_string(),
            },
        }
    }

    pub fn queue_request(&mut self, spec: RequestSpec) {
        self.queued_requests.push(spec);
    }

    pub fn take_queued_requests(&mut self) -> Vec<RequestSpec> {
        std::mem::take(&mut self.queued_requests)
    }

    /// Called when a text field receives focus: Profile fields open their
    /// dropdown (triggering a load from Idle); other fields close any open one.
    pub fn on_field_focused(&mut self, id: TextFieldId) {
        match id {
            TextFieldId::KeyProfile => {
                if self.keys.open_profile_dropdown(ProfileField::Create) {
                    self.queued_requests.push(Self::profiles_request().background());
                }
            }
            TextFieldId::KeyEditProfile => {
                if self.keys.open_profile_dropdown(ProfileField::Edit) {
                    self.queued_requests.push(Self::profiles_request().background());
                }
            }
            _ => self.keys.close_profile_dropdown(),
        }
    }

    /// User clicked 创建 Key. Resolves the Profile binding to a runtime ID,
    /// waits for a loading/failed list, or opens the new-Profile confirmation.
    pub fn submit_key_create(&mut self) {
        if self.keys.profile_dialog.is_some() {
            return;
        }
        if let Err(err) = self.keys.wizard.validate() {
            self.record_local_failure(Workspace::Keys, err);
            return;
        }
        self.resolve_profile_submit(ProfileField::Create, KeySubmitAction::CreateKey);
    }

    /// User clicked 保存权限. Same Profile resolution/confirmation flow as
    /// create; the continuation updates the currently selected key.
    pub fn submit_key_update(&mut self) {
        if self.keys.profile_dialog.is_some() {
            return;
        }
        if let Err(err) = self.keys.validate_update_base() {
            self.record_local_failure(Workspace::Keys, err);
            return;
        }
        let key_id = self.keys.edit.key_id.clone().unwrap_or_default();
        self.resolve_profile_submit(
            ProfileField::Edit,
            KeySubmitAction::UpdateKey { key_id },
        );
    }

    fn continue_key_update(&mut self, key_id: &str) {
        if self.keys.selected_id.as_deref() != Some(key_id)
            || self.keys.edit.key_id.as_deref() != Some(key_id)
        {
            self.keys.pending_submit = None;
            return;
        }
        self.submit_key_update();
    }

    fn resolve_profile_submit(&mut self, field: ProfileField, action: KeySubmitAction) {
        if let KeySubmitAction::UpdateKey { key_id } = &action {
            if self.keys.selected_id.as_deref() != Some(key_id.as_str())
                || self.keys.edit.key_id.as_deref() != Some(key_id.as_str())
            {
                self.keys.pending_submit = None;
                return;
            }
        }
        let input = self.keys.profile_text(field).trim().to_string();
        if input.is_empty() {
            self.record_local_failure(Workspace::Keys, "invalid_profile: Profile 不能为空".to_string());
            return;
        }
        match self.keys.profile_load.clone() {
            ProfileLoadState::Idle | ProfileLoadState::Failed(_) => {
                self.keys.pending_submit = Some(action);
                self.keys.profile_load = ProfileLoadState::Loading;
                self.keys.ensure_profile_dropdown(field);
                if let Some(dd) = self.keys.profile_dropdown.as_mut() {
                    dd.hint = None;
                }
                self.queued_requests.push(Self::profiles_request().background());
                return;
            }
            ProfileLoadState::Loading => {
                self.keys.pending_submit = Some(action);
                self.keys.ensure_profile_dropdown(field);
                return;
            }
            ProfileLoadState::Loaded => {}
        }
        self.keys.pending_submit = None;
        match self.keys.profile_match(field) {
            ProfileMatch::Resolved { id, .. } => {
                let _ = self.keys.select_profile(field, &id);
                let built = match action {
                    KeySubmitAction::CreateKey => self.key_create_request(),
                    KeySubmitAction::UpdateKey { .. } => self.key_update_request(),
                };
                match built {
                    Ok(spec) => self.queued_requests.push(spec.user()),
                    Err(err) => self.record_local_failure(Workspace::Keys, err),
                }
            }
            ProfileMatch::Ambiguous => {
                self.keys.ensure_profile_dropdown(field);
                if let Some(dd) = self.keys.profile_dropdown.as_mut() {
                    dd.hint = Some(PROFILE_AMBIGUOUS_HINT.to_string());
                }
                self.record_local_failure(
                    Workspace::Keys,
                    format!("invalid_profile: {PROFILE_AMBIGUOUS_HINT}"),
                );
            }
            ProfileMatch::Empty => {
                self.record_local_failure(Workspace::Keys, "invalid_profile: Profile 不能为空".to_string());
            }
            ProfileMatch::NotFound => {
                self.keys.close_profile_dropdown();
                self.keys.profile_dialog = Some(ProfileCreateDialog {
                    field,
                    input,
                    action,
                    state: ProfileCreateDialogState::Confirm,
                });
            }
        }
    }

    /// "新建并继续" / "重试创建": start (or re-start) profiles.create once.
    pub fn start_profile_create(&mut self) -> Option<RequestSpec> {
        let name = self.keys.begin_profile_create()?;
        Some(Self::profile_create_request(&name))
    }

    /// Modal primary action: create/retry, or for unsupported runtimes close
    /// the dialog and refresh the Profile list before returning to selection.
    pub fn profile_dialog_primary(&mut self) -> Option<RequestSpec> {
        match self.keys.profile_dialog.as_ref().map(|d| d.state.clone()) {
            Some(ProfileCreateDialogState::Unsupported) => {
                let field = self
                    .keys
                    .profile_dialog
                    .take()
                    .map(|d| d.field)
                    .unwrap_or(ProfileField::Create);
                self.keys.profile_dropdown = Some(ProfileDropdownState {
                    field,
                    active_index: None,
                    hint: None,
                    ignore_filter: true,
                });
                self.keys.profile_load = ProfileLoadState::Loading;
                self.queued_requests.push(Self::profiles_request().user());
                None
            }
            Some(ProfileCreateDialogState::Confirm) | Some(ProfileCreateDialogState::Failed(_)) => {
                self.start_profile_create()
            }
            _ => None,
        }
    }

    pub fn select_profile_option(&mut self, field: ProfileField, profile_id: &str) -> bool {
        let changed = self.keys.select_profile(field, profile_id);
        if changed && self.last_action_is_error && self.keys.error.is_none() {
            self.last_error = None;
            self.last_action = self.last_non_error_action.clone();
            self.last_action_is_error = false;
        }
        changed
    }

    pub fn retry_profiles_load(&mut self) {
        if matches!(self.keys.profile_load, ProfileLoadState::Loading) {
            return;
        }
        self.keys.profile_load = ProfileLoadState::Loading;
        self.queued_requests.push(Self::profiles_request().user());
    }

    pub fn cancel_profile_create(&mut self) -> bool {
        self.keys.cancel_profile_create()
    }

    /// Global Esc handling: close the Profile dialog if open, else the dropdown.
    pub fn handle_escape(&mut self) -> bool {
        if self.keys.profile_dialog.is_some() {
            return self.keys.cancel_profile_create();
        }
        if self.keys.profile_dropdown.is_some() {
            self.keys.close_profile_dropdown();
            return true;
        }
        if self.settings.close_listen_host_dropdown() {
            return true;
        }
        false
    }

    pub fn key_create_request(&self) -> Result<RequestSpec, String> {
        Ok(RequestSpec {
            method: "keys.create",
            origin: RequestOrigin::User,
            seq: 0,
            params: self.keys.build_create_params()?,
            kind: RequestKind::KeyCreate,
        })
    }

    pub fn key_rotate_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "keys.rotate",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id}),
            kind: RequestKind::KeyRotate { id: id.to_string() },
        }
    }

    pub fn key_toggle_disabled_request(id: &str, disabled: bool) -> RequestSpec {
        RequestSpec {
            method: "keys.update",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id, "disabled": disabled}),
            kind: RequestKind::KeySetDisabled {
                id: id.to_string(),
                disabled,
            },
        }
    }

    pub fn key_update_request(&self) -> Result<RequestSpec, String> {
        Ok(RequestSpec {
            method: "keys.update",
            origin: RequestOrigin::User,
            seq: 0,
            params: self.keys.build_update_params()?,
            kind: RequestKind::KeyUpdate,
        })
    }

    pub fn key_revoke_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "keys.revoke",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id}),
            kind: RequestKind::KeyRevoke { id: id.to_string() },
        }
    }

    pub fn settings_get_request() -> RequestSpec {
        RequestSpec {
            method: "settings.get",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::SettingsGet,
        }
    }

    pub fn settings_update_request(&self) -> Result<RequestSpec, String> {
        Ok(RequestSpec {
            method: "settings.update",
            origin: RequestOrigin::User,
            seq: 0,
            params: self.settings.build_update_params()?,
            kind: RequestKind::SettingsUpdate,
        })
    }

    pub fn audit_query_request(&mut self) -> RequestSpec {
        let params = self.audit.begin_query();
        RequestSpec {
            method: "audit.query",
            origin: RequestOrigin::User,
            seq: 0,
            params,
            kind: RequestKind::AuditQuery,
        }
    }

    pub fn audit_next_request(&mut self) -> Result<RequestSpec, String> {
        Ok(RequestSpec {
            method: "audit.query",
            origin: RequestOrigin::User,
            seq: 0,
            params: self.audit.prepare_next()?,
            kind: RequestKind::AuditNextPage,
        })
    }

    pub fn audit_prev_request(&mut self) -> Result<RequestSpec, String> {
        Ok(RequestSpec {
            method: "audit.query",
            origin: RequestOrigin::User,
            seq: 0,
            params: self.audit.prepare_prev()?,
            kind: RequestKind::AuditPrevPage,
        })
    }

    /// Background refresh of the already-applied audit filter (never the
    /// unsubmitted filter draft), preserving filters and selected rows.
    pub fn audit_refresh_request(&self) -> RequestSpec {
        RequestSpec {
            method: "audit.query",
            origin: RequestOrigin::Background,
            seq: 0,
            params: self.audit.refresh_query_params(),
            kind: RequestKind::AuditRefresh,
        }
    }

    /// User-initiated manual refresh of the already-applied audit filter
    /// (does not commit unsubmitted filter draft edits).
    pub fn audit_manual_refresh_request(&self) -> RequestSpec {
        RequestSpec {
            method: "audit.query",
            origin: RequestOrigin::User,
            seq: 0,
            params: self.audit.refresh_query_params(),
            kind: RequestKind::AuditQuery,
        }
    }

    pub fn audit_stats_request(&self) -> RequestSpec {
        RequestSpec {
            method: "audit.stats",
            origin: RequestOrigin::User,
            seq: 0,
            params: self.audit.stats_params(&self.audit.filter),
            kind: RequestKind::AuditStats,
        }
    }

    pub fn screenshot_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "screenshots.get",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id}),
            kind: RequestKind::Screenshot { id: id.to_string() },
        }
    }

    pub fn sessions_list_request() -> RequestSpec {
        RequestSpec {
            method: "sessions.list",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::SessionsList,
        }
    }

    pub fn approvals_list_request() -> RequestSpec {
        RequestSpec {
            method: "approvals.list",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::ApprovalsList,
        }
    }

    pub fn session_detail_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "sessions.get",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id}),
            kind: RequestKind::SessionDetail { id: id.to_string() },
        }
    }

    pub fn session_audit_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "audit.session",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"session_id": id, "limit": 50}),
            kind: RequestKind::SessionAudit { id: id.to_string() },
        }
    }

    pub fn session_cancel_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "sessions.cancel",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id}),
            kind: RequestKind::SessionCancel { id: id.to_string() },
        }
    }

    pub fn session_close_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "sessions.close",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id}),
            kind: RequestKind::SessionClose { id: id.to_string() },
        }
    }

    pub fn session_recover_request(id: &str) -> RequestSpec {
        RequestSpec {
            method: "sessions.recover",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({"id": id}),
            kind: RequestKind::SessionRecover { id: id.to_string() },
        }
    }

    pub fn approval_decision_request(&self, approve: bool) -> Result<RequestSpec, String> {
        let params = self.sessions.build_decision_params(approve)?;
        let id = params
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Ok(RequestSpec {
            method: "approvals.decide",
            origin: RequestOrigin::User,
            seq: 0,
            params,
            kind: RequestKind::ApprovalDecide { id, approve },
        })
    }

    pub fn frp_get_request() -> RequestSpec {
        RequestSpec {
            method: "frp.get",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpGet,
        }
    }

    pub fn frp_refresh_request() -> RequestSpec {
        RequestSpec {
            method: "frp.refresh",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpRefresh,
        }
    }

    pub fn frp_save_draft_request(&self) -> Result<RequestSpec, FrpFormError> {
        self.frp.validate(false)?;
        let params = self.frp.form_params()?;
        Ok(RequestSpec {
            method: "frp.save_draft",
            origin: RequestOrigin::User,
            seq: 0,
            params,
            kind: RequestKind::FrpSaveDraft,
        })
    }

    pub fn frp_discard_draft_request() -> RequestSpec {
        RequestSpec {
            method: "frp.discard_draft",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpDiscardDraft,
        }
    }

    pub fn frp_generate_token_request() -> RequestSpec {
        RequestSpec {
            method: "frp.generate_token",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpGenerateToken,
        }
    }

    pub fn frp_apply_request(&self, start: bool) -> Result<RequestSpec, FrpFormError> {
        self.frp.validate(true)?;
        let params = self.frp.form_params()?;
        let mut params = params;
        if let Some(obj) = params.as_object_mut() {
            obj.insert("start".to_string(), json!(start));
        }
        Ok(RequestSpec {
            method: "frp.apply",
            origin: RequestOrigin::User,
            seq: 0,
            params,
            kind: RequestKind::FrpApply { start },
        })
    }

    pub fn frp_start_request() -> RequestSpec {
        RequestSpec {
            method: "frp.start",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpStart,
        }
    }

    pub fn frp_stop_request() -> RequestSpec {
        RequestSpec {
            method: "frp.stop",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpStop,
        }
    }

    pub fn frp_restart_request() -> RequestSpec {
        RequestSpec {
            method: "frp.restart",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpRestart,
        }
    }

    pub fn frp_restore_and_start_request() -> RequestSpec {
        RequestSpec {
            method: "frp.restore_and_start",
            origin: RequestOrigin::User,
            seq: 0,
            params: json!({}),
            kind: RequestKind::FrpRestoreAndStart,
        }
    }

    fn frp_apply_feedback(value: &Value) -> String {
        let state = value.get("state").unwrap_or(value);
        let status = state.get("status").and_then(Value::as_str).unwrap_or("");
        let running = state.get("running").and_then(Value::as_bool).unwrap_or(false);
        if running || status == "running" {
            "已校验并应用配置，frps 运行中".to_string()
        } else if status == "disabled" {
            "已校验并应用配置".to_string()
        } else {
            "已校验并应用配置（frps 已停止，可点击启动服务）".to_string()
        }
    }

    pub fn initial_refresh_requests(&mut self) -> Vec<RequestSpec> {
        let mut out = vec![
            Self::doctor_request().background(),
            Self::settings_get_request().background(),
            Self::keys_list_request().background(),
            Self::profiles_request().background(),
            Self::sessions_list_request().background(),
            Self::approvals_list_request().background(),
            Self::frp_get_request().background(),
        ];
        out.push(self.audit_query_request().background());
        out.push(self.audit_stats_request().background());
        out.extend(Self::overview_refresh_requests(unix_now_ms()));
        out
    }

    fn auto_refresh_key(kind: &RequestKind) -> Option<&'static str> {
        match kind {
            RequestKind::FrpGet => Some("frp_get"),
            RequestKind::AuditRefresh => Some("audit_refresh"),
            RequestKind::AuditStats => Some("audit_stats"),
            RequestKind::SessionsList => Some("sessions_list"),
            RequestKind::ApprovalsList => Some("approvals_list"),
            RequestKind::OverviewTodayStats => Some("overview_today_stats"),
            RequestKind::OverviewYesterdayStats => Some("overview_yesterday_stats"),
            RequestKind::OverviewRecent => Some("overview_recent"),
            RequestKind::Doctor => Some("doctor"),
            _ => None,
        }
    }

    pub fn is_auto_refresh_pending(&self, kind: &RequestKind) -> bool {
        // Overview-only metric queries stay page-scoped: events arriving on
        // other pages may still fire them silently, but they must not enter
        // another page's in-flight set (or block its own refresh cadence).
        let is_overview_metric = matches!(
            kind,
            RequestKind::OverviewTodayStats
                | RequestKind::OverviewYesterdayStats
                | RequestKind::OverviewRecent
        );
        if is_overview_metric && self.workspace != Workspace::Overview {
            return false;
        }
        Self::auto_refresh_key(kind)
            .is_some_and(|key| self.auto_refresh_pending.contains_key(key))
    }

    /// Issue a request produced by the page auto-refresh/event paths and mark
    /// its domain in flight so duplicate event/poll requests coalesce.
    pub fn issue_auto_refresh_request(&mut self, spec: RequestSpec) -> RequestSpec {
        let track_pending = {
            let kind = &spec.kind;
            let is_overview_metric = matches!(
                kind,
                RequestKind::OverviewTodayStats
                    | RequestKind::OverviewYesterdayStats
                    | RequestKind::OverviewRecent
            );
            !is_overview_metric || self.workspace == Workspace::Overview
        };
        let issued = self.issue_request(spec);
        if issued.origin == RequestOrigin::Background && track_pending {
            if let Some(key) = Self::auto_refresh_key(&issued.kind) {
                self.auto_refresh_pending.insert(key, issued.seq);
            }
        }
        issued
    }

    pub fn pending_auto_refresh_kinds(&self) -> Vec<&'static str> {
        self.auto_refresh_pending.keys().copied().collect()
    }

    fn clear_pending_auto_refresh(&mut self, kind: &RequestKind, seq: u64) {
        if let Some(key) = Self::auto_refresh_key(kind) {
            if self.auto_refresh_pending.get(key).copied() == Some(seq) {
                self.auto_refresh_pending.remove(key);
            }
        }
    }

    fn auto_refresh_health_key(&self, kind: &RequestKind) -> Option<&'static str> {
        match (self.workspace, kind) {
            (Workspace::Tunnel, RequestKind::FrpGet) => Some("tunnel"),
            (Workspace::History, RequestKind::AuditRefresh) => Some("history.records"),
            (Workspace::History, RequestKind::AuditStats) => Some("history.stats"),
            (Workspace::History, RequestKind::SessionsList) => Some("history.sessions"),
            (Workspace::History, RequestKind::ApprovalsList) => Some("history.approvals"),
            _ => None,
        }
    }

    fn note_background_refresh_success(&mut self, kind: &RequestKind) {
        if let Some(key) = self.auto_refresh_health_key(kind) {
            self.auto_refresh.note_success(key);
        }
    }

    fn note_background_refresh_failure(&mut self, kind: &RequestKind, err: &SidecarError) {
        let Some(key) = self.auto_refresh_health_key(kind) else {
            return;
        };
        let message = Self::background_error_message(kind, err);
        self.auto_refresh.note_failure(key, message);
    }

    fn background_error_message(kind: &RequestKind, err: &SidecarError) -> String {
        if Self::is_frp_kind(kind) {
            return Self::error_message_for_kind(kind, err);
        }
        if let SidecarError::Remote(remote) = err {
            let message = remote.message.trim();
            if !message.is_empty() {
                return message.to_string();
            }
        }
        err.to_string()
    }

    /// Assign a monotonic sequence to a request before dispatch. User actions
    /// keep origin User; background refreshes must carry Background.
    pub fn issue_request(&mut self, mut spec: RequestSpec) -> RequestSpec {
        self.next_request_seq += 1;
        spec.seq = self.next_request_seq;
        if matches!(spec.kind, RequestKind::ProfilesList) {
            self.keys.begin_profiles_request();
        }
        #[cfg(feature = "acceptance")]
        {
            self.request_log.push(spec.clone());
            if self.request_log.len() > 64 {
                self.request_log.remove(0);
            }
        }
        spec
    }

    /// Background refresh requests triggered by a sidecar event. They are
    /// always marked Background so they update state without overwriting the
    /// most recent user operation feedback.
    pub fn background_specs_for_event(&self, event: &Event) -> Vec<RequestSpec> {
        let mut specs = Vec::new();
        let now_ms = unix_now_ms();
        let data = event.data.as_ref();
        let id = data
            .and_then(|d| d.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let session_id = data
            .and_then(|d| d.get("session_id"))
            .and_then(Value::as_str)
            .unwrap_or(id);
        let selected = self
            .sessions
            .selected_session_id
            .as_deref()
            .unwrap_or("");
        if event.event == "session.updated" {
            specs.push(Self::sessions_list_request().background());
            specs.push(Self::approvals_list_request().background());
            if !id.is_empty() && selected == id {
                specs.push(Self::session_detail_request(id).background());
                specs.push(Self::session_audit_request(id).background());
            }
        } else if event.event.starts_with("approval.") {
            specs.push(Self::approvals_list_request().background());
            specs.push(Self::sessions_list_request().background());
            if !session_id.is_empty() && selected == session_id {
                specs.push(Self::session_detail_request(session_id).background());
                specs.push(Self::session_audit_request(session_id).background());
            }
        } else if event.event == "keys.updated" {
            specs.push(Self::keys_list_request().background());
        } else if event.event == "frp.updated" {
            specs.push(Self::frp_get_request().background());
        } else if event.event == "settings.updated" || event.event == "service.updated" {
            specs.push(Self::status_request().background());
            specs.push(Self::settings_get_request().background());
        } else if event.event == "audit.updated" {
            specs.push(Self::audit_refresh_request(self));
            specs.push(Self::audit_stats_request(self).background());
        }
        if matches!(
            event.event.as_str(),
            "session.updated"
                | "keys.updated"
                | "service.updated"
                | "settings.updated"
                | "audit.updated"
        ) || event.event.starts_with("approval.")
        {
            specs.extend(Self::overview_refresh_requests(now_ms));
        }
        specs
    }

    /// Open the session detail sub-page: sets `detail_open`, selects the
    /// session and loads `sessions.get` + `audit.session`.
    pub fn session_open_requests(&mut self, id: &str) -> Vec<RequestSpec> {
        self.sessions.begin_detail(id);
        vec![
            Self::session_detail_request(id),
            Self::session_audit_request(id).background(),
        ]
    }

    pub fn close_session_detail(&mut self) {
        self.sessions.close_detail();
    }

    pub fn set_detail_tab(&mut self, tab: super::sessions::SessionDetailTab) {
        self.sessions.set_detail_tab(tab);
    }

    /// Title for the session detail page: session title, else
    /// `<Key 名> 的浏览器会话`, else short id.
    pub fn session_detail_title(&self) -> String {
        let Some(session) = self.sessions.selected_session.as_ref().or_else(|| {
            self.sessions
                .selected_session_id
                .as_deref()
                .and_then(|id| self.sessions.sessions.iter().find(|s| s.id == id))
        }) else {
            return "会话详情".into();
        };
        let key_name = self
            .keys
            .keys
            .iter()
            .find(|k| k.id == session.key_id)
            .map(|k| k.name.as_str());
        super::overview::session_display_title(session, key_name)
    }

    /// Derive the approval dialog details from the open dialog + cached
    /// sessions/keys; falls back to `—` when related records are missing.
    pub fn approval_dialog_view(&self) -> Option<ApprovalDialogView> {
        let dialog = self.sessions.dialog.as_ref()?;
        let approval = self
            .sessions
            .approvals
            .iter()
            .find(|a| a.id == dialog.approval_id);
        let key_id = approval.map(|a| a.key_id.as_str()).unwrap_or("");
        let key = self.keys.keys.iter().find(|k| k.id == key_id);
        let session = self
            .sessions
            .sessions
            .iter()
            .find(|s| s.id == dialog.session_id)
            .or_else(|| {
                self.sessions
                    .selected_session
                    .as_ref()
                    .filter(|s| s.id == dialog.session_id)
            });
        let key_display = if let Some(k) = key {
            if k.name.trim().is_empty() {
                super::overview::short_token(&k.id)
            } else {
                format!("{} · {}", k.name, super::overview::short_token(&k.id))
            }
        } else if !key_id.is_empty() {
            super::overview::short_token(key_id)
        } else {
            "—".to_string()
        };
        let profile = session
            .map(|s| s.profile.as_str())
            .filter(|p| !p.is_empty())
            .or_else(|| key.map(|k| k.profile.as_str()).filter(|p| !p.is_empty()))
            .unwrap_or("—")
            .to_string();
        let current_page = session
            .map(|s| super::overview::url_host(&s.current_url))
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "—".to_string());
        let space_name = session
            .map(|s| {
                if !s.space_name.is_empty() {
                    s.space_name.clone()
                } else if !s.space_id.is_empty() {
                    s.space_id.clone()
                } else {
                    "—".to_string()
                }
            })
            .unwrap_or_else(|| "—".to_string());
        Some(ApprovalDialogView {
            approval_id: dialog.approval_id.clone(),
            key_display,
            session_id: if dialog.session_id.is_empty() {
                "—".to_string()
            } else {
                dialog.session_id.clone()
            },
            profile,
            current_page,
            space_name,
            reason: dialog.reason.clone(),
            remaining_seconds: dialog.remaining_seconds,
            expired: dialog.expired,
        })
    }

    /// Error currently rendered inline inside the active workspace view.
    pub fn workspace_error(&self) -> Option<&str> {
        match self.workspace {
            Workspace::Overview => self.overview.error.as_deref(),
            Workspace::Keys => self.keys.error.as_deref(),
            Workspace::Settings => self.settings.error.as_deref(),
            Workspace::Tunnel => self.frp.error.as_deref(),
            Workspace::History => self
                .sessions
                .error
                .as_deref()
                .or(self.audit.error.as_deref()),
        }
    }

    /// Text for the global error banner, or None when the active workspace
    /// already renders the same error inline (prevents duplicate banners).
    pub fn global_error_banner(&self) -> Option<String> {
        let inline = self.workspace_error();
        if let Some(action) = &self.last_action {
            if self.last_error.is_some() {
                let bare = action.strip_prefix("操作失败：").unwrap_or(action.as_str());
                if inline == Some(bare) || inline == Some(action.as_str()) {
                    return None;
                }
                return Some(format!("执行结果：{action}"));
            }
            return None;
        }
        self.last_error
            .as_ref()
            .filter(|err| inline != Some(err.as_str()))
            .cloned()
    }

    /// Record a local validation/error failure as the latest user feedback.
    /// Bumps the sequence guard so late responses from earlier requests cannot
    /// overwrite it.
    pub fn record_local_failure(&mut self, workspace: Workspace, message: impl Into<String>) {
        self.record_local_failure_field(workspace, None, message);
    }

    /// Record a local validation/error failure with an optional localized
    /// field id (used by the 内网穿透 form and server field errors).
    pub fn record_local_failure_field(
        &mut self,
        workspace: Workspace,
        field: Option<String>,
        message: impl Into<String>,
    ) {
        self.next_request_seq += 1;
        let seq = self.next_request_seq;
        self.last_feedback_seq = seq;
        let message = message.into();
        self.last_action = Some(format!("操作失败：{message}"));
        self.last_action_is_error = true;
        self.last_error = Some(message.clone());
        self.notify(
            NotificationLevel::Error,
            Self::workspace_source(workspace),
            format!("操作失败：{message}"),
        );
        match workspace {
            Workspace::Overview => self.overview.set_error(message),
            Workspace::Keys => self.keys.set_error(message),
            Workspace::Settings => self.settings.set_error(message),
            Workspace::Tunnel => self.frp.set_error_with_field(field, message),
            Workspace::History => {
                self.audit.set_error(message.clone());
                self.sessions.set_error(message);
            }
        }
    }

    // ---- result application -------------------------------------------------

    fn fail(&mut self, kind: &RequestKind, message: String, field: Option<String>) {
        self.last_error = Some(message.clone());
        self.last_action = Some(format!("操作失败：{message}"));
        self.last_action_is_error = true;
        self.notify(
            NotificationLevel::Error,
            Self::kind_source(kind),
            format!("操作失败：{message}"),
        );
        match kind {
            RequestKind::Status
            | RequestKind::Doctor
            | RequestKind::Pause
            | RequestKind::OverviewTodayStats
            | RequestKind::OverviewYesterdayStats
            | RequestKind::OverviewRecent => self.overview.set_error(message),
            RequestKind::KeysList
            | RequestKind::KeyCreate
            | RequestKind::KeyRotate { .. }
            | RequestKind::KeySetDisabled { .. }
            | RequestKind::KeyUpdate
            | RequestKind::KeyRevoke { .. }
            | RequestKind::ProfileCreate { .. } => self.keys.set_error(message),
            RequestKind::ProfilesList => {
                self.keys.set_profile_load_failed(message.clone());
                self.keys.set_error(message);
            }
            RequestKind::SettingsGet | RequestKind::SettingsUpdate => {
                self.settings.set_error(message)
            }
            RequestKind::FrpGet
            | RequestKind::FrpRefresh
            | RequestKind::FrpSaveDraft
            | RequestKind::FrpDiscardDraft
            | RequestKind::FrpGenerateToken
            | RequestKind::FrpApply { .. }
            | RequestKind::FrpStart
            | RequestKind::FrpStop
            | RequestKind::FrpRestart
            | RequestKind::FrpRestoreAndStart => {
                self.frp.set_error_with_field(field, message)
            }
            RequestKind::AuditQuery
            | RequestKind::AuditNextPage
            | RequestKind::AuditPrevPage
            | RequestKind::AuditRefresh
            | RequestKind::AuditStats
            | RequestKind::Screenshot { .. } => self.audit.set_error(message),
            RequestKind::SessionsList
            | RequestKind::ApprovalsList
            | RequestKind::SessionDetail { .. }
            | RequestKind::SessionAudit { .. }
            | RequestKind::ApprovalDecide { .. }
            | RequestKind::SessionCancel { .. }
            | RequestKind::SessionClose { .. }
            | RequestKind::SessionRecover { .. } => self.sessions.set_error(message),
        }
    }

    fn succeed(&mut self, kind: &RequestKind, message: impl Into<String>) {
        let message = message.into();
        self.last_error = None;
        self.last_action = Some(message.clone());
        self.last_action_is_error = false;
        self.last_non_error_action = Some(message.clone());
        self.notify(NotificationLevel::Success, Self::kind_source(kind), message);
    }

    /// A silent/state-only success (e.g. SessionDetail/SessionAudit) resolves
    /// a stale failure banner without inventing or overwriting explicit
    /// operation feedback: clear `last_error`; if the current banner is an
    /// error, restore the previous explicit success action (or no banner).
    fn clear_failure_feedback_after_success(&mut self) {
        self.last_error = None;
        if self.last_action_is_error {
            self.last_action = self.last_non_error_action.clone();
            self.last_action_is_error = false;
        }
    }

    fn apply_inner(&mut self, kind: &RequestKind, value: &Value) -> Result<Option<String>, String> {
        match kind {
            RequestKind::Status => {
                let status = self.overview.apply_status_value(value)?;
                self.overview.status = Some(status.clone());
                let msg = format!("已刷新状态：{}", self.overview.summary_line);
                self.overview.last_result = Some(msg.clone());
                if !status.url.is_empty() {
                    self.connection_url = status.url.clone();
                } else if self.settings.url.is_empty() {
                    self.connection_url.clear();
                }
                Ok(Some(msg))
            }
            RequestKind::Doctor => {
                let report = self.overview.apply_doctor_value(value)?;
                self.overview.doctor_checked_unix = Some(self.now_unix());
                let summary = report.summary();
                self.overview.last_result = Some(summary.clone());
                Ok(Some(summary))
            }
            RequestKind::Pause => {
                let status = self.overview.apply_status_value(value)?;
                self.overview.status = Some(status.clone());
                if !status.url.is_empty() {
                    self.connection_url = status.url.clone();
                } else if self.settings.url.is_empty() {
                    self.connection_url.clear();
                }
                let msg = if status.paused {
                    "服务已全局暂停：新调用将被拒绝，在途调用已取消"
                } else {
                    "服务已恢复运行"
                };
                self.overview.last_result = Some(msg.into());
                Ok(Some(msg.into()))
            }
            RequestKind::OverviewTodayStats => {
                self.overview.apply_today_stats(value)?;
                Ok(None)
            }
            RequestKind::OverviewYesterdayStats => {
                self.overview.apply_yesterday_stats(value)?;
                Ok(None)
            }
            RequestKind::OverviewRecent => {
                self.overview.apply_recent(value)?;
                Ok(None)
            }
            RequestKind::KeysList => {
                self.keys.apply_list_result(value)?;
                let msg = format!("已加载 Key：{} 个", self.keys.keys.len());
                self.keys.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::ProfilesList => {
                self.keys.apply_profiles_result(value)?;
                if let Some(action) = self.keys.pending_submit.take() {
                    match action {
                        KeySubmitAction::CreateKey => self.submit_key_create(),
                        KeySubmitAction::UpdateKey { key_id } => {
                            self.continue_key_update(&key_id)
                        }
                    }
                }
                Ok(Some(format!(
                    "已加载运行时 Profile：{} 个",
                    self.keys.profiles.len()
                )))
            }
            RequestKind::ProfileCreate { .. } => {
                let flow: ProfileCreatedFlow = self.keys.apply_profile_create_result(value)?;
                let msg = format!("已创建 Profile：{}", flow.profile_name);
                // Refresh the live list and continue the interrupted Key
                // create/save with the returned runtime Profile ID.
                self.queued_requests.push(Self::profiles_request().background());
                let built = match &flow.action {
                    KeySubmitAction::CreateKey => self.key_create_request(),
                    KeySubmitAction::UpdateKey { key_id } => {
                        if self.keys.selected_id.as_deref() == Some(key_id.as_str())
                            && self.keys.edit.key_id.as_deref() == Some(key_id.as_str())
                        {
                            self.key_update_request()
                        } else {
                            Err("selected key changed".to_string())
                        }
                    }
                };
                match built {
                    Ok(spec) => {
                        self.keys.last_result = Some(msg.clone());
                        self.queued_requests.push(spec.user());
                        Ok(Some(msg))
                    }
                    Err(_) => {
                        self.keys.last_result = None;
                        self.keys.set_error(PROFILE_CREATED_KEY_FAILED_TEXT);
                        Err(PROFILE_CREATED_KEY_FAILED_TEXT.to_string())
                    }
                }
            }
            RequestKind::KeyCreate => {
                self.keys.apply_create_result(value)?;
                Ok(self.keys.last_result.clone())
            }
            RequestKind::KeyRotate { .. } => {
                self.keys.apply_rotate_result(value)?;
                Ok(self.keys.last_result.clone())
            }
            RequestKind::KeySetDisabled { id, disabled } => {
                self.keys.apply_update_result(value)?;
                let msg = format!(
                    "已{} Key：{}",
                    if *disabled { "禁用" } else { "启用" },
                    id
                );
                self.keys.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::KeyUpdate => {
                self.keys.apply_update_result(value)?;
                Ok(self.keys.last_result.clone())
            }
            RequestKind::KeyRevoke { .. } => {
                self.keys.apply_revoke_result(value)?;
                Ok(self.keys.last_result.clone())
            }
            RequestKind::SettingsGet => {
                self.settings.apply_get_result(value)?;
                let url = self.settings.effective_url();
                self.connection_url = url.clone();
                let msg = format!("已加载监听与数据设置：{url}");
                self.settings.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::SettingsUpdate => {
                self.settings.apply_update_result(value)?;
                let url = self.settings.effective_url();
                self.connection_url = url;
                Ok(self.settings.last_result.clone())
            }
            RequestKind::AuditQuery => {
                self.audit.apply_page_result(value, PageApplyMode::First)?;
                let now = self.now_unix_ms();
                self.audit.mark_refreshed(now);
                Ok(self.audit.last_result.clone())
            }
            RequestKind::AuditNextPage => {
                self.audit.apply_page_result(value, PageApplyMode::Next)?;
                Ok(self.audit.last_result.clone())
            }
            RequestKind::AuditPrevPage => {
                self.audit.apply_page_result(value, PageApplyMode::Prev)?;
                Ok(self.audit.last_result.clone())
            }
            RequestKind::AuditRefresh => {
                self.audit.apply_page_result(value, PageApplyMode::Refresh)?;
                let now = self.now_unix_ms();
                self.audit.mark_refreshed(now);
                Ok(None)
            }
            RequestKind::AuditStats => {
                self.audit.apply_stats_result(value)?;
                Ok(self.audit.last_result.clone())
            }
            RequestKind::Screenshot { id } => {
                self.audit.apply_screenshot_result(id, value)?;
                Ok(self.audit.last_result.clone())
            }
            RequestKind::SessionsList => {
                self.sessions.apply_sessions_list(value)?;
                Ok(self.sessions.last_result.clone())
            }
            RequestKind::ApprovalsList => {
                self.sessions.apply_approvals_list(value)?;
                let pending = self.sessions.pending_approvals().len();
                Ok(Some(format!("已加载授权请求：{pending} 个待处理")))
            }
            RequestKind::SessionDetail { .. } => {
                // Detail load/refresh keeps its inline blue "已加载会话详情"
                // notice inside the detail page only; it must not raise a
                // second global green "执行结果" banner (which would duplicate
                // the message and shrink the workspace scroll viewport).
                self.sessions.apply_session_detail(value)?;
                Ok(None)
            }
            RequestKind::SessionAudit { .. } => {
                self.sessions.apply_audit_page(value)?;
                Ok(Some(format!(
                    "已加载会话审计记录：{} 条",
                    self.sessions.audit_rows.len()
                )))
            }
            RequestKind::ApprovalDecide { approve, .. } => {
                self.sessions.apply_decide_result(*approve, value)?;
                Ok(self.sessions.last_result.clone())
            }
            RequestKind::SessionCancel { .. } => {
                self.sessions.apply_cancel_result(value)?;
                Ok(self.sessions.last_result.clone())
            }
            RequestKind::SessionClose { .. } => {
                self.sessions.apply_close_result(value)?;
                Ok(self.sessions.last_result.clone())
            }
            RequestKind::SessionRecover { .. } => {
                self.sessions.apply_recover_result(value)?;
                Ok(self.sessions.last_result.clone())
            }
            RequestKind::FrpGet => {
                self.frp.apply_state_value(value, false)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                Ok(None)
            }
            RequestKind::FrpRefresh => {
                self.frp.apply_state_value(value, false)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = format!("已刷新内网穿透状态：{}", self.frp.status_label());
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpSaveDraft => {
                self.frp.apply_state_value(value, true)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = "已保存配置草稿（运行配置不变）".to_string();
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpDiscardDraft => {
                self.frp.apply_state_value(value, true)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = "已还原配置草稿".to_string();
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpGenerateToken => {
                self.frp.apply_generate_token_result(value)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = "已生成 frpc 接入令牌（仅显示一次，已写入配置草稿）".to_string();
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpApply { .. } => {
                self.frp.apply_state_value(value, true)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = Self::frp_apply_feedback(value);
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpStart => {
                self.frp.apply_state_value(value, false)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = "frps 已启动".to_string();
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpStop => {
                self.frp.apply_state_value(value, false)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = "frps 已停止，客户端无法接入".to_string();
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpRestart => {
                self.frp.apply_state_value(value, false)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = "frps 已按当前配置重启".to_string();
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
            RequestKind::FrpRestoreAndStart => {
                self.frp.apply_state_value(value, true)?;
                self.overview.frp_refresh_failed = false;
                self.overview.frp_last_success_unix = Some(self.now_unix());
                self.frp.error = None;
                self.frp.error_field = None;
                let msg = "已恢复上次可用配置并启动 frps".to_string();
                self.frp.last_result = Some(msg.clone());
                Ok(Some(msg))
            }
        }
    }

    fn capture_feedback(&self) -> FeedbackSnapshot {
        FeedbackSnapshot {
            last_action: self.last_action.clone(),
            last_action_is_error: self.last_action_is_error,
            last_non_error_action: self.last_non_error_action.clone(),
            last_error: self.last_error.clone(),
            overview_last_result: self.overview.last_result.clone(),
            overview_error: self.overview.error.clone(),
            keys_last_result: self.keys.last_result.clone(),
            keys_error: self.keys.error.clone(),
            settings_last_result: self.settings.last_result.clone(),
            settings_error: self.settings.error.clone(),
            audit_last_result: self.audit.last_result.clone(),
            audit_error: self.audit.error.clone(),
            sessions_last_result: self.sessions.last_result.clone(),
            sessions_error: self.sessions.error.clone(),
            frp_last_result: self.frp.last_result.clone(),
            frp_error: self.frp.error.clone(),
            frp_error_field: self.frp.error_field.clone(),
        }
    }

    fn restore_feedback(&mut self, snap: FeedbackSnapshot) {
        self.last_action = snap.last_action;
        self.last_action_is_error = snap.last_action_is_error;
        self.last_non_error_action = snap.last_non_error_action;
        self.last_error = snap.last_error;
        self.overview.last_result = snap.overview_last_result;
        self.overview.error = snap.overview_error;
        self.keys.last_result = snap.keys_last_result;
        self.keys.error = snap.keys_error;
        self.settings.last_result = snap.settings_last_result;
        self.settings.error = snap.settings_error;
        self.audit.last_result = snap.audit_last_result;
        self.audit.error = snap.audit_error;
        self.sessions.last_result = snap.sessions_last_result;
        self.sessions.error = snap.sessions_error;
        self.frp.last_result = snap.frp_last_result;
        self.frp.error = snap.frp_error;
        self.frp.error_field = snap.frp_error_field;
    }

    fn domains_for(kind: &RequestKind) -> Vec<&'static str> {
        match kind {
            RequestKind::Status | RequestKind::Pause => vec!["overview_status"],
            RequestKind::Doctor => vec!["overview_doctor"],
            RequestKind::OverviewTodayStats => vec!["overview_today_stats"],
            RequestKind::OverviewYesterdayStats => vec!["overview_yesterday_stats"],
            RequestKind::OverviewRecent => vec!["overview_recent"],
            RequestKind::KeysList
            | RequestKind::KeyCreate
            | RequestKind::KeyRotate { .. }
            | RequestKind::KeySetDisabled { .. }
            | RequestKind::KeyUpdate
            | RequestKind::KeyRevoke { .. } => vec!["keys"],
            RequestKind::ProfilesList => vec!["keys_profiles"],
            RequestKind::ProfileCreate { .. } => vec!["profile_create"],
            RequestKind::SettingsGet | RequestKind::SettingsUpdate => vec!["settings"],
            RequestKind::FrpGet
            | RequestKind::FrpRefresh
            | RequestKind::FrpSaveDraft
            | RequestKind::FrpDiscardDraft
            | RequestKind::FrpGenerateToken
            | RequestKind::FrpApply { .. }
            | RequestKind::FrpStart
            | RequestKind::FrpStop
            | RequestKind::FrpRestart
            | RequestKind::FrpRestoreAndStart => vec!["frp"],
            RequestKind::AuditQuery
            | RequestKind::AuditNextPage
            | RequestKind::AuditPrevPage
            | RequestKind::AuditRefresh => vec!["audit_page"],
            RequestKind::AuditStats => vec!["audit_stats"],
            RequestKind::Screenshot { .. } => vec!["screenshot"],
            RequestKind::SessionsList | RequestKind::SessionCancel { .. } => {
                vec!["sessions_list"]
            }
            RequestKind::SessionClose { .. } | RequestKind::SessionRecover { .. } => {
                vec!["sessions_list", "session_detail"]
            }
            RequestKind::SessionDetail { .. } => vec!["session_detail"],
            RequestKind::SessionAudit { .. } => vec!["session_audit"],
            RequestKind::ApprovalsList => vec!["approvals"],
            RequestKind::ApprovalDecide { .. } => {
                vec!["approvals", "sessions_list", "session_detail"]
            }
        }
    }

    /// Feedback text derived from a result payload without mutating state. Used
    /// when a user response is newer than the last feedback but its state is
    /// stale (a newer background refresh already applied newer state).
    fn derive_feedback(&self, kind: &RequestKind, value: &Value) -> Option<String> {
        match kind {
            RequestKind::Status => {
                let st: StatusInfo = serde_json::from_value(value.clone()).ok()?;
                Some(format!(
                    "已刷新状态：版本 {} · pid {} · 活跃子进程 {} · ego-browser: {}",
                    if st.version.is_empty() { "?" } else { &st.version },
                    st.pid,
                    st.active_children,
                    if st.ego_browser_path.is_empty() {
                        "(未配置)"
                    } else {
                        &st.ego_browser_path
                    }
                ))
            }
            RequestKind::Doctor => {
                let doc: DoctorReport = serde_json::from_value(value.clone()).ok()?;
                Some(doc.summary())
            }
            RequestKind::Pause => {
                let st: StatusInfo = serde_json::from_value(value.clone()).ok()?;
                Some(if st.paused {
                    "服务已全局暂停：新调用将被拒绝，在途调用已取消".into()
                } else {
                    "服务已恢复运行".into()
                })
            }
            RequestKind::OverviewTodayStats
            | RequestKind::OverviewYesterdayStats
            | RequestKind::OverviewRecent => None,
            RequestKind::KeysList => Some(format!(
                "已加载 Key：{} 个",
                value.get("keys").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
            )),
            RequestKind::ProfilesList => Some(format!(
                "已加载运行时 Profile：{} 个",
                value.get("profiles").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
            )),
            RequestKind::ProfileCreate { .. } => {
                let obj = value.get("profile").filter(|v| v.is_object()).unwrap_or(value);
                let name = obj.get("name").and_then(Value::as_str).unwrap_or("");
                let id = obj.get("id").and_then(Value::as_str).unwrap_or("");
                let display = if name.trim().is_empty() { id } else { name };
                Some(format!("已创建 Profile：{display}"))
            }
            RequestKind::KeyCreate | RequestKind::KeyRotate { .. } => {
                let key: super::keys::KeyRecord = serde_json::from_value(value.get("key")?.clone()).ok()?;
                let title = if matches!(kind, RequestKind::KeyCreate) {
                    "已创建 Key"
                } else {
                    "已轮换 Key"
                };
                Some(format!("{title}：{}（{}）", key.name, key.id))
            }
            RequestKind::KeyUpdate => {
                let key: super::keys::KeyRecord = serde_json::from_value(value.get("key")?.clone()).ok()?;
                Some(format!("已更新 Key：{}（{}）", key.name, key.id))
            }
            RequestKind::KeySetDisabled { id, disabled } => Some(format!(
                "已{} Key：{}",
                if *disabled { "禁用" } else { "启用" },
                id
            )),
            RequestKind::KeyRevoke { .. } => {
                let key: super::keys::KeyRecord = serde_json::from_value(value.get("key")?.clone()).ok()?;
                Some(format!("已撤销 Key：{}（{}）", key.name, key.id))
            }
            RequestKind::SettingsGet => {
                let url = value.get("url").and_then(Value::as_str).unwrap_or_default();
                Some(format!("已加载监听与数据设置：{url}"))
            }
            RequestKind::SettingsUpdate => {
                let url = value.get("url").and_then(Value::as_str).unwrap_or_default();
                let addr = value
                    .get("listen_addr")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Some(format!("已保存并生效：{url}（监听 {addr}）"))
            }
            RequestKind::AuditQuery
            | RequestKind::AuditNextPage
            | RequestKind::AuditPrevPage => {
                let items = value.get("items").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                let total = value.get("total").and_then(Value::as_u64).unwrap_or(items as u64);
                Some(format!("已加载活动历史：{items} 条（总计 {total}）"))
            }
            RequestKind::AuditRefresh => None,
            RequestKind::AuditStats => {
                let stats = super::audit::AuditStats::from_value(value).ok()?;
                Some(format!(
                    "统计已更新：总计 {}，错误 {}，拒绝 {}",
                    stats.total, stats.error_count, stats.denied_count
                ))
            }
            RequestKind::Screenshot { id } => {
                let size = value.get("size_bytes").and_then(Value::as_u64).unwrap_or(0);
                Some(format!("已加载截图 {id}（{size} 字节）"))
            }
            RequestKind::SessionsList => Some(format!(
                "已加载会话：{} 个",
                value.get("sessions").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
            )),
            RequestKind::ApprovalsList => {
                let pending = value
                    .get("approvals")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter(|a| a.get("status").and_then(Value::as_str) == Some("awaiting_user_approval"))
                            .count()
                    })
                    .unwrap_or(0);
                Some(format!("已加载授权请求：{pending} 个待处理"))
            }
            RequestKind::SessionDetail { .. } => None,
            RequestKind::SessionAudit { .. } => Some(format!(
                "已加载会话审计记录：{} 条",
                value.get("items").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
            )),
            RequestKind::ApprovalDecide { approve, id } => Some(if *approve {
                format!("已授权恢复（approval {id}），Agent 需重新 snapshot 后继续")
            } else {
                format!("已拒绝恢复（approval {id}）")
            }),
            RequestKind::SessionCancel { id } => {
                let canceled = value.get("canceled").and_then(Value::as_u64).unwrap_or(0);
                Some(format!("已取消会话 {id} 的在途调用（{canceled} 个）"))
            }
            RequestKind::SessionClose { .. } => {
                let id = value
                    .get("session")
                    .and_then(|s| s.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Some(format!("已关闭会话 {id}"))
            }
            RequestKind::SessionRecover { .. } => {
                let sess = value.get("session")?;
                let id = sess.get("id").and_then(Value::as_str).unwrap_or_default();
                let state = sess.get("state").and_then(Value::as_str).unwrap_or("unknown");
                Some(format!("已恢复会话 {id}（state={state}）"))
            }
            RequestKind::FrpGet => None,
            RequestKind::FrpRefresh => Some("已刷新内网穿透状态".into()),
            RequestKind::FrpSaveDraft => Some("已保存配置草稿（运行配置不变）".into()),
            RequestKind::FrpDiscardDraft => Some("已还原配置草稿".into()),
            RequestKind::FrpGenerateToken => Some("已生成 frpc 接入令牌（仅显示一次）".into()),
            RequestKind::FrpApply { .. } => Some(Self::frp_apply_feedback(value)),
            RequestKind::FrpStart => Some("frps 已启动".into()),
            RequestKind::FrpStop => Some("frps 已停止".into()),
            RequestKind::FrpRestart => Some("frps 已按当前配置重启".into()),
            RequestKind::FrpRestoreAndStart => Some("已恢复上次可用配置并启动 frps".into()),
        }
    }

    /// Apply a sequenced response (UI path). Background responses update state
    /// silently; user responses keep their latest success/error feedback and
    /// stale/out-of-order responses never overwrite newer feedback or state.
    pub fn apply_response(
        &mut self,
        spec: &RequestSpec,
        result: Result<Value, SidecarError>,
    ) {
        self.apply_meta(spec.kind.clone(), spec.origin, spec.seq, result);
    }

    /// Unsequenced direct apply (legacy/tests): behaves like the latest user
    /// operation without ordering checks.
    pub fn apply_result(&mut self, kind: RequestKind, result: Result<Value, SidecarError>) {
        self.apply_meta(kind, RequestOrigin::User, 0, result);
    }

    fn apply_meta(
        &mut self,
        kind: RequestKind,
        origin: RequestOrigin,
        seq: u64,
        result: Result<Value, SidecarError>,
    ) {
        let domains = Self::domains_for(&kind);
        let stale_state = seq != 0
            && domains.iter().any(|d| self.domain_seq.get(d).copied().unwrap_or(0) > seq);
        let feedback_allowed = match origin {
            RequestOrigin::Background => false,
            RequestOrigin::User => seq == 0 || seq >= self.last_feedback_seq,
        };
        let before = self.capture_feedback();
        match result {
            Ok(value) => {
                if stale_state {
                    if matches!(
                        kind,
                        RequestKind::SessionDetail { .. } | RequestKind::SessionAudit { .. }
                    ) {
                        // A newer detail/audit response already updated the
                        // inline session state; do not raise a global banner.
                        // If this is the latest user feedback, still clear a
                        // stale failure banner.
                        if feedback_allowed {
                            self.clear_failure_feedback_after_success();
                        } else {
                            self.restore_feedback(before);
                        }
                    } else if feedback_allowed {
                        // Key create/rotate carry the one-time secret; preserve
                        // that user-visible side effect even if a background
                        // list refresh (triggered by keys.updated) already
                        // applied newer key metadata.
                        let msg = match kind {
                            RequestKind::KeyCreate | RequestKind::KeyRotate { .. } => {
                                match self.apply_inner(&kind, &value) {
                                    Ok(message) => message.or_else(|| self.derive_feedback(&kind, &value)),
                                    Err(err) => {
                                        self.restore_feedback(before);
                                        self.fail(&kind, err, None);
                                        Some(String::new())
                                    }
                                }
                            }
                            RequestKind::FrpGenerateToken => {
                                if let Some(token) = value
                                    .get("token")
                                    .and_then(Value::as_str)
                                    .filter(|t| !t.trim().is_empty())
                                {
                                    self.frp.one_time_token = Some(token.to_string());
                                    Some("已生成 frpc 接入令牌（仅显示一次）".into())
                                } else {
                                    self.derive_feedback(&kind, &value)
                                }
                            }
                            _ => self.derive_feedback(&kind, &value),
                        };
                        if let Some(msg) = msg {
                            if msg.is_empty() {
                                // failure already recorded
                            } else {
                                self.succeed(&kind, msg);
                            }
                        } else {
                            self.succeed(&kind, "操作已完成");
                        }
                        if seq > 0 {
                            self.last_feedback_seq = seq;
                        }
                    } else {
                        self.restore_feedback(before);
                    }
                } else {
                    let refresh_health = origin == RequestOrigin::Background;
                    match self.apply_inner(&kind, &value) {
                        Ok(message) => {
                            if refresh_health {
                                self.note_background_refresh_success(&kind);
                            }
                            if feedback_allowed {
                                if let Some(msg) = message {
                                    self.succeed(&kind, msg);
                                } else {
                                    self.clear_failure_feedback_after_success();
                                }
                                if seq > 0 {
                                    self.last_feedback_seq = seq;
                                }
                            } else {
                                self.restore_feedback(before);
                            }
                        }
                        Err(err) => {
                            if refresh_health && !stale_state {
                                self.note_background_refresh_failure(&kind, &SidecarError::Remote(
                                    crate::ipc::IpcError { field: None, code: "invalid_response".into(), message: err.clone() },
                                ));
                            }
                            if let RequestKind::Screenshot { id } = &kind {
                                // Malformed screenshot payloads stay inline on
                                // the record just like remote screenshot errors.
                                if feedback_allowed {
                                    self.audit
                                        .set_screenshot_error(id, format!("加载截图失败：{err}"));
                                    if seq > 0 {
                                        self.last_feedback_seq = seq;
                                    }
                                } else {
                                    self.restore_feedback(before);
                                }
                            } else if feedback_allowed {
                                self.fail(&kind, err, None);
                                if seq > 0 {
                                    self.last_feedback_seq = seq;
                                }
                            } else {
                                self.restore_feedback(before);
                            }
                        }
                    }
                }
                if seq > 0 {
                    for d in domains {
                        let entry = self.domain_seq.entry(d).or_insert(0);
                        if *entry < seq {
                            *entry = seq;
                        }
                    }
                }
            }
            Err(err) => {
                let error_field = match &err {
                    SidecarError::Remote(e) => e.field.clone(),
                    _ => None,
                };
                if matches!(kind, RequestKind::Screenshot { .. }) {
                    // Screenshot load failures belong to the matching record:
                    // render inline only, never as a global toast/banner.
                    if feedback_allowed && !stale_state {
                        if let RequestKind::Screenshot { id } = &kind {
                            let message = Self::screenshot_error_message(&err);
                            self.audit.set_screenshot_error(id, message);
                        }
                        if seq > 0 {
                            self.last_feedback_seq = seq;
                        }
                    } else {
                        self.restore_feedback(before);
                    }
                } else if matches!(kind, RequestKind::ProfileCreate { .. }) {
                    let (unsupported, reason) = match &err {
                        SidecarError::Remote(e) => {
                            let unsupported = matches!(
                                e.code.as_str(),
                                "profile_create_unsupported" | "method_not_found"
                            );
                            let reason = if e.message.trim().is_empty() {
                                e.code.clone()
                            } else {
                                e.message.clone()
                            };
                            (unsupported, reason)
                        }
                        _ => (false, err.to_string()),
                    };
                    self.keys.fail_profile_create(unsupported, reason);
                } else {
                    let is_profiles_list = matches!(kind, RequestKind::ProfilesList);
                    if is_profiles_list && !stale_state {
                        self.keys.set_profile_load_failed(err.to_string());
                    }
                    if feedback_allowed && !stale_state {
                        let mut handled = false;
                        let action = match &kind {
                            RequestKind::KeyCreate => Some(KeySubmitAction::CreateKey),
                            RequestKind::KeyUpdate => self
                                .keys
                                .edit
                                .key_id
                                .clone()
                                .map(|key_id| KeySubmitAction::UpdateKey { key_id }),
                            _ => None,
                        };
                        if let Some(action) = action {
                            if let Some(message) = self.keys.note_key_failure(&action) {
                                self.last_error = Some(message.clone());
                                self.last_action = Some(format!("操作失败：{message}"));
                                self.last_action_is_error = true;
                                self.keys.set_error(message);
                                handled = true;
                            }
                        }
                        if !handled {
                            let message = Self::error_message_for_kind(&kind, &err);
                            self.fail(&kind, message, error_field);
                        }
                        if seq > 0 {
                            self.last_feedback_seq = seq;
                        }
                    } else {
                        self.restore_feedback(before);
                    }
                }
                if origin == RequestOrigin::Background && !stale_state {
                    self.note_background_refresh_failure(&kind, &err);
                }
                if matches!(kind, RequestKind::FrpGet | RequestKind::FrpRefresh) && !stale_state {
                    self.overview.frp_refresh_failed = true;
                }
                if seq > 0 {
                    for d in domains {
                        // Failed profile-list loads must not block an older
                        // in-flight success from recovering the list state.
                        if matches!(kind, RequestKind::ProfilesList) && d == "keys_profiles" {
                            continue;
                        }
                        let entry = self.domain_seq.entry(d).or_insert(0);
                        if *entry < seq {
                            *entry = seq;
                        }
                    }
                }
            }
        }
        self.clear_pending_auto_refresh(&kind, seq);
    }
}

/// Current Unix time in milliseconds (for local day bounds / expiry math).
pub fn unix_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::IPC_VERSION;
    use base64::Engine as _;
    use serde_json::json;

    fn event(seq: u64, name: &str) -> Event {
        Event {
            v: IPC_VERSION,
            event: name.into(),
            seq,
            data: Some(json!({"n": seq})),
        }
    }

    #[test]
    fn test_event_seq_idempotent_and_ordered() {
        let mut log = EventLog::new(10);
        assert!(log.push(&event(1, "service.started")));
        assert!(log.push(&event(2, "child.started")));
        assert!(!log.push(&event(2, "child.started")), "duplicate seq dropped");
        assert!(!log.push(&event(1, "service.started")), "older seq dropped");
        assert!(log.push(&event(3, "child.finished")));
        assert!(!log.push(&event(0, "bad")), "seq 0 rejected");
        assert!(log.push(&event(5, "tick")));
        assert!(!log.push(&event(4, "late")), "out-of-order older seq dropped");

        let seqs: Vec<u64> = log.entries.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, vec![1, 2, 3, 5]);
        assert!(seqs.windows(2).all(|w| w[0] < w[1]), "entries stay ordered");
        assert_eq!(log.last_seq, 5);

        // Retention is capped at max without breaking ordering.
        for seq in 6..=20 {
            assert!(log.push(&event(seq, "spam")));
        }
        assert_eq!(log.entries.len(), 10);
        assert_eq!(log.entries.first().unwrap().seq, 11);
        assert_eq!(log.entries.last().unwrap().seq, 20);

        // A restarted sidecar resets the sequence stream.
        log.reset();
        assert!(log.push(&event(1, "service.started")));
        assert_eq!(log.entries.len(), 1);
    }

    #[test]
    fn test_connection_url_copy() {
        let mut model = AppModel::default();
        assert_eq!(model.current_url(), "");
        assert_eq!(model.copy_connection_url(), None);

        model.apply_result(
            RequestKind::Status,
            Ok(json!({
                "version": "0.1.0-internal.2", "pid": 42, "active_children": 0,
                "ego_browser_path": "/opt/egomcp/bin/fakeego",
                "url": "http://127.0.0.1:38471/mcp", "listen_addr": "127.0.0.1:38471",
                "paused": false
            })),
        );
        assert_eq!(model.current_url(), "http://127.0.0.1:38471/mcp");
        let copied = model.copy_connection_url().expect("copy url");
        assert_eq!(copied, "http://127.0.0.1:38471/mcp");
        assert!(model
            .clipboard_notice
            .as_deref()
            .unwrap()
            .contains("http://127.0.0.1:38471/mcp"));
        assert!(model.last_action.as_deref().unwrap().contains("已刷新状态"));

        // Settings update URL supersedes the status URL for copy.
        model.settings.url = "https://mcp.example.test/mcp".into();
        assert_eq!(model.current_url(), "https://mcp.example.test/mcp");
        assert_eq!(
            model.copy_connection_url().as_deref(),
            Some("https://mcp.example.test/mcp")
        );
    }

    #[test]
    fn status_poll_triggers_initial_load_once_and_restart_resets_it() {
        let mut model = AppModel::default();
        let status = json!({
            "version": "0.1.0-internal.2", "pid": 7, "active_children": 1,
            "ego_browser_path": "/bin/fakeego", "url": "http://127.0.0.1:38471/mcp"
        });
        assert!(model.apply_status_poll(SidecarState::Running, Ok(status.clone())));
        assert_eq!(model.sidecar_line, "sidecar: 运行中");
        assert!(model.overview.status.is_some());
        assert_eq!(model.overview.status.as_ref().unwrap().active_children, 1);
        assert!(!model.apply_status_poll(SidecarState::Running, Ok(status)));

        model.note_sidecar_restarting();
        model.reset_event_stream();
        model.note_sidecar_restart_submitted();
        assert!(model.push_event(&event(1, "service.started")));
        assert!(model.apply_status_poll(SidecarState::Running, Ok(json!({"version": "0.1.0"}))));
        assert!(!model.apply_status_poll(SidecarState::Running, Ok(json!({"version": "0.1.0"}))));
    }

    #[test]
    fn test_approval_flow_through_app_model() {
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::ApprovalsList,
            Ok(json!({"approvals": [{
                "id": "appr_1", "session_id": "sess_1", "key_id": "k1", "reason": "恢复",
                "status": "awaiting_user_approval", "created_at": "2026-12-18T15:00:00Z",
                "expires_at": "2026-12-18T15:02:00Z"
            }]})),
        );
        // Event does not approve or open a dialog.
        model.push_event(&event(1, "approval.requested"));
        assert!(model.sessions.dialog.is_none());
        assert!(model.approval_decision_request(true).is_err());
        // Explicit open + decision.
        let now = crate::model::sessions::parse_rfc3339_utc("2026-12-18T15:01:00Z").unwrap();
        model.sessions.open_approval_dialog("appr_1", now).unwrap();
        let spec = model.approval_decision_request(true).expect("explicit approve spec");
        assert_eq!(spec.method, "approvals.decide");
        assert_eq!(spec.params, json!({"id": "appr_1", "decision": "approve"}));
    }

    #[test]
    fn workspace_request_builders_and_error_display() {
        let mut model = AppModel::default();
        // Keys create requires name; error is surfaced in the keys workspace.
        let err = model.key_create_request().expect_err("empty name");
        assert!(err.contains("invalid_params"));
        model.keys.wizard.name = "desktop-key".into();
        let spec = model.key_create_request().expect("create spec");
        assert_eq!(spec.method, "keys.create");
        assert_eq!(spec.params["name"], "desktop-key");
        assert_eq!(spec.params["profile"], "Default");
        assert_eq!(spec.params["advanced_ack"], false);

        // Settings invalid value error is surfaced.
        model.settings.form.listen_port = "abc".into();
        assert!(model.settings_update_request().is_err());
        model.settings.form.listen_port = "38500".into();
        let spec = model.settings_update_request().expect("settings spec");
        assert_eq!(spec.method, "settings.update");
        assert_eq!(spec.params["listen_port"], 38500);

        // Sidecar error is recorded and shown for the active workspace.
        model.apply_result(
            RequestKind::SettingsUpdate,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "listen_failed".into(),
                message: "address already in use".into(),
            })),
        );
        assert!(model.last_error.as_deref().unwrap().contains("listen_failed"));
        assert!(model.settings.error.as_deref().unwrap().contains("listen_failed"));
        assert!(model.last_action.as_deref().unwrap().contains("操作失败"));
    }

    #[test]
    fn text_field_editing_appends_and_backspaces() {
        let mut model = AppModel::default();
        assert!(model.apply_text_key(TextFieldId::KeyName, "d", Some("d")));
        assert!(model.apply_text_key(TextFieldId::KeyName, "e", Some("e")));
        assert!(model.apply_text_key(TextFieldId::KeyName, "backspace", None));
        assert_eq!(model.field_text(TextFieldId::KeyName), "d");
        assert!(!model.apply_text_key(TextFieldId::KeyName, "enter", None));
        assert_eq!(model.field_text(TextFieldId::KeyName), "d");
    }

    fn ok_session(id: &str, state: &str) -> Value {
        json!({"session": {"id": id, "state": state, "ownership": if state == "waiting_user" { "agentDelegatedToUser" } else { "agent" }}})
    }

    #[test]
    fn test_session_detail_uses_inline_result_without_global_banner() {
        let mut model = AppModel::default();
        let detail = model.issue_request(AppModel::session_detail_request("s1"));
        model.apply_response(&detail, Ok(ok_session("s1", "active")));
        assert_eq!(
            model.sessions.last_result.as_deref(),
            Some("已加载会话详情"),
            "detail page keeps its inline result"
        );
        assert_eq!(model.last_action, None, "no duplicate global banner on clean load");
        assert_eq!(model.last_error, None);

        // A previous explicit operation's global feedback must not be
        // overwritten by a later detail load/refresh.
        let cancel = model.issue_request(AppModel::session_cancel_request("s1"));
        model.apply_response(&cancel, Ok(json!({"session_id": "s1", "canceled": 1})));
        let cancel_msg = "已取消会话 s1 的在途调用（1 个）";
        assert_eq!(model.last_action.as_deref(), Some(cancel_msg));
        let refresh = model.issue_request(AppModel::session_detail_request("s1"));
        model.apply_response(&refresh, Ok(ok_session("s1", "active")));
        assert_eq!(model.last_action.as_deref(), Some(cancel_msg));
        assert_eq!(
            model.sessions.last_result.as_deref(),
            Some("已加载会话详情")
        );

        // 3) Failure followed by success for the same request must not leave a
        // stale failure banner (the fixture placeholder sidecar exits before
        // the deterministic response is applied).
        let detail_fail = model.issue_request(AppModel::session_detail_request("s1"));
        model.apply_response(
            &detail_fail,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "sidecar_unavailable".into(),
                message: "sidecar is not running".into(),
            })),
        );
        assert!(model.last_action_is_error);
        assert!(model.last_error.is_some());
        assert!(model.last_action.as_deref().unwrap().contains("sidecar is not running"));
        model.apply_response(&detail_fail, Ok(ok_session("s1", "active")));
        assert_eq!(model.last_error, None);
        assert!(!model.last_action_is_error);
        assert_eq!(
            model.last_action.as_deref(),
            Some(cancel_msg),
            "silent detail success clears the stale failure and preserves prior explicit success feedback"
        );
        assert_eq!(
            model.sessions.last_result.as_deref(),
            Some("已加载会话详情")
        );

        // 4) Clean model with no earlier explicit success: failure -> success
        // clears the global action banner entirely.
        let mut clean = AppModel::default();
        let failed = clean.issue_request(AppModel::session_detail_request("s2"));
        clean.apply_response(
            &failed,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "sidecar_unavailable".into(),
                message: "sidecar is not running".into(),
            })),
        );
        assert!(clean.last_action_is_error);
        clean.apply_response(&failed, Ok(ok_session("s2", "active")));
        assert_eq!(clean.last_action, None);
        assert_eq!(clean.last_error, None);
        assert!(!clean.last_action_is_error);
        assert_eq!(
            clean.sessions.last_result.as_deref(),
            Some("已加载会话详情")
        );

        // 5) SessionAudit failure followed by success also leaves no stale
        // failure banner (success feedback replaces it).
        let audit = clean.issue_request(AppModel::session_audit_request("s2"));
        clean.apply_response(
            &audit,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "sidecar_unavailable".into(),
                message: "sidecar is not running".into(),
            })),
        );
        assert!(clean.last_action_is_error);
        clean.apply_response(&audit, Ok(json!({"items": [], "total": 0})));
        assert!(!clean.last_action_is_error);
        assert_eq!(clean.last_error, None);
        assert_eq!(
            clean.last_action.as_deref(),
            Some("已加载会话审计记录：0 条")
        );
    }

    #[test]
    fn test_feedback_survives_background_refresh_and_late_responses() {
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::SessionsList,
            Ok(json!({"sessions": [{"id": "s1", "state": "waiting_user", "ownership": "agentDelegatedToUser", "profile": "Default"}]})),
        );
        model.apply_result(
            RequestKind::SessionDetail { id: "s1".into() },
            Ok(ok_session("s1", "waiting_user")),
        );
        model.apply_result(
            RequestKind::ApprovalsList,
            Ok(json!({"approvals": [{"id": "appr_1", "session_id": "s1", "status": "awaiting_user_approval", "expires_at": "2026-12-18T15:02:00Z"}]})),
        );

        // 1) User recover then background event-triggered sessions list.
        let recover = model.issue_request(AppModel::session_recover_request("s1"));
        let bg_list = model.issue_request(AppModel::sessions_list_request().background());
        model.apply_response(&recover, Ok(ok_session("s1", "active")));
        assert_eq!(
            model.sessions.last_result.as_deref(),
            Some("已恢复会话 s1（state=active）")
        );
        assert!(model.last_action.as_deref().unwrap().contains("已恢复会话 s1"));
        model.apply_response(
            &bg_list,
            Ok(json!({"sessions": [{"id": "s1", "state": "active", "profile": "Default"}]})),
        );
        assert_eq!(
            model.sessions.last_result.as_deref(),
            Some("已恢复会话 s1（state=active）"),
            "background list must not overwrite recover feedback"
        );
        assert!(model.last_action.as_deref().unwrap().contains("已恢复会话 s1"));
        assert_eq!(model.sessions.sessions[0].state, "active");

        // 2) Remote close background refresh keeps prior user feedback while
        // syncing list, selected detail and pending approvals.
        let bg_list2 = model.issue_request(AppModel::sessions_list_request().background());
        let bg_detail = model.issue_request(AppModel::session_detail_request("s1").background());
        let bg_appr = model.issue_request(AppModel::approvals_list_request().background());
        model.apply_response(&bg_list2, Ok(json!({"sessions": [{"id": "s1", "state": "closed"}]})));
        model.apply_response(&bg_detail, Ok(ok_session("s1", "closed")));
        model.apply_response(
            &bg_appr,
            Ok(json!({"approvals": [{"id": "appr_1", "session_id": "s1", "status": "canceled"}]})),
        );
        assert_eq!(model.sessions.sessions[0].state, "closed");
        assert_eq!(model.sessions.selected_session.as_ref().unwrap().state, "closed");
        assert!(model.sessions.pending_approvals().is_empty());
        assert_eq!(model.sessions.approvals[0].status, "canceled");
        assert!(model.last_action.as_deref().unwrap().contains("已恢复会话 s1"));

        // 3) Out-of-order user responses: newer close applied first; late older
        // recover must not revert state or feedback.
        let recover = model.issue_request(AppModel::session_recover_request("s1"));
        let close = model.issue_request(AppModel::session_close_request("s1"));
        model.apply_response(&close, Ok(ok_session("s1", "closed")));
        assert!(model.last_action.as_deref().unwrap().contains("已关闭会话 s1"));
        model.apply_response(&recover, Ok(ok_session("s1", "active")));
        assert!(model.last_action.as_deref().unwrap().contains("已关闭会话 s1"));
        assert_eq!(model.sessions.sessions[0].state, "closed");
        assert_eq!(model.sessions.last_result.as_deref(), Some("已关闭会话 s1"));

        // 4) Older user error late after newer user success is ignored.
        let save_err = model.issue_request(model.settings_update_request().unwrap());
        let save_ok = model.issue_request(model.settings_update_request().unwrap());
        model.apply_response(
            &save_ok,
            Ok(json!({"settings": {}, "url": "http://127.0.0.1:38471/mcp", "listen_addr": "127.0.0.1:38471"})),
        );
        assert!(model
            .last_action
            .as_deref()
            .unwrap()
            .contains("已保存并生效：http://127.0.0.1:38471/mcp"));
        model.apply_response(
            &save_err,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "listen_failed".into(),
                message: "late failure".into(),
            })),
        );
        assert!(model.last_action.as_deref().unwrap().contains("已保存并生效"));
        assert!(model.last_error.is_none());
        assert!(model.settings.error.is_none());

        // Background settings.get after save keeps the update feedback.
        let bg_get = model.issue_request(AppModel::settings_get_request().background());
        model.apply_response(
            &bg_get,
            Ok(json!({"settings": {}, "url": "http://127.0.0.1:38471/mcp", "listen_addr": "127.0.0.1:38471"})),
        );
        assert!(model.settings.last_result.as_deref().unwrap().contains("已保存并生效"));
        assert!(model.last_action.as_deref().unwrap().contains("已保存并生效"));

        // 5) Overview refresh: status user + doctor background keeps status text.
        let status = model.issue_request(AppModel::status_request());
        let doctor = model.issue_request(AppModel::doctor_request().background());
        model.apply_response(
            &status,
            Ok(json!({"version": "0.1.0-internal.2", "pid": 7, "active_children": 0, "ego_browser_path": "/bin/fakeego", "url": "http://127.0.0.1:38471/mcp"})),
        );
        model.apply_response(
            &doctor,
            Ok(json!({"compatible": true, "run_version": "0.6.5", "skill_version": "2.3.1"})),
        );
        assert!(model.last_action.as_deref().unwrap().contains("已刷新状态"));
        assert!(model.overview.doctor.is_some());
        assert!(model.overview.last_result.as_deref().unwrap().contains("已刷新状态"));

        // 6) Pause feedback survives service.updated background settings/status.
        let pause = model.issue_request(AppModel::pause_request(true));
        let bg_get2 = model.issue_request(AppModel::settings_get_request().background());
        model.apply_response(
            &pause,
            Ok(json!({"version": "0.1.0-internal.2", "pid": 7, "paused": true, "url": "http://127.0.0.1:38471/mcp"})),
        );
        let pause_feedback = model.last_action.clone().unwrap();
        assert!(pause_feedback.contains("服务已全局暂停"));
        model.apply_response(
            &bg_get2,
            Ok(json!({"settings": {}, "url": "http://127.0.0.1:38471/mcp", "listen_addr": "127.0.0.1:38471"})),
        );
        assert_eq!(model.last_action.as_deref(), Some(pause_feedback.as_str()));
        assert!(model.overview.last_result.as_deref().unwrap().contains("服务已全局暂停"));
        assert!(model.overview.status.as_ref().unwrap().paused);

        // 7) Background error never overwrites user success feedback.
        let user_close = model.issue_request(AppModel::session_close_request("s1"));
        let bg_get3 = model.issue_request(AppModel::settings_get_request().background());
        model.apply_response(&user_close, Ok(ok_session("s1", "closed")));
        let feedback = model.last_action.clone().unwrap();
        model.apply_response(
            &bg_get3,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "store_unavailable".into(),
                message: "background failure".into(),
            })),
        );
        assert_eq!(model.last_action.as_deref(), Some(feedback.as_str()));
        assert!(model.last_error.is_none());
        assert!(model.settings.error.is_none());

        // 8) Local validation failure counts as latest user feedback; a late
        // response for an earlier request cannot replace it.
        let older = model.issue_request(model.settings_update_request().unwrap());
        model.record_local_failure(Workspace::Settings, "invalid_listen_port: bad port".to_string());
        model.apply_response(
            &older,
            Ok(json!({"settings": {}, "url": "http://127.0.0.1:38471/mcp", "listen_addr": "127.0.0.1:38471"})),
        );
        assert!(model.last_action.as_deref().unwrap().contains("invalid_listen_port"));
        assert!(model.settings.error.as_deref().unwrap().contains("invalid_listen_port"));
        assert!(model.last_error.is_some());
    }

    #[test]
    fn test_background_specs_for_events_and_remote_close_sync() {
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::SessionsList,
            Ok(json!({"sessions": [{"id": "s1", "state": "waiting_user", "ownership": "agentDelegatedToUser"}]})),
        );
        model.apply_result(
            RequestKind::SessionDetail { id: "s1".into() },
            Ok(ok_session("s1", "waiting_user")),
        );
        model.apply_result(
            RequestKind::ApprovalsList,
            Ok(json!({"approvals": [{"id": "appr_1", "session_id": "s1", "status": "awaiting_user_approval", "expires_at": "2026-12-18T15:02:00Z"}]})),
        );
        let now = crate::model::parse_rfc3339_utc("2026-12-18T15:01:00Z").unwrap();
        model.sessions.open_approval_dialog("appr_1", now).unwrap();

        // session.updated for the selected session triggers list + approvals +
        // detail + audit background refreshes.
        let ev = Event {
            v: IPC_VERSION,
            event: "session.updated".into(),
            seq: 1,
            data: Some(json!({"id": "s1", "state": "closed"})),
        };
        let specs = model.background_specs_for_event(&ev);
        assert!(specs.len() >= 4);
        assert!(specs.iter().all(|s| s.origin == RequestOrigin::Background));
        assert_eq!(specs[0].method, "sessions.list");
        assert_eq!(specs[1].method, "approvals.list");
        assert_eq!(specs[2].method, "sessions.get");
        assert_eq!(specs[3].method, "audit.session");
        // Task 4: session events also refresh overview stats/recent.
        assert!(specs.iter().any(|s| s.kind == RequestKind::OverviewTodayStats));
        assert!(specs.iter().any(|s| s.kind == RequestKind::OverviewYesterdayStats));
        assert!(specs.iter().any(|s| s.kind == RequestKind::OverviewRecent));

        // Apply the background refresh responses: list/detail/pending approval
        // and the open dialog all sync to the remote close.
        let list_spec = model.issue_request(specs[0].clone());
        let appr_spec = model.issue_request(specs[1].clone());
        let detail_spec = model.issue_request(specs[2].clone());
        let audit_spec = model.issue_request(specs[3].clone());
        model.apply_response(&list_spec, Ok(json!({"sessions": [{"id": "s1", "state": "closed"}]})));
        model.apply_response(
            &appr_spec,
            Ok(json!({"approvals": [{"id": "appr_1", "session_id": "s1", "status": "canceled"}]})),
        );
        model.apply_response(&detail_spec, Ok(ok_session("s1", "closed")));
        model.apply_response(
            &audit_spec,
            Ok(json!({"items": [{"id": "r1", "tool": "session_close", "result_status": "success"}]})),
        );
        assert_eq!(model.sessions.sessions[0].state, "closed");
        assert_eq!(model.sessions.selected_session.as_ref().unwrap().state, "closed");
        assert!(model.sessions.pending_approvals().is_empty());
        assert!(model.sessions.dialog.is_none());
        assert!(model.sessions.audit_rows.iter().any(|r| r.tool == "session_close"));

        // Approval events refresh approvals/sessions (and selected detail if
        // the event belongs to the selected session).
        let ev2 = Event {
            v: IPC_VERSION,
            event: "approval.decided".into(),
            seq: 2,
            data: Some(json!({"id": "appr_1", "session_id": "s1", "status": "approved"})),
        };
        let specs2 = model.background_specs_for_event(&ev2);
        assert!(specs2.iter().any(|s| s.method == "approvals.list"));
        assert!(specs2.iter().any(|s| s.method == "sessions.list"));
        assert!(specs2.iter().any(|s| s.method == "sessions.get"));
        assert!(specs2.iter().all(|s| s.origin == RequestOrigin::Background));

        let keys_ev = Event { v: IPC_VERSION, event: "keys.updated".into(), seq: 3, data: Some(json!({"id": "k1", "action": "update"})) };
        let ks = model.background_specs_for_event(&keys_ev);
        assert!(ks.len() >= 1);
        assert_eq!(ks[0].method, "keys.list");
        assert!(ks.iter().all(|s| s.origin == RequestOrigin::Background));
        assert!(ks.iter().any(|s| s.kind == RequestKind::OverviewRecent));

        let settings_ev = Event { v: IPC_VERSION, event: "service.updated".into(), seq: 4, data: Some(json!({"paused": true})) };
        let ss = model.background_specs_for_event(&settings_ev);
        assert!(ss.len() >= 2);
        assert_eq!(ss[0].method, "system.status");
        assert_eq!(ss[1].method, "settings.get");
        assert!(ss.iter().all(|s| s.origin == RequestOrigin::Background));
        assert!(ss.iter().any(|s| s.kind == RequestKind::OverviewTodayStats));

        // initial refresh requests are all background.
        let initial = model.initial_refresh_requests();
        assert!(!initial.is_empty());
        assert!(initial.iter().all(|s| s.origin == RequestOrigin::Background));
    }


    #[test]
    fn test_one_time_secret_survives_late_response_after_background_keys_refresh() {
        let mut model = AppModel::default();
        let key = json!({
            "id": "k1", "name": "desktop-key", "profile": "Default",
            "scopes": ["session", "read", "action", "batch", "handoff"],
            "advanced": {"page_script": false, "cdp": false, "file_upload": false, "file_download": false},
            "allowed_domains": [], "disabled": false, "revoked": false,
            "created_at": "2026-12-18T00:00:00Z", "updated_at": "2026-12-18T00:00:00Z"
        });
        // User rotates; sidecar emits keys.updated before the IPC response, so a
        // background keys.list refresh can apply first.
        let rotate = model.issue_request(AppModel::key_rotate_request("k1"));
        let bg_list = model.issue_request(AppModel::keys_list_request().background());
        model.apply_response(&bg_list, Ok(json!({"keys": [key.clone()]})));
        assert_eq!(model.keys.secret_display(), None);
        model.apply_response(
            &rotate,
            Ok(json!({"key": key, "token": "egomcp_late_rotate_secret"})),
        );
        assert_eq!(model.keys.secret_display(), Some("egomcp_late_rotate_secret"));
        assert!(model.last_action.as_deref().unwrap().contains("已轮换 Key"));
        assert!(model.keys.last_result.as_deref().unwrap().contains("已轮换 Key"));
        // Refresh list again; secret remains until user copies/clears it.
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [key]})),
        );
        assert_eq!(model.keys.secret_display(), Some("egomcp_late_rotate_secret"));
        let copied = model.keys.copy_secret_and_clear().expect("secret copy");
        assert_eq!(copied, "egomcp_late_rotate_secret");
        assert_eq!(model.keys.secret_display(), None);
    }


    #[test]
    fn test_initial_refresh_and_event_specs_include_overview_queries() {
        let mut model = AppModel::default();
        let initial = model.initial_refresh_requests();
        assert!(initial.iter().any(|s| s.kind == RequestKind::OverviewTodayStats));
        assert!(initial.iter().any(|s| s.kind == RequestKind::OverviewYesterdayStats));
        assert!(initial.iter().any(|s| s.kind == RequestKind::OverviewRecent));
        assert!(initial
            .iter()
            .filter(|s| matches!(
                s.kind,
                RequestKind::OverviewTodayStats
                    | RequestKind::OverviewYesterdayStats
                    | RequestKind::OverviewRecent
            ))
            .all(|s| s.origin == RequestOrigin::Background));

        // Overview request params carry local-day bounds (UTC+8).
        let now = crate::model::parse_rfc3339_utc("2026-12-18T16:30:00Z").unwrap() * 1000;
        let offset = super::super::overview::local_utc_offset_seconds(now / 1000);
        let today = AppModel::overview_today_request(now);
        assert_eq!(today.method, "audit.stats");
        assert_eq!(today.kind, RequestKind::OverviewTodayStats);
        let (from_ms, to_ms) = super::super::overview::local_day_bounds_ms(now, offset);
        assert_eq!(today.params["from_ms"], json!(from_ms));
        assert_eq!(today.params["to_ms"], json!(to_ms));
        assert_eq!(to_ms - from_ms, super::super::overview::DAY_MS);
        let yesterday = AppModel::overview_yesterday_request(now);
        assert_eq!(yesterday.kind, RequestKind::OverviewYesterdayStats);
        assert_eq!(yesterday.params["to_ms"].as_i64().unwrap(), from_ms);
        let recent = AppModel::overview_recent_request();
        assert_eq!(recent.method, "audit.query");
        assert_eq!(recent.params["limit"], 5);

        // Poll cadence: every 4th status poll triggers overview refresh.
        let status = json!({"version": "0.1.0-internal.2", "pid": 1, "url": "http://127.0.0.1:38471/mcp"});
        let mut polls = 0;
        for _ in 0..8 {
            model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
            let reqs = model.overview_poll_requests(now);
            if !reqs.is_empty() {
                polls += 1;
                assert!(reqs.iter().any(|s| s.kind == RequestKind::OverviewRecent));
                assert!(reqs.iter().all(|s| s.origin == RequestOrigin::Background));
            }
        }
        assert_eq!(polls, 2, "polls 4 and 8 refresh overview");
    }

    #[test]
    fn test_overview_auto_refresh_batch_cadence_and_freshness_flags() {
        let mut model = AppModel::default();
        model.clock_unix_override = Some(1_797_606_000);
        model.utc_offset_override = Some(28800);
        let status = json!({"version": "0.1.0-internal.2", "pid": 1, "url": "http://127.0.0.1:38471/mcp"});
        let now = 1_797_606_000_000i64;
        model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
        assert_eq!(model.overview.status_last_success_unix, Some(1_797_606_000));
        assert!(!model.overview.mcp_stale);

        // Entering/returning to Overview refreshes all visible data immediately.
        assert_eq!(model.workspace, Workspace::Overview);
        assert!(model.select_workspace(Workspace::Keys));
        assert!(model.select_workspace(Workspace::Overview));
        let enter = model.enter_workspace_requests();
        let kinds: Vec<&str> = enter.iter().map(|s| s.kind.name()).collect();
        assert_eq!(
            kinds,
            vec![
                "OverviewTodayStats",
                "OverviewYesterdayStats",
                "OverviewRecent",
                "FrpGet",
                "SessionsList",
                "ApprovalsList",
            ]
        );
        assert!(enter.iter().all(|s| s.origin == RequestOrigin::Background));

        // Poll 4..=40: page batch every 4th poll, Doctor only on the 40th (~60s).
        let mut batch_polls = 0;
        let mut doctor_polls = 0;
        for _ in 0..40 {
            model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
            let reqs = model.overview_poll_requests(now);
            if !reqs.is_empty() {
                batch_polls += 1;
                let has_doctor = reqs.iter().any(|s| s.kind == RequestKind::Doctor);
                if has_doctor {
                    doctor_polls += 1;
                    assert_eq!(reqs.len(), 7);
                    assert_eq!(model.status_poll_count, 40);
                } else {
                    assert_eq!(reqs.len(), 6);
                }
                assert!(reqs.iter().any(|s| s.kind == RequestKind::FrpGet));
                assert!(reqs.iter().any(|s| s.kind == RequestKind::SessionsList));
                assert!(reqs.iter().any(|s| s.kind == RequestKind::ApprovalsList));
                assert!(reqs.iter().all(|s| s.origin == RequestOrigin::Background));
            }
        }
        assert_eq!(batch_polls, 10);
        assert_eq!(doctor_polls, 1);

        // Doctor success records the browser check timestamp (~1 min cadence).
        assert!(model.overview.doctor_checked_unix.is_none());
        let doctor = model.issue_auto_refresh_request(AppModel::doctor_request());
        model.apply_response(
            &doctor,
            Ok(json!({
                "cli_path": "", "cli_available": false, "run_version": "",
                "disk_version": "", "skill_version": "", "skill_compatible": false,
                "probe_ok": false, "compatible": false, "warnings": [], "checks": []
            })),
        );
        assert_eq!(model.overview.doctor_checked_unix, Some(1_797_606_000));
        let browser = super::super::overview::browser_check_view(&model, 28800);
        assert_eq!(browser.label, "浏览器 · 23:00 需检查");

        // MCP status poll failure marks existing status stale; recovery clears it.
        model.apply_status_poll(SidecarState::Running, Err(remote_error("sidecar_unavailable", "timeout")));
        assert!(model.overview.mcp_stale);
        assert_eq!(
            super::super::overview::mcp_status_view(&model),
            ("数据已过期", crate::model::StatusTone::Warning)
        );
        model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
        assert!(!model.overview.mcp_stale);
        assert_eq!(
            super::super::overview::mcp_status_view(&model),
            ("运行中", crate::model::StatusTone::Success)
        );

        // FRP background refresh success updates state + freshness timestamp.
        let frp_success = model.issue_auto_refresh_request(AppModel::frp_get_request().background());
        model.apply_response(
            &frp_success,
            Ok(frp_state_json(
                "running",
                json!({"listen_host": "127.0.0.1", "listen_port": 7000}),
            )),
        );
        assert_eq!(model.overview.frp_last_success_unix, Some(1_797_606_000));
        assert!(!model.overview.frp_refresh_failed);
        assert!(!super::super::overview::frp_card_view(&model, 28800).stale);

        // A failed background refresh keeps the last snapshot but marks it stale.
        let frp_fail = model.issue_auto_refresh_request(AppModel::frp_get_request().background());
        model.apply_response(&frp_fail, Err(remote_error("sidecar_unavailable", "timeout")));
        assert!(model.overview.frp_refresh_failed);
        let view = super::super::overview::frp_card_view(&model, 28800);
        assert!(view.stale);
        assert_eq!(view.status_label, "数据已过期");
        assert!(view.online_clients.is_some(), "stale snapshot keeps prior values");
        assert!(view.dimmed);

        // Next success clears the stale flag and restores fresh values.
        let frp_recover = model.issue_auto_refresh_request(AppModel::frp_get_request().background());
        model.apply_response(
            &frp_recover,
            Ok(frp_state_json(
                "running",
                json!({"listen_host": "127.0.0.1", "listen_port": 7000}),
            )),
        );
        assert!(!model.overview.frp_refresh_failed);
        assert!(!super::super::overview::frp_card_view(&model, 28800).stale);

        // Off Overview, event-driven overview metric queries stay untracked so
        // they never leak into another page's pending auto-refresh set.
        model.select_workspace(Workspace::History);
        let specs = model.background_specs_for_event(&event(1, "audit.updated"));
        let overview_specs: Vec<RequestSpec> = specs
            .into_iter()
            .filter(|s| {
                matches!(
                    s.kind,
                    RequestKind::OverviewTodayStats
                        | RequestKind::OverviewYesterdayStats
                        | RequestKind::OverviewRecent
                )
            })
            .collect();
        assert_eq!(overview_specs.len(), 3);
        for spec in overview_specs {
            assert!(!model.is_auto_refresh_pending(&spec.kind));
            let issued = model.issue_auto_refresh_request(spec);
            assert_eq!(issued.origin, RequestOrigin::Background);
            assert!(!model.is_auto_refresh_pending(&issued.kind));
        }
        assert!(!model
            .pending_auto_refresh_kinds()
            .iter()
            .any(|key| key.starts_with("overview_")));
    }

    #[test]
    fn test_overview_background_refresh_does_not_overwrite_user_feedback() {
        let mut model = AppModel::default();
        // User action succeeds and sets feedback.
        let user_spec = model.issue_request(AppModel::status_request());
        model.apply_response(&user_spec, Ok(json!({"version": "0.1.0-internal.2", "pid": 1, "paused": false})));
        let last_action = model.last_action.clone();
        let last_error = model.last_error.clone();
        assert!(last_action.is_some());

        // Background overview stats/recent responses update state silently.
        let today = model.issue_request(AppModel::overview_today_request(1_797_606_000_000).background());
        let yday = model.issue_request(AppModel::overview_yesterday_request(1_797_606_000_000).background());
        let recent = model.issue_request(AppModel::overview_recent_request().background());
        model.apply_response(&today, Ok(json!({"total": 128, "by_status": {"success": 126}, "avg_duration_ms": 246.0})));
        model.apply_response(&yday, Ok(json!({"total": 120, "by_status": {"success": 118}, "avg_duration_ms": 280.0})));
        model.apply_response(&recent, Ok(json!({"items": [{"id": "r1", "tool": "navigate", "ts": 10}]})));
        assert_eq!(model.last_action, last_action);
        assert_eq!(model.last_error, last_error);
        assert_eq!(model.overview.today_stats.as_ref().unwrap().total, 128);
        assert_eq!(model.overview.yesterday_stats.as_ref().unwrap().total, 120);
        assert_eq!(model.overview.recent.len(), 1);
        let metrics = super::super::overview::metrics(&model);
        assert_eq!(metrics.today_calls, 128);
        assert_eq!(metrics.success_rate, Some(98.4));
        assert_eq!(metrics.delta_pct, Some(-12));

        // A background failure does not clobber user feedback either.
        let bad = model.issue_request(AppModel::overview_recent_request().background());
        model.apply_response(&bad, Err(SidecarError::Remote(crate::ipc::IpcError { field: None, code: "x".into(), message: "y".into() })));
        assert_eq!(model.last_action, last_action);
        assert_eq!(model.last_error, last_error);
    }

    #[test]
    fn test_theme_switch_preserves_keys_wizard_and_settings_draft() {
        use crate::theme::{SystemAppearance, ThemeMode, ThemePreference, ThemeState};
        let mut model = AppModel::default();
        model.keys.show_wizard = true;
        model.keys.wizard.name = "draft-name".into();
        model.keys.wizard.profile = "工作".into();
        model.keys.wizard.allowed_domains = "example.com".into();
        model.keys.wizard.advanced.file_upload = true;
        model.keys.wizard.advanced_ack = true;
        model.keys.one_time_secret = Some(crate::model::OneTimeSecret {
            key_id: "k1".into(), key_name: "k".into(), title: "secret".into(), token: "egomcp_x".into(),
        });
        model.settings.form.listen_port = "40001".into();
        model.settings.form.retention_days = "45".into();
        model.settings.form.upload_roots = "/tmp/u".into();
        model.settings.error = Some("端口冲突草稿错误".into());
        let before = model.clone();
        let mut theme = ThemeState::new(ThemePreference::System, SystemAppearance::Light);
        assert_eq!(theme.mode(), ThemeMode::Light);
        assert!(theme.apply_system_appearance(SystemAppearance::Dark));
        assert_eq!(theme.mode(), ThemeMode::Dark);
        assert_eq!(model, before);
        assert!(theme.set_preference(ThemePreference::Light, SystemAppearance::Dark));
        assert_eq!(theme.mode(), ThemeMode::Light);
        assert_eq!(model, before);
        assert_eq!(model.keys.wizard.name, "draft-name");
        assert_eq!(model.settings.form.listen_port, "40001");
        assert!(model.keys.one_time_secret.is_some());
        assert_eq!(model.settings.error.as_deref(), Some("端口冲突草稿错误"));
    }


    #[test]
    fn test_copy_long_connection_url_uses_full_address() {
        let long_url = "http://127.0.0.1:38471/mcp/workspaces/production-long-access-path-0123456789abcdef";
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::SettingsGet,
            Ok(json!({
                "settings": {
                    "listen_host": "127.0.0.1", "listen_port": 38471,
                    "network_mode": "loopback", "retention_days": 30,
                    "screenshot_storage": "session_cache",
                    "upload_roots": [], "download_root": "",
                    "max_upload_bytes": 1, "max_download_file_bytes": 1,
                    "max_download_session_bytes": 1, "max_request_body_bytes": 1
                },
                "url": long_url,
                "listen_addr": "127.0.0.1:38471"
            })),
        );
        assert_eq!(model.current_url(), long_url);
        let copied = model.copy_connection_url().expect("copy url");
        assert_eq!(copied, long_url);
        assert!(model.clipboard_notice.as_deref().unwrap_or("").contains(long_url));
        assert!(model.clipboard_notice.as_deref().unwrap_or("").len() > long_url.len());
    }

    #[test]
    fn test_notifications_for_user_feedback_and_realtime_audit() {
        use crate::notifications::NotificationLevel;
        let mut model = AppModel::default();
        // Empty model: copying when no URL is configured warns instead of copying.
        assert_eq!(model.copy_connection_url(), None);
        assert_eq!(model.notifications.items.len(), 1);
        assert_eq!(model.notifications.items[0].level, NotificationLevel::Warning);
        assert!(model.notifications.items[0].body.contains("未设置"));

        // User operation success raises one notification; background refresh does not.
        let status = model.issue_request(AppModel::status_request());
        model.apply_response(
            &status,
            Ok(json!({"version": "0.1.0", "pid": 1, "url": "http://127.0.0.1:38471/mcp"})),
        );
        let before = model.notifications.items.len();
        assert_eq!(model.notifications.items[0].level, NotificationLevel::Success);
        assert_eq!(model.notifications.items[0].source, "概览");
        assert!(model.notifications.items[0].body.contains("已刷新状态"));
        let bg = model.issue_request(AppModel::overview_recent_request().background());
        model.apply_response(&bg, Ok(json!({"items": []})));
        assert_eq!(model.notifications.items.len(), before, "background refresh stays silent");

        // User failure raises an error notification with the workspace source.
        let failing = model.issue_request(model.settings_update_request().unwrap());
        model.apply_response(
            &failing,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "listen_failed".into(),
                message: "address already in use".into(),
            })),
        );
        assert_eq!(model.notifications.items[0].level, NotificationLevel::Error);
        assert_eq!(model.notifications.items[0].source, "监听与权限");
        assert!(model.notifications.items[0].body.contains("listen_failed"));

        // Local validation failures also use the same queue.
        model.record_local_failure(Workspace::Settings, "invalid_listen_port: bad port");
        assert_eq!(model.notifications.items[0].level, NotificationLevel::Error);
        assert_eq!(model.notifications.items[0].source, "监听与权限");
        assert!(model.notifications.items[0].body.contains("invalid_listen_port"));

        // Realtime audit completion events notify once and duplicate seq is dropped.
        let ev = Event {
            v: IPC_VERSION,
            event: "audit.updated".into(),
            seq: 1,
            data: Some(json!({"id": "req_1", "tool": "browser.open", "result_status": "success"})),
        };
        let count = model.notifications.items.len();
        assert!(model.push_event(&ev));
        assert_eq!(model.notifications.items.len(), count + 1);
        assert_eq!(model.notifications.items[0].source, "实时请求");
        assert_eq!(model.notifications.items[0].level, NotificationLevel::Success);
        assert!(model.notifications.items[0].body.contains("browser.open"));
        assert!(!model.push_event(&ev), "duplicate event ignored");
        assert_eq!(model.notifications.items.len(), count + 1);
        let err_ev = Event {
            v: IPC_VERSION,
            event: "audit.updated".into(),
            seq: 2,
            data: Some(json!({"id": "req_2", "mcp_method": "tools/call", "result_status": "error"})),
        };
        assert!(model.push_event(&err_ev));
        assert_eq!(model.notifications.items[0].level, NotificationLevel::Error);
        assert!(model.notifications.items[0].body.contains("tools/call"));

        // Copy URL success notification.
        model.settings.url = "https://mcp.example.test/mcp".into();
        let copied = model.copy_connection_url().expect("copy url");
        assert_eq!(copied, "https://mcp.example.test/mcp");
        assert_eq!(model.notifications.items[0].level, NotificationLevel::Info);
        assert_eq!(model.notifications.items[0].source, "剪贴板");
        assert!(model.notifications.items[0].body.contains("https://mcp.example.test/mcp"));

        // Sidecar restart sticky resolves once the sidecar is running again.
        model.note_sidecar_restarting();
        assert!(model.notifications.items[0].sticky);
        assert_eq!(model.notifications.items[0].source, "服务");
        assert!(model.apply_status_poll(SidecarState::Running, Ok(json!({"version": "0.1.0"}))));
        assert!(!model.notifications.items[0].sticky || model.notifications.items[0].dismissed);
        let sticky_left = model
            .notifications
            .items
            .iter()
            .filter(|n| n.sticky && n.source == "服务" && !n.dismissed)
            .count();
        assert_eq!(sticky_left, 0);
    }

    #[test]
    fn test_audit_updated_event_refreshes_applied_filter_and_overview() {
        let mut model = AppModel::default();
        model.audit.filter_form.tool = "click".into();
        model.audit.filter_form.statuses = vec!["success".into()];
        let q = model.audit_query_request();
        model.apply_response(
            &q,
            Ok(json!({"items": [{"id": "r1", "tool": "click", "result_status": "success", "ts": 10}], "total": 1})),
        );
        model.audit.select("r1");
        let feedback_before = model.last_action.clone();
        let notifications_before = model.notifications.items.len();
        // Draft edits not yet queried must not affect the background refresh.
        model.audit.filter_form.tool = "unsent-draft".into();
        let ev = Event {
            v: IPC_VERSION,
            event: "audit.updated".into(),
            seq: 1,
            data: Some(json!({"id": "r2", "tool": "click", "result_status": "success"})),
        };
        let specs = model.background_specs_for_event(&ev);
        let refresh = specs
            .iter()
            .find(|s| s.kind == RequestKind::AuditRefresh)
            .expect("background audit refresh");
        assert_eq!(refresh.origin, RequestOrigin::Background);
        assert_eq!(refresh.method, "audit.query");
        assert_eq!(refresh.params["tool"], "click");
        assert_eq!(refresh.params["statuses"], json!(["success"]));
        assert_eq!(refresh.params["limit"], 500);
        assert!(specs.iter().any(|s| s.kind == RequestKind::AuditStats && s.origin == RequestOrigin::Background));
        assert!(specs.iter().any(|s| s.kind == RequestKind::OverviewRecent));
        assert!(specs.iter().all(|s| s.origin == RequestOrigin::Background));

        let refresh_spec = model.issue_request(refresh.clone());
        model.apply_response(
            &refresh_spec,
            Ok(json!({"items": [{"id": "r2", "tool": "click", "result_status": "success", "ts": 11}, {"id": "r1", "tool": "click", "result_status": "success", "ts": 10}], "total": 2})),
        );
        assert_eq!(model.audit.page.items.len(), 2);
        assert_eq!(model.audit.new_ids, vec!["r2".to_string()]);
        assert_eq!(model.audit.selected_id.as_deref(), Some("r1"));
        // Background refresh must not change user feedback or raise notifications.
        assert_eq!(model.last_action, feedback_before);
        assert_eq!(model.notifications.items.len(), notifications_before);
        assert_eq!(model.audit.filter_form.tool, "unsent-draft");
    }

    #[test]
    fn test_history_poll_every_4th_issues_full_refresh_batch_with_applied_filter() {
        let mut model = AppModel::default();
        model.select_workspace(Workspace::History);
        model.audit.filter.tool = "click".into();
        model.audit.filter_form.tool = "unsent-draft".into();
        let status = json!({"version": "0.1.0", "pid": 1, "url": "http://127.0.0.1:38471/mcp"});
        let now = 1_797_606_000_000i64;
        let mut refreshes = 0usize;
        let mut last_reqs = Vec::new();
        for i in 1..=8 {
            model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
            let reqs = model.overview_poll_requests(now);
            if reqs.is_empty() {
                continue;
            }
            assert_eq!(i % 4, 0, "History refreshes on polls 4 and 8");
            refreshes += 1;
            assert!(reqs.iter().all(|s| s.origin == RequestOrigin::Background));
            let kinds: Vec<&str> = reqs.iter().map(|s| s.kind.name()).collect();
            assert_eq!(
                kinds,
                vec!["AuditRefresh", "AuditStats", "SessionsList", "ApprovalsList"]
            );
            let records = reqs.iter().find(|s| s.kind == RequestKind::AuditRefresh).unwrap();
            assert_eq!(records.params["tool"], "click");
            assert_eq!(records.params["limit"], 500);
            last_reqs = reqs;
        }
        assert_eq!(refreshes, 2);
        assert_eq!(last_reqs.len(), 4);
    }

    #[test]
    fn test_tunnel_and_history_auto_refresh_enter_poll_health_and_dedupe() {
        let mut model = AppModel::default();
        let status = json!({"version": "0.1.0", "pid": 1, "url": "http://127.0.0.1:38471/mcp"});
        let now = 1_797_606_000_000i64;
        model.apply_status_poll(SidecarState::Running, Ok(status.clone()));

        // Entering Tunnel issues one silent background frp.get and marks it in
        // flight so duplicate event/poll refreshes coalesce.
        assert!(model.select_workspace(Workspace::Tunnel));
        let enter = model.enter_workspace_requests();
        assert_eq!(enter.len(), 1);
        assert_eq!(enter[0].method, "frp.get");
        assert_eq!(enter[0].origin, RequestOrigin::Background);
        let issued = model.issue_auto_refresh_request(enter[0].clone());
        assert!(model.is_auto_refresh_pending(&RequestKind::FrpGet));
        assert_eq!(model.pending_auto_refresh_kinds(), vec!["frp_get"]);
        let notifications_before = model.notifications.items.len();
        let action_before = model.last_action.clone();
        model.apply_response(&issued, Ok(frp_state_json("running", json!(null))));
        assert!(!model.is_auto_refresh_pending(&RequestKind::FrpGet));
        assert_eq!(model.notifications.items.len(), notifications_before);
        assert_eq!(model.last_action, action_before);

        // Staying on Tunnel polls frp.get every 4th status poll.
        for _ in 0..2 {
            model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
            assert!(model.overview_poll_requests(now).is_empty());
        }
        model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
        let poll = model.overview_poll_requests(now);
        assert_eq!(poll.len(), 1);
        assert_eq!(poll[0].kind, RequestKind::FrpGet);
        assert_eq!(poll[0].origin, RequestOrigin::Background);

        // Leaving Tunnel stops its polling; polls in other workspaces stay quiet.
        assert!(model.select_workspace(Workspace::Keys));
        assert!(model.enter_workspace_requests().is_empty());
        for _ in 0..4 {
            model.apply_status_poll(SidecarState::Running, Ok(status.clone()));
            assert!(model.overview_poll_requests(now).is_empty());
        }

        // Entering History issues records, stats, sessions and approvals using
        // the applied filter (never the unsubmitted draft).
        assert!(model.select_workspace(Workspace::History));
        model.audit.filter.tool = "navigate".into();
        model.audit.filter_form.tool = "draft-only".into();
        let enter = model.enter_workspace_requests();
        let kinds: Vec<&str> = enter.iter().map(|s| s.kind.name()).collect();
        assert_eq!(
            kinds,
            vec!["AuditRefresh", "AuditStats", "SessionsList", "ApprovalsList"]
        );
        assert!(enter.iter().all(|s| s.origin == RequestOrigin::Background));
        assert_eq!(enter[0].params["tool"], "navigate");
        let issued: Vec<RequestSpec> = enter
            .into_iter()
            .map(|spec| model.issue_auto_refresh_request(spec))
            .collect();
        let mut pending = model.pending_auto_refresh_kinds();
        pending.sort_unstable();
        assert_eq!(
            pending,
            vec!["approvals_list", "audit_refresh", "audit_stats", "sessions_list"]
        );
        let notifications_before = model.notifications.items.len();
        let action_before = model.last_action.clone();
        model.apply_response(
            &issued[0],
            Ok(json!({"items": [{"id": "r1", "tool": "navigate", "result_status": "success", "ts": 1}], "total": 1})),
        );
        model.apply_response(&issued[1], Ok(json!({"total": 0})));
        model.apply_response(&issued[2], Ok(json!({"sessions": []})));
        model.apply_response(&issued[3], Ok(json!({"approvals": []})));
        assert!(model.pending_auto_refresh_kinds().is_empty());
        assert_eq!(model.notifications.items.len(), notifications_before);
        assert_eq!(model.last_action, action_before);
        assert_eq!(model.audit.filter_form.tool, "draft-only");

        // Two consecutive background failures surface a page hint without
        // toasts/banners; a success clears it.
        for attempt in 1..=2 {
            let spec = model.issue_auto_refresh_request(model.audit_refresh_request());
            model.apply_response(&spec, Err(remote_error("sidecar_unavailable", "ipc timeout")));
            if attempt == 1 {
                assert!(model.history_refresh_hint().is_none());
            } else {
                let hint = model.history_refresh_hint().expect("history hint after 2 failures");
                assert!(hint.contains("活动历史自动请求记录刷新连续失败 2 次"), "{hint}");
                assert!(hint.contains("ipc timeout"), "{hint}");
                assert!(hint.contains("将自动重试"), "{hint}");
            }
        }
        assert!(model.audit.error.is_none());
        assert_eq!(model.notifications.items.len(), notifications_before);
        assert_eq!(model.last_action, action_before);
        let spec = model.issue_auto_refresh_request(model.audit_refresh_request());
        model.apply_response(&spec, Ok(json!({"items": [], "total": 0})));
        assert!(model.history_refresh_hint().is_none());

        // Tunnel failures have their own page hint; leaving the page clears it.
        assert!(model.select_workspace(Workspace::Tunnel));
        for attempt in 1..=2 {
            let spec = model.issue_auto_refresh_request(AppModel::frp_get_request().background());
            model.apply_response(&spec, Err(remote_error("sidecar_unavailable", "frp timeout")));
            if attempt == 1 {
                assert!(model.tunnel_refresh_hint().is_none());
            } else {
                let hint = model.tunnel_refresh_hint().expect("tunnel hint after 2 failures");
                assert!(hint.contains("内网穿透自动状态刷新连续失败 2 次"), "{hint}");
                assert!(hint.contains("frp timeout"), "{hint}");
            }
        }
        assert_eq!(model.notifications.items.len(), notifications_before);
        assert_eq!(model.last_action, action_before);
        let spec = model.issue_auto_refresh_request(AppModel::frp_get_request().background());
        model.apply_response(&spec, Ok(frp_state_json("running", json!(null))));
        assert!(model.tunnel_refresh_hint().is_none());
        assert!(model.select_workspace(Workspace::History));
        let spec = model.issue_auto_refresh_request(model.audit_refresh_request());
        model.apply_response(&spec, Err(remote_error("sidecar_unavailable", "again")));
        let spec = model.issue_auto_refresh_request(model.audit_refresh_request());
        model.apply_response(&spec, Err(remote_error("sidecar_unavailable", "again")));
        assert!(model.history_refresh_hint().is_some());
        assert!(model.select_workspace(Workspace::Overview));
        assert!(model.history_refresh_hint().is_none());
    }

    #[test]
    fn test_screenshot_missing_error_is_inline_only_and_refresh_preserves_preview() {
        let mut model = AppModel::default();
        model.select_workspace(Workspace::History);
        let notifications_before = model.notifications.items.len();
        let action_before = model.last_action.clone();

        // Missing original: inline record error only, no toast or page banner.
        let missing = model.issue_request(AppModel::screenshot_request("shot_missing"));
        model.apply_response(
            &missing,
            Err(remote_error("screenshot_not_found", "screenshot not found")),
        );
        let message = model
            .audit
            .screenshot_error_for("shot_missing")
            .expect("inline screenshot error")
            .to_string();
        assert!(message.contains("截图原图已不存在"), "{message}");
        assert!(message.contains("请确认截图存储设置"), "{message}");
        assert!(model.audit.error.is_none(), "no global page banner for a missing screenshot");
        assert_eq!(model.notifications.items.len(), notifications_before);
        assert_eq!(model.last_action, action_before);
        assert_eq!(model.last_error, None);
        assert!(model.audit.screenshot_error_for("shot_other").is_none());

        // Retrying when the original becomes available clears the record error
        // and loads the preview.
        let ok = model.issue_request(AppModel::screenshot_request("shot_missing"));
        let png = b"\x89PNG\r\n\x1a\nfake-preview";
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        model.apply_response(
            &ok,
            Ok(json!({
                "id": "shot_missing", "mime": "image/png",
                "size_bytes": png.len(), "data_base64": encoded
            })),
        );
        assert!(model.audit.screenshot_error_for("shot_missing").is_none());
        let preview = model.audit.screenshot.clone().expect("preview loaded");
        assert_eq!(preview.id, "shot_missing");
        assert_eq!(preview.bytes, png);

        // Background History refresh keeps the opened preview intact.
        let refresh = model.issue_auto_refresh_request(model.audit_refresh_request());
        model.apply_response(
            &refresh,
            Ok(json!({
                "items": [{"id": "r1", "tool": "screenshot", "result_status": "success",
                            "ts": 10, "screenshot_id": "shot_missing"}],
                "total": 1
            })),
        );
        let after_refresh = model.audit.screenshot.as_ref().expect("preview survives refresh");
        assert_eq!(after_refresh.id, "shot_missing");
        assert_eq!(after_refresh.bytes, png);
        assert_eq!(model.audit.page.items[0].screenshot_id, "shot_missing");

        // If the opened original is deleted and the user reloads it, the
        // matching screenshot_not_found clears that old preview and leaves only
        // the inline error on the record; no toast or banner is raised.
        let notifications_before_reload = model.notifications.items.len();
        let action_before_reload = model.last_action.clone();
        let reload = model.issue_request(AppModel::screenshot_request("shot_missing"));
        model.apply_response(
            &reload,
            Err(remote_error("screenshot_not_found", "screenshot not found")),
        );
        assert!(
            model.audit.screenshot.is_none(),
            "reloading a deleted original must clear the old preview"
        );
        assert!(model
            .audit
            .screenshot_error_for("shot_missing")
            .is_some_and(|m| m.contains("截图原图已不存在")));
        assert!(model.audit.error.is_none());
        assert_eq!(model.last_error, None);
        assert_eq!(model.notifications.items.len(), notifications_before_reload);
        assert_eq!(model.last_action, action_before_reload);

        // Retrying once the original is available restores the preview.
        let retry = model.issue_request(AppModel::screenshot_request("shot_missing"));
        model.apply_response(
            &retry,
            Ok(json!({
                "id": "shot_missing", "mime": "image/png",
                "size_bytes": png.len(), "data_base64": encoded
            })),
        );
        let preview = model.audit.screenshot.clone().expect("preview restored");
        assert_eq!(preview.id, "shot_missing");
        assert!(model.audit.screenshot_error_for("shot_missing").is_none());

        // A newer preview for shot_missing is opened while an earlier request
        // for shot_late is still in flight. When that late failure arrives it
        // must not clear the other opened screenshot.
        let late = model.issue_request(AppModel::screenshot_request("shot_late"));
        let newer = model.issue_request(AppModel::screenshot_request("shot_missing"));
        model.apply_response(
            &newer,
            Ok(json!({
                "id": "shot_missing", "mime": "image/png",
                "size_bytes": png.len(), "data_base64": encoded
            })),
        );
        let notifications_before_late = model.notifications.items.len();
        let action_before_late = model.last_action.clone();
        model.apply_response(
            &late,
            Err(remote_error("screenshot_not_found", "screenshot not found")),
        );
        assert_eq!(
            model.audit.screenshot.as_ref().map(|p| p.id.as_str()),
            Some("shot_missing"),
            "late failure must not clear another opened preview"
        );
        assert!(model.audit.screenshot_error_for("shot_late").is_none());
        assert!(model.audit.error.is_none());
        assert_eq!(model.notifications.items.len(), notifications_before_late);
        assert_eq!(model.last_action, action_before_late);

        // A current failure for a different record surfaces inline on that
        // record only and still preserves the other opened preview.
        let other_missing = model.issue_request(AppModel::screenshot_request("shot_other"));
        model.apply_response(
            &other_missing,
            Err(remote_error("screenshot_not_found", "screenshot not found")),
        );
        assert_eq!(
            model.audit.screenshot.as_ref().map(|p| p.id.as_str()),
            Some("shot_missing")
        );
        assert!(model
            .audit
            .screenshot_error_for("shot_other")
            .is_some_and(|m| m.contains("截图原图已不存在")));
        assert_eq!(model.notifications.items.len(), notifications_before_late);
        assert_eq!(model.last_action, action_before_late);

        // Malformed screenshot responses also stay inline, never as a banner,
        // and do not clear a preview opened for another record.
        let notifications_before = model.notifications.items.len();
        let bad = model.issue_request(AppModel::screenshot_request("shot_bad"));
        model.apply_response(&bad, Ok(json!({"id": "shot_bad"})));
        assert!(model
            .audit
            .screenshot_error_for("shot_bad")
            .is_some_and(|m| m.contains("加载截图失败")));
        assert_eq!(
            model.audit.screenshot.as_ref().map(|p| p.id.as_str()),
            Some("shot_missing")
        );
        assert!(model.audit.error.is_none());
        assert_eq!(model.notifications.items.len(), notifications_before);
        let _ = std::fs::remove_file(preview.path);
    }

    #[test]
    fn test_sticky_restart_resolves_on_failure_and_stop() {
        let mut model = AppModel::default();
        model.note_sidecar_restarting();
        assert!(model
            .notifications
            .items
            .iter()
            .any(|n| n.sticky && n.source == "服务" && !n.dismissed));
        model.note_sidecar_restart_failed("spawn failed");
        assert!(
            !model
                .notifications
                .items
                .iter()
                .any(|n| n.sticky && n.source == "服务" && !n.dismissed),
            "restart failure must resolve the sticky toast"
        );
        assert_eq!(model.notifications.items[0].level, crate::notifications::NotificationLevel::Error);
        assert!(model.notifications.items[0].body.contains("spawn failed"));

        let mut stopped = AppModel::default();
        stopped.sidecar_running = true;
        stopped.note_sidecar_restarting();
        stopped.apply_status_poll(
            SidecarState::Stopped {
                reason: "exit 1".into(),
            },
            Err(SidecarError::NotRunning),
        );
        assert!(
            !stopped
                .notifications
                .items
                .iter()
                .any(|n| n.sticky && n.source == "服务" && !n.dismissed),
            "sidecar stop during restart must resolve the sticky toast"
        );
        assert!(stopped
            .notifications
            .items
            .iter()
            .any(|n| n.level == crate::notifications::NotificationLevel::Error));
    }

    #[test]
    fn test_pending_settings_url_does_not_fall_back_to_stale_status_url() {
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::Status,
            Ok(json!({"version": "0.1.0", "pid": 1, "url": "http://127.0.0.1:38471/mcp"})),
        );
        assert_eq!(model.current_url(), "http://127.0.0.1:38471/mcp");
        model.apply_result(
            RequestKind::SettingsGet,
            Ok(json!({
                "settings": {
                    "listen_host": "0.0.0.0", "listen_port": 38471,
                    "network_mode": "vpn", "external_url": ""
                },
                "url": "",
                "local_url": "http://0.0.0.0:38471/mcp",
                "listen_addr": "0.0.0.0:38471"
            })),
        );
        assert_eq!(model.current_url(), "", "loaded settings with pending URL must win over stale status url");
        assert_eq!(model.copy_connection_url(), None);
        assert_eq!(
            model.notifications.items[0].level,
            crate::notifications::NotificationLevel::Warning
        );
        assert!(model.notifications.items[0].body.contains("未设置可复制的接入 URL"));
    }

    #[test]
    fn test_ipc_audit_updated_refreshes_without_realtime_toast() {
        let mut model = AppModel::default();
        let ev = Event {
            v: IPC_VERSION,
            event: "audit.updated".into(),
            seq: 1,
            data: Some(json!({"id": "evt_1", "tool": "key.created", "mcp_method": "ipc", "result_status": "success"})),
        };
        assert!(model.push_event(&ev));
        assert!(model.notifications.items.is_empty(), "IPC audit rows must not raise duplicate realtime toasts");
        let specs = model.background_specs_for_event(&ev);
        assert!(specs.iter().any(|s| s.kind == RequestKind::AuditRefresh));
        assert!(specs.iter().any(|s| s.kind == RequestKind::OverviewRecent));
    }

    #[test]
    fn test_manual_history_refresh_uses_applied_filter() {
        let mut model = AppModel::default();
        model.audit.filter_form.tool = "click".into();
        let q = model.audit_query_request();
        model.apply_response(
            &q,
            Ok(json!({"items": [{"id": "r1", "tool": "click", "result_status": "success"}], "total": 1})),
        );
        model.audit.filter_form.tool = "unsubmitted-draft".into();
        let spec = model.audit_manual_refresh_request();
        assert_eq!(spec.origin, RequestOrigin::User);
        assert_eq!(spec.kind, RequestKind::AuditQuery);
        assert_eq!(spec.params["tool"], "click");
        assert_eq!(spec.params["limit"], 500);
    }

    fn profile_list_value() -> Value {
        json!({"profiles": [
            {"id": "Default", "name": "Desk User", "is_default": true},
            {"id": "Work", "name": "Work", "is_default": false}
        ]})
    }

    fn seed_profiles(model: &mut AppModel) {
        model.keys.apply_profiles_result(&profile_list_value()).expect("profiles");
    }

    fn ok_key_json(id: &str, name: &str, profile: &str) -> Value {
        json!({
            "id": id, "name": name, "profile": profile,
            "scopes": ["session", "read", "action", "batch", "handoff"],
            "advanced": {"page_script": false, "cdp": false, "file_upload": false, "file_download": false},
            "allowed_domains": [], "disabled": false, "revoked": false,
            "created_at": "2026-12-18T00:00:00Z", "updated_at": "2026-12-18T00:00:00Z"
        })
    }

    fn remote_error(code: &str, message: &str) -> SidecarError {
        SidecarError::Remote(crate::ipc::IpcError { field: None, code: code.into(), message: message.into() })
    }

    #[test]
    fn test_key_submit_profile_resolves_id_and_unknown_opens_confirm() {
        use crate::model::keys::{KeySubmitAction, ProfileCreateDialogState, ProfileField};
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.keys.wizard.name = "desk".into();

        model.keys.wizard.profile = "Work".into();
        model.submit_key_create();
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "keys.create");
        assert_eq!(q[0].params["profile"], "Work");

        // Unique display name resolves to the runtime ID, never the display name.
        model.keys.wizard.profile = "Desk User".into();
        model.submit_key_create();
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].params["profile"], "Default");
        assert_eq!(model.keys.wizard.profile, "Desk User");
        assert_eq!(model.keys.wizard.profile_id.as_deref(), Some("Default"));

        model.keys.wizard.profile = "Brand New".into();
        model.submit_key_create();
        assert!(model.take_queued_requests().is_empty(), "no keys.create before confirmation");
        let dlg = model.keys.profile_dialog.as_ref().expect("confirm dialog");
        assert_eq!(dlg.state, ProfileCreateDialogState::Confirm);
        assert_eq!(dlg.field, ProfileField::Create);
        assert_eq!(dlg.input, "Brand New");
        assert_eq!(dlg.action, KeySubmitAction::CreateKey);
        assert_eq!(dlg.confirm_message(), "Profile “Brand New” 不存在，是否新建？");
    }

    #[test]
    fn test_profile_create_request_timeout_matches_go_side() {
        let create = AppModel::profile_create_request("Fresh");
        assert_eq!(
            create.request_timeout(),
            crate::sidecar::PROFILE_CREATE_REQUEST_TIMEOUT
        );
        assert!(
            create.request_timeout() >= std::time::Duration::from_secs(20),
            "profiles.create must outlast the Go side's 15s runtime deadline"
        );
        assert_eq!(
            AppModel::profiles_request().request_timeout(),
            crate::sidecar::DEFAULT_REQUEST_TIMEOUT
        );
    }

    #[test]
    fn test_key_update_profile_confirm_create_continues_update() {
        use crate::model::keys::{KeySubmitAction, ProfileCreateDialogState, ProfileField};
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [ok_key_json("k1", "one", "Default")]})),
        );
        model.keys.select("k1");
        assert_eq!(model.keys.edit.profile, "Desk User");
        assert_eq!(model.keys.edit.profile_id.as_deref(), Some("Default"));
        model.submit_key_update();
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "keys.update");
        assert_eq!(q[0].params["profile"], "Default");

        model.keys.edit.profile = "Fresh".into();
        model.submit_key_update();
        let dlg = model.keys.profile_dialog.as_ref().expect("confirm");
        assert_eq!(dlg.field, ProfileField::Edit);
        assert_eq!(dlg.action, KeySubmitAction::UpdateKey { key_id: "k1".into() });
        assert_eq!(dlg.state, ProfileCreateDialogState::Confirm);
        assert!(model.take_queued_requests().is_empty());

        let spec = model.start_profile_create().expect("profiles.create spec");
        assert_eq!(spec.method, "profiles.create");
        assert_eq!(spec.params, json!({"name": "Fresh"}));
        assert_eq!(
            model.keys.profile_dialog.as_ref().unwrap().state,
            ProfileCreateDialogState::Creating
        );
        assert!(model.start_profile_create().is_none(), "busy locks duplicate click");
        let issued = model.issue_request(spec);
        model.apply_response(&issued, Ok(json!({"id": "p-fresh", "name": "Fresh"})));
        assert!(model.keys.profile_dialog.is_none());
        assert_eq!(model.keys.edit.profile, "Fresh");
        assert_eq!(model.keys.edit.profile_id.as_deref(), Some("p-fresh"));
        let q = model.take_queued_requests();
        let methods: Vec<&str> = q.iter().map(|s| s.method).collect();
        assert_eq!(methods, vec!["profiles.list", "keys.update"]);
        assert_eq!(q[1].params["id"], "k1");
        assert_eq!(q[1].params["profile"], "p-fresh");
    }

    #[test]
    fn test_key_submit_waits_for_loading_profiles_then_continues() {
        use crate::model::keys::{KeySubmitAction, ProfileLoadState};
        let mut model = AppModel::default();
        model.keys.wizard.name = "k".into();
        model.keys.wizard.profile = "Work".into();
        model.submit_key_create();
        assert_eq!(model.keys.pending_submit, Some(KeySubmitAction::CreateKey));
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loading);
        assert!(model.keys.profile_dialog.is_none(), "loading must not prompt create");
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "profiles.list");
        // Clicking again while loading queues nothing extra and keeps waiting.
        model.submit_key_create();
        assert!(model.take_queued_requests().is_empty());

        let issued = model.issue_request(q.into_iter().next().unwrap());
        model.apply_response(&issued, Err(remote_error("upstream_unavailable", "down")));
        assert!(matches!(model.keys.profile_load, ProfileLoadState::Failed(_)));
        assert_eq!(model.keys.pending_submit, Some(KeySubmitAction::CreateKey));
        assert!(model.take_queued_requests().is_empty(), "no key request while list failed");
        assert!(model.keys.profile_dialog.is_none(), "load failure is not a new profile");

        // Explicit retry recovers and auto-continues the pending create.
        model.retry_profiles_load();
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "profiles.list");
        let issued = model.issue_request(q.into_iter().next().unwrap());
        model.apply_response(&issued, Ok(profile_list_value()));
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loaded);
        assert!(model.keys.pending_submit.is_none());
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "keys.create");
        assert_eq!(q[0].params["profile"], "Work");
    }

    #[test]
    fn test_submit_while_profile_load_failed_waits_and_reloads() {
        use crate::model::keys::{KeySubmitAction, ProfileLoadState};
        let mut model = AppModel::default();
        model.keys.set_profile_load_failed("runtime down");
        model.keys.wizard.name = "k".into();
        model.keys.wizard.profile = "Work".into();
        model.submit_key_create();
        assert_eq!(model.keys.pending_submit, Some(KeySubmitAction::CreateKey));
        assert!(model.keys.profile_dialog.is_none(), "load failure must not prompt create");
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loading);
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "profiles.list");
        let issued = model.issue_request(q.into_iter().next().unwrap());
        model.apply_response(&issued, Ok(profile_list_value()));
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "keys.create");
        assert_eq!(q[0].params["profile"], "Work");
    }

    #[test]
    fn test_edit_submit_waits_loading_then_continues_update() {
        use crate::model::keys::{KeySubmitAction, ProfileLoadState};
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [ok_key_json("k1", "one", "Default")]})),
        );
        model.keys.select("k1");
        // Simulate a refresh started while the edit form has an unsaved profile.
        model.keys.profile_load = ProfileLoadState::Loading;
        model.keys.edit.profile = "Work".into();
        model.submit_key_update();
        assert_eq!(
            model.keys.pending_submit,
            Some(KeySubmitAction::UpdateKey { key_id: "k1".into() })
        );
        assert!(model.take_queued_requests().is_empty());
        let spec = model.issue_request(AppModel::profiles_request());
        model.apply_response(&spec, Ok(profile_list_value()));
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "keys.update");
        assert_eq!(q[0].params["id"], "k1");
        assert_eq!(q[0].params["profile"], "Work");
    }

    #[test]
    fn test_profile_create_success_and_key_failure_retains_new_profile() {
        use crate::model::keys::{
            KeySubmitAction, ProfileCreateDialogState, ProfileLoadState, PROFILE_CREATED_KEY_FAILED_TEXT,
        };
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.keys.wizard.name = "k".into();
        model.keys.wizard.profile = "NewOne".into();
        model.submit_key_create();
        let spec = model.start_profile_create().expect("create spec");
        assert_eq!(
            model.keys.profile_dialog.as_ref().unwrap().state,
            ProfileCreateDialogState::Creating
        );
        let issued = model.issue_request(spec);
        model.apply_response(&issued, Ok(json!({"id": "p-new", "name": "NewOne"})));
        assert!(model.keys.profile_dialog.is_none());
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loaded);
        assert!(model.keys.profiles.iter().any(|p| p.id == "p-new" && p.name == "NewOne"));
        assert_eq!(model.keys.wizard.profile, "NewOne");
        assert_eq!(model.keys.wizard.profile_id.as_deref(), Some("p-new"));
        assert_eq!(
            model.keys.profile_created_flow.as_ref().map(|f| (f.action.clone(), f.profile_id.as_str())),
            Some((KeySubmitAction::CreateKey, "p-new"))
        );
        let q = model.take_queued_requests();
        let methods: Vec<&str> = q.iter().map(|s| s.method).collect();
        assert_eq!(methods, vec!["profiles.list", "keys.create"]);
        assert_eq!(q[1].params["profile"], "p-new");
        let key_spec = q.into_iter().find(|s| s.method == "keys.create").unwrap();

        let issued_key = model.issue_request(key_spec);
        model.apply_response(&issued_key, Err(remote_error("store_unavailable", "disk full")));
        assert_eq!(model.keys.error.as_deref(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert!(model.last_action.as_deref().unwrap().contains(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert!(model.last_action_is_error);
        // New profile and selection are preserved for retry.
        assert!(model.keys.profiles.iter().any(|p| p.id == "p-new"));
        assert_eq!(model.keys.wizard.profile, "NewOne");
        assert_eq!(model.keys.wizard.profile_id.as_deref(), Some("p-new"));

        // Retrying submits the new Profile ID again; success clears the marker.
        model.submit_key_create();
        let retry = model.take_queued_requests();
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].method, "keys.create");
        assert_eq!(retry[0].params["profile"], "p-new");
        let issued_retry = model.issue_request(retry.into_iter().next().unwrap());
        model.apply_response(
            &issued_retry,
            Ok(json!({"key": ok_key_json("k-new", "k", "p-new"), "token": "egomcp_secret"})),
        );
        assert!(model.keys.profile_created_flow.is_none());
        assert_eq!(model.keys.error, None);
        assert_eq!(model.keys.keys[0].profile, "p-new");
    }

    #[test]
    fn test_profile_create_failure_retry_and_unsupported_refresh() {
        use crate::model::keys::{
            ProfileCreateDialogState, ProfileField, ProfileLoadState, PROFILE_UNSUPPORTED_TEXT,
        };
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.keys.wizard.name = "k".into();
        model.keys.wizard.profile = "NewOne".into();
        model.submit_key_create();
        let spec = model.start_profile_create().expect("create spec");
        let issued = model.issue_request(spec);
        model.apply_response(&issued, Err(remote_error("upstream_error", "runtime exploded")));
        let dlg = model.keys.profile_dialog.as_ref().expect("failed dialog stays open");
        assert_eq!(dlg.state, ProfileCreateDialogState::Failed("runtime exploded".into()));
        assert_eq!(dlg.failed_message(), "Profile “NewOne” 创建失败，Key 尚未提交。");
        assert_eq!(model.keys.error, None, "failure shown inside modal, not global banner");
        assert!(model.take_queued_requests().is_empty());
        assert_eq!(model.keys.wizard.profile, "NewOne");

        // Retry uses the original input; unsupported runtime switches state.
        let retry = model.profile_dialog_primary().expect("retry spec");
        assert_eq!(retry.method, "profiles.create");
        assert_eq!(retry.params, json!({"name": "NewOne"}));
        let issued = model.issue_request(retry);
        model.apply_response(
            &issued,
            Err(remote_error("profile_create_unsupported", "createProfile missing")),
        );
        assert_eq!(
            model.keys.profile_dialog.as_ref().unwrap().state,
            ProfileCreateDialogState::Unsupported
        );
        assert!(PROFILE_UNSUPPORTED_TEXT.contains("0.6.4.22"));

        // Unsupported primary action closes the dialog and refreshes the list,
        // returning to dropdown selection with input preserved.
        assert_eq!(model.profile_dialog_primary(), None);
        assert!(model.keys.profile_dialog.is_none());
        let dd = model.keys.profile_dropdown.as_ref().expect("dropdown reopened");
        assert_eq!(dd.field, ProfileField::Create);
        assert_eq!(model.keys.wizard.profile, "NewOne");
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "profiles.list");
        assert_eq!(q[0].origin, RequestOrigin::User);
        let issued = model.issue_request(q.into_iter().next().unwrap());
        model.apply_response(&issued, Ok(profile_list_value()));
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loaded);
        assert_eq!(model.keys.profile_dropdown.as_ref().unwrap().field, ProfileField::Create);

        // Old-sidecar method_not_found is treated as unsupported as well.
        model.keys.profile_dialog = Some(crate::model::keys::ProfileCreateDialog {
            field: ProfileField::Create,
            input: "Other".into(),
            action: crate::model::keys::KeySubmitAction::CreateKey,
            state: ProfileCreateDialogState::Creating,
        });
        let issued = model.issue_request(AppModel::profile_create_request("Other"));
        model.apply_response(&issued, Err(remote_error("method_not_found", "unknown method")));
        assert_eq!(
            model.keys.profile_dialog.as_ref().unwrap().state,
            ProfileCreateDialogState::Unsupported
        );
    }

    #[test]
    fn test_profile_confirm_cancel_escape_and_ambiguous_hint() {
        use crate::model::keys::{
            ProfileField, PROFILE_AMBIGUOUS_HINT,
        };
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.keys.wizard.name = "k".into();
        model.keys.wizard.profile = "NewOne".into();
        model.submit_key_create();
        assert!(model.keys.profile_dialog.is_some());
        assert!(model.handle_escape());
        assert!(model.keys.profile_dialog.is_none());
        assert_eq!(model.keys.wizard.profile, "NewOne");
        assert!(model.take_queued_requests().is_empty());

        model.submit_key_create();
        assert!(model.keys.profile_dialog.is_some());
        assert!(model.cancel_profile_create());
        assert!(model.keys.profile_dialog.is_none());
        assert_eq!(model.keys.wizard.profile, "NewOne");

        // Duplicate names exact match blocks submit and shows the hint.
        model.keys.apply_profiles_result(&json!({"profiles": [
            {"id": "P1", "name": "Same", "is_default": true},
            {"id": "P2", "name": "Same", "is_default": false}
        ]})).unwrap();
        model.keys.wizard.profile = "Same".into();
        model.submit_key_create();
        assert!(model.take_queued_requests().is_empty());
        assert!(model.keys.profile_dialog.is_none());
        let dd = model.keys.profile_dropdown.as_ref().expect("dropdown with hint");
        assert_eq!(dd.field, ProfileField::Create);
        assert_eq!(dd.hint.as_deref(), Some(PROFILE_AMBIGUOUS_HINT));
        assert!(model.keys.error.as_deref().unwrap_or("").contains(PROFILE_AMBIGUOUS_HINT));
        assert!(model.keys.select_profile(ProfileField::Create, "P2"));
        assert_eq!(model.keys.wizard.profile, "Same (P2)");
        model.submit_key_create();
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].params["profile"], "P2");
    }

    #[test]
    fn test_profile_focus_typing_hint_and_retry_ignored_while_loading() {
        use crate::model::keys::{ProfileLoadState, PROFILE_AMBIGUOUS_HINT};
        let mut model = AppModel::default();
        model.on_field_focused(TextFieldId::KeyProfile);
        assert!(model.keys.profile_dropdown.is_some());
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loading);
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "profiles.list");
        assert_eq!(q[0].origin, RequestOrigin::Background);
        model.retry_profiles_load();
        assert!(model.take_queued_requests().is_empty(), "retry ignored while loading");

        model.keys.apply_profiles_result(&json!({"profiles": [
            {"id": "P1", "name": "Same", "is_default": true},
            {"id": "P2", "name": "Same", "is_default": false}
        ]})).unwrap();
        model.keys.wizard.profile.clear();
        for ch in ["S", "a", "m", "e"] {
            assert!(model.apply_text_key(TextFieldId::KeyProfile, ch, Some(ch)));
        }
        assert_eq!(model.keys.wizard.profile, "Same");
        assert_eq!(model.keys.wizard.profile_id, None);
        let dd = model.keys.profile_dropdown.as_ref().expect("dropdown still open");
        assert_eq!(dd.hint.as_deref(), Some(PROFILE_AMBIGUOUS_HINT));

        // Focusing another field closes the dropdown; input stays.
        model.on_field_focused(TextFieldId::KeyName);
        assert!(model.keys.profile_dropdown.is_none());
        assert_eq!(model.keys.wizard.profile, "Same");
    }

    #[test]
    fn test_stale_profiles_responses_do_not_regress_state() {
        use crate::model::keys::{KeySubmitAction, ProfileLoadState};
        // Newer success followed by older failure stays Loaded.
        let mut model = AppModel::default();
        let older = model.issue_request(AppModel::profiles_request().background());
        let newer = model.issue_request(AppModel::profiles_request().background());
        model.apply_response(&newer, Ok(profile_list_value()));
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loaded);
        model.apply_response(&older, Err(remote_error("upstream_unavailable", "down")));
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loaded);
        assert_eq!(model.keys.error, None);

        // Newer failure followed by older success recovers and resumes pending submit.
        let mut recovered = AppModel::default();
        recovered.keys.wizard.name = "k".into();
        recovered.keys.wizard.profile = "Work".into();
        recovered.submit_key_create();
        let first_spec = recovered.take_queued_requests().into_iter().next().unwrap();
        let older = recovered.issue_request(first_spec);
        let newer = recovered.issue_request(AppModel::profiles_request().background());
        recovered.apply_response(&newer, Err(remote_error("upstream_unavailable", "down")));
        assert!(matches!(recovered.keys.profile_load, ProfileLoadState::Failed(_)));
        assert_eq!(recovered.keys.pending_submit, Some(KeySubmitAction::CreateKey));
        recovered.apply_response(&older, Ok(profile_list_value()));
        assert_eq!(recovered.keys.profile_load, ProfileLoadState::Loaded);
        let q = recovered.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "keys.create");
        assert_eq!(q[0].params["profile"], "Work");

        // A newer profiles.list success while profiles.create is in flight must
        // not make the create response stale or drop its continuation.
        let mut race = AppModel::default();
        seed_profiles(&mut race);
        race.keys.wizard.name = "k".into();
        race.keys.wizard.profile = "NewOne".into();
        race.submit_key_create();
        let create_spec = race.start_profile_create().expect("create spec");
        let create_issued = race.issue_request(create_spec);
        let refresh = race.issue_request(AppModel::profiles_request().background());
        race.apply_response(&refresh, Ok(profile_list_value()));
        race.apply_response(&create_issued, Ok(json!({"id": "p-new", "name": "NewOne"})));
        assert!(race.keys.profile_dialog.is_none(), "create response must still close dialog");
        assert!(race.keys.profiles.iter().any(|p| p.id == "p-new"));
        let q = race.take_queued_requests();
        assert!(q.iter().any(|s| s.method == "keys.create" && s.params["profile"] == "p-new"));
    }

    #[test]
    fn test_keys_refresh_after_profile_created_key_failure_preserves_edit_selection() {
        use crate::model::keys::{KeySubmitAction, PROFILE_CREATED_KEY_FAILED_TEXT};
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [ok_key_json("k1", "one", "Default")]})),
        );
        model.keys.select("k1");
        model.keys.edit.profile = "NewOne".into();
        model.submit_key_update();
        let create_spec = model.start_profile_create().expect("create spec");
        let issued = model.issue_request(create_spec);
        model.apply_response(&issued, Ok(json!({"id": "p-new", "name": "NewOne"})));
        let q = model.take_queued_requests();
        let update_spec = q.into_iter().find(|s| s.method == "keys.update").unwrap();
        assert_eq!(update_spec.params["profile"], "p-new");
        // The queued profiles.list refresh arrives with the new profile.
        let refresh_spec = model.issue_request(AppModel::profiles_request().background());
        model.apply_response(
            &refresh_spec,
            Ok(json!({"profiles": [
                {"id": "Default", "name": "Desk User", "is_default": true},
                {"id": "Work", "name": "Work", "is_default": false},
                {"id": "p-new", "name": "NewOne", "is_default": false}
            ]})),
        );
        let issued_update = model.issue_request(update_spec);
        model.apply_response(&issued_update, Err(remote_error("store_unavailable", "disk full")));
        assert_eq!(model.keys.error.as_deref(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert_eq!(model.keys.edit.profile, "NewOne");
        assert_eq!(model.keys.edit.profile_id.as_deref(), Some("p-new"));
        assert_eq!(
            model.keys.profile_created_flow.as_ref().map(|f| f.action.clone()),
            Some(KeySubmitAction::UpdateKey { key_id: "k1".into() })
        );

        // A later keys.list refresh must not reset the edit form to the old key profile.
        let list_spec = model.issue_request(AppModel::keys_list_request().background());
        model.apply_response(
            &list_spec,
            Ok(json!({"keys": [ok_key_json("k1", "one", "Default")]})),
        );
        assert_eq!(model.keys.edit.profile, "NewOne");
        assert_eq!(model.keys.edit.profile_id.as_deref(), Some("p-new"));
        assert_eq!(model.keys.error.as_deref(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert!(model.keys.profile_created_flow.is_some());
    }

    #[test]
    fn test_profile_create_continuation_failure_and_modal_mutation_guards() {
        use crate::model::keys::{ProfileCreateDialogState, PROFILE_CREATED_KEY_FAILED_TEXT};
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [ok_key_json("k1", "one", "Default"), ok_key_json("k2", "two", "Work")]})),
        );
        model.keys.select("k1");
        model.keys.edit.profile = "NewOne".into();
        model.submit_key_update();
        assert!(model.keys.profile_dialog.is_some());
        // While the dialog is open, selection and new submit clicks are ignored.
        model.keys.select("k2");
        assert_eq!(model.keys.edit.key_id.as_deref(), Some("k1"));
        let dialog_before = model.keys.profile_dialog.clone();
        model.submit_key_create();
        assert_eq!(model.keys.profile_dialog, dialog_before);
        assert!(model.take_queued_requests().is_empty());

        // If the Key form is invalid when profiles.create returns, the Profile
        // is still created/persisted but feedback reports Key save failure.
        let spec = model.start_profile_create().expect("spec");
        model.keys.keys.clear();
        let issued = model.issue_request(spec);
        model.apply_response(&issued, Ok(json!({"id": "p-new", "name": "NewOne"})));
        assert_eq!(model.keys.profile_dialog, None);
        assert_eq!(model.keys.error.as_deref(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert!(model.last_action_is_error);
        assert!(model.keys.profiles.iter().any(|p| p.id == "p-new"));
        let _ = ProfileCreateDialogState::Creating;
    }

    #[test]
    fn test_pending_update_aborts_if_selection_changed() {
        use crate::model::keys::{ProfileLoadState, KeySubmitAction};
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [ok_key_json("k1", "one", "Default"), ok_key_json("k2", "two", "Work")]})),
        );
        model.keys.select("k1");
        model.keys.profile_load = ProfileLoadState::Loading;
        model.keys.edit.profile = "Work".into();
        model.submit_key_update();
        assert_eq!(
            model.keys.pending_submit,
            Some(KeySubmitAction::UpdateKey { key_id: "k1".into() })
        );
        model.keys.select("k2");
        let spec = model.issue_request(AppModel::profiles_request());
        model.apply_response(&spec, Ok(profile_list_value()));
        let q = model.take_queued_requests();
        assert!(!q.iter().any(|s| matches!(s.kind, RequestKind::KeyUpdate)), "stale target key must not be updated: {q:?}");
        assert!(model.keys.pending_submit.is_none());
    }

    #[test]
    fn test_flow_cleared_when_profile_selection_changes() {
        use crate::model::keys::ProfileField;
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.keys.wizard.name = "k".into();
        model.keys.wizard.profile = "NewOne".into();
        model.submit_key_create();
        let spec = model.start_profile_create().unwrap();
        let issued = model.issue_request(spec);
        model.apply_response(&issued, Ok(json!({"id": "p-new", "name": "NewOne"})));
        assert!(model.keys.profile_created_flow.is_some());
        model.keys.wizard.profile = "Work".into();
        model.keys.on_profile_text_changed(ProfileField::Create);
        assert!(model.keys.profile_created_flow.is_none());

        let mut hidden = AppModel::default();
        seed_profiles(&mut hidden);
        hidden.keys.wizard.name = "k".into();
        hidden.keys.wizard.profile = "NewOne".into();
        hidden.submit_key_create();
        let spec = hidden.start_profile_create().unwrap();
        let issued = hidden.issue_request(spec);
        hidden.apply_response(&issued, Ok(json!({"id": "p-new", "name": "NewOne"})));
        assert!(hidden.keys.profile_created_flow.is_some());
        hidden.keys.on_wizard_hidden();
        assert!(hidden.keys.profile_created_flow.is_none());
    }

    #[test]
    fn test_profile_load_error_clears_after_successful_retry() {
        use crate::model::keys::ProfileLoadState;
        let mut model = AppModel::default();
        model.keys.set_profile_load_failed("down");
        model.keys.set_error("Profile 列表加载失败");
        model.retry_profiles_load();
        let q = model.take_queued_requests();
        assert_eq!(q.len(), 1);
        let issued = model.issue_request(q.into_iter().next().unwrap());
        model.apply_response(&issued, Ok(profile_list_value()));
        assert_eq!(model.keys.profile_load, ProfileLoadState::Loaded);
        assert_eq!(model.keys.error, None);
    }

    #[test]
    fn test_submit_from_open_dropdown_opens_confirm_once() {
        use crate::model::keys::{ProfileCreateDialogState, ProfileField};
        let mut model = AppModel::default();
        seed_profiles(&mut model);
        model.keys.wizard.name = "click-probe-key".into();
        model.keys.wizard.profile = "OpenClickNew".into();
        model.keys.on_profile_text_changed(ProfileField::Create);
        model.keys.open_profile_dropdown(ProfileField::Create);
        assert!(model.keys.profile_dropdown.is_some());
        assert!(model.take_queued_requests().is_empty());

        // One submit action (the visible Create Key click) closes the dropdown
        // and opens the confirmation instead of requiring a second click.
        model.submit_key_create();
        let dlg = model.keys.profile_dialog.as_ref().expect("confirm opens in one action");
        assert_eq!(dlg.state, ProfileCreateDialogState::Confirm);
        assert_eq!(dlg.input, "OpenClickNew");
        assert!(model.keys.profile_dropdown.is_none());
        assert!(model.take_queued_requests().is_empty());

        // With an existing Profile the same click closes the dropdown and sends.
        let mut valid = AppModel::default();
        seed_profiles(&mut valid);
        valid.keys.wizard.name = "valid-key".into();
        valid.keys.wizard.profile = "Work".into();
        valid.keys.open_profile_dropdown(ProfileField::Create);
        assert!(valid.keys.profile_dropdown.is_some());
        valid.submit_key_create();
        assert!(valid.keys.profile_dropdown.is_none());
        let q = valid.take_queued_requests();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].method, "keys.create");
        assert_eq!(q[0].params["profile"], "Work");
    }

    #[test]
    fn test_profile_created_key_failure_suppresses_duplicate_global_banner() {
        use crate::model::keys::PROFILE_CREATED_KEY_FAILED_TEXT;
        let mut model = AppModel::default();
        model.workspace = Workspace::Keys;
        seed_profiles(&mut model);
        model.keys.wizard.name = "savefail-key".into();
        model.keys.wizard.profile = "SaveFailProfile".into();
        model.keys.wizard.allowed_domains = "http://example.com".into();
        model.submit_key_create();
        let create_spec = model.start_profile_create().expect("create spec");
        let issued = model.issue_request(create_spec);
        model.apply_response(&issued, Ok(json!({"id": "p-fail", "name": "SaveFailProfile"})));
        let queued = model.take_queued_requests();
        let key_spec = queued.into_iter().find(|s| s.method == "keys.create").expect("keys.create continuation");
        let issued_key = model.issue_request(key_spec);
        model.apply_response(&issued_key, Err(remote_error("invalid_domain", "bad domain")));

        assert_eq!(model.keys.error.as_deref(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert_eq!(model.last_error.as_deref(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert_eq!(model.workspace_error(), Some(PROFILE_CREATED_KEY_FAILED_TEXT));
        assert_eq!(
            model.global_error_banner(),
            None,
            "error is already displayed inline in Keys workspace"
        );

        // Generic Keys errors use the same dedupe.
        model.apply_result(
            RequestKind::KeyCreate,
            Err(remote_error("store_unavailable", "disk full")),
        );
        assert_eq!(model.global_error_banner(), None);

        // An error with no inline counter-part still uses the global banner.
        let mut other = AppModel::default();
        other.workspace = Workspace::Overview;
        other.note_sidecar_restart_failed("boom");
        assert!(other.global_error_banner().is_some());
    }

    #[test]
    fn test_profile_empty_list_and_empty_input_validation() {
        let mut model = AppModel::default();
        model.keys.apply_profiles_result(&json!({"profiles": []})).unwrap();
        model.keys.wizard.name = "k".into();
        model.keys.wizard.profile = "  ".into();
        model.submit_key_create();
        assert!(model.take_queued_requests().is_empty());
        assert!(model.keys.profile_dialog.is_none());
        assert!(model.keys.error.as_deref().unwrap_or("").contains("Profile 不能为空"));

        model.keys.wizard.profile = "Blank".into();
        model.submit_key_create();
        let dlg = model.keys.profile_dialog.as_ref().expect("empty runtime list still offers create");
        assert_eq!(dlg.input, "Blank");
    }

    fn frp_state_json(status: &str, applied: Value) -> Value {
        json!({
            "state": {
                "status": status,
                "running": status == "running",
                "dirty": false,
                "applied": applied,
                "draft": {
                    "listen_host": "127.0.0.1", "listen_port": 7000,
                    "proxy_bind_host": "127.0.0.1", "tls_force": true,
                    "allowed_ports": "6000-6100", "http_port": 0, "https_port": 0,
                    "external_addresses": [
                        {"id": "addr_1", "label": "公网入口", "host": "frp.example.com", "port": 7000, "enabled": true}
                    ]
                },
                "token_configured": true,
                "token_masked": "••••••••••••",
                "version": "0.72.1",
                "proxies": [],
                "clients": [],
                "metrics": {"online_clients": 0, "registered_proxies": 0, "offline_proxies": 0},
                "events": []
            }
        })
    }

    #[test]
    fn test_frp_workspace_request_builders_and_field_errors() {
        let mut model = AppModel::default();
        assert_eq!(Workspace::ALL.len(), 5);
        assert_eq!(Workspace::Tunnel.label(), "内网穿透");
        assert_eq!(Workspace::Tunnel.id(), "tunnel");
        let initial = model.initial_refresh_requests();
        assert!(initial.iter().any(|s| s.method == "frp.get"));
        let ev = Event { v: IPC_VERSION, event: "frp.updated".into(), seq: 9, data: Some(json!({"action": "apply"})) };
        let specs = model.background_specs_for_event(&ev);
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].method, "frp.get");
        assert_eq!(specs[0].origin, RequestOrigin::Background);

        // Local validation localizes fields before any IPC request.
        model.frp.form.listen_host = "0.0.0.0".into();
        let err = model.frp_save_draft_request().expect_err("wildcard rejected");
        assert_eq!(err.field, "listen_host");
        model.workspace = Workspace::Tunnel;
        model.record_local_failure_field(Workspace::Tunnel, Some(err.field.clone()), err.message.clone());
        assert_eq!(model.frp.error_field.as_deref(), Some("listen_host"));
        assert!(model.workspace_error().unwrap().contains("通配"));
        assert!(model.global_error_banner().is_none(), "inline error not duplicated");

        // Restore valid form, add external address and build draft/apply specs.
        model.frp.form.listen_host = "127.0.0.1".into();
        model.frp.form.listen_port = "7000".into();
        model.frp.form.proxy_bind_host = "127.0.0.1".into();
        model.frp.form.allowed_ports = "6000-6100".into();
        model.frp.add_address();
        model.frp.form.external_addresses[0].host = "frp.example.com".into();
        model.frp.form.external_addresses[0].port = "7000".into();
        model.frp.form.external_addresses[0].label = "公网".into();
        let draft = model.frp_save_draft_request().expect("draft spec");
        assert_eq!(draft.method, "frp.save_draft");
        assert_eq!(draft.params["external_addresses"][0]["host"], "frp.example.com");

        // Apply requires a generated token.
        let err = model.frp_apply_request(true).expect_err("token required");
        assert_eq!(err.field, "token");

        // Simulate generated token + state response, then build apply request.
        let state = frp_state_json("stopped", json!(null));
        model.frp.apply_state_value(&state, true).expect("state");
        model.frp.apply_generate_token_result(&json!({"state": state["state"], "token": "egofrp_secret_once"})).expect("token");
        assert_eq!(model.frp.one_time_token.as_deref(), Some("egofrp_secret_once"));
        assert!(model.frp.token_configured);
        model.frp.on_form_edited();
        let apply = model.frp_apply_request(true).expect("apply spec");
        assert_eq!(apply.method, "frp.apply");
        assert_eq!(apply.params["start"], true);
        assert_eq!(apply.params["external_addresses"][0]["port"], 7000);

        // Apply error carries field localization and keeps the draft/form.
        let req = model.issue_request(apply);
        model.apply_response(
            &req,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: Some("listen_port".into()),
                code: "frp_port_conflict".into(),
                message: "监听端口冲突".into(),
            })),
        );
        assert_eq!(model.frp.error_field.as_deref(), Some("listen_port"));
        assert!(model.frp.error.as_deref().unwrap().contains("端口冲突"));
        assert_eq!(model.frp.form.listen_port, "7000");
        assert!(model.frp.form_dirty);

        // Background state refresh updates status/metrics without clobbering
        // the unsaved local form draft.
        let failed = frp_state_json("failed", json!({
            "listen_host": "127.0.0.1", "listen_port": 7000, "proxy_bind_host": "127.0.0.1",
            "token_configured": true, "tls_force": true, "allowed_ports": "6000-6100",
            "http_port": 0, "https_port": 0, "external_addresses": []
        }));
        let bg = model.issue_request(AppModel::frp_get_request().background());
        model.frp.form.listen_port = "7001".into();
        model.frp.on_form_edited();
        model.apply_response(&bg, Ok(failed));
        assert_eq!(model.frp.status_label(), "启动失败");
        assert_eq!(model.frp.form.listen_port, "7001");
        assert!(model.frp.form_dirty);

        // Successful apply syncs the form from the server draft and emits
        // normal success feedback.
        let ok = frp_state_json("running", json!({
            "listen_host": "127.0.0.1", "listen_port": 7000, "proxy_bind_host": "127.0.0.1",
            "token_configured": true, "tls_force": true, "allowed_ports": "6000-6100",
            "http_port": 0, "https_port": 0, "external_addresses": [
                {"id": "addr_1", "label": "公网入口", "host": "frp.example.com", "port": 7000, "enabled": true}
            ]
        }));
        let apply2 = model.issue_request(model.frp_apply_request(true).expect("apply2"));
        model.apply_response(&apply2, Ok(ok));
        assert_eq!(model.frp.status_label(), "运行中");
        assert!(!model.frp.form_dirty);
        assert_eq!(model.frp.form.external_addresses.len(), 1);
        assert!(model.last_action.as_deref().unwrap().contains("已校验并应用配置"));
        assert!(model.frp.error.is_none());

        // Late background refresh cannot clear one-time token side effect.
        let token_req = model.issue_request(AppModel::frp_generate_token_request());
        let bg2 = model.issue_request(AppModel::frp_get_request().background());
        model.apply_response(&bg2, Ok(frp_state_json("running", json!(null))));
        model.apply_response(&token_req, Ok(json!({"state": frp_state_json("running", json!(null))["state"], "token": "egofrp_late_secret"})));
        assert_eq!(model.frp.one_time_token.as_deref(), Some("egofrp_late_secret"));
        assert!(model.last_action.as_deref().unwrap().contains("接入令牌"));
    }

    #[test]
    fn test_frp_error_hides_internal_code_and_keeps_field_and_reason() {
        let mut model = AppModel::default();
        model.workspace = Workspace::Tunnel;
        let reason = "frps 启动失败：listen tcp 127.0.0.1:7000: bind: address already in use";
        let message = format!(
            "应用配置并重启 frps 失败：{reason}；已保留草稿，可恢复上次可用配置并启动"
        );
        model.apply_result(
            RequestKind::FrpApply { start: true },
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: Some("listen_port".into()),
                code: "frp_apply_failed".into(),
                message: message.clone(),
            })),
        );
        assert_eq!(model.frp.error_field.as_deref(), Some("listen_port"));
        assert_eq!(model.frp.error.as_deref(), Some(message.as_str()));
        assert!(!model.frp.error.as_deref().unwrap().contains("frp_apply_failed"));
        assert_eq!(model.last_error.as_deref(), Some(message.as_str()));
        assert!(!model.last_action.as_deref().unwrap().contains("frp_apply_failed"));
        assert!(model.last_action.as_deref().unwrap().contains(reason));
        let body = &model.notifications.items[0].body;
        assert!(!body.contains("frp_apply_failed"), "notification: {body}");
        assert!(body.contains(message.as_str()), "notification: {body}");

        // The subsequent state snapshot carries the same cause; the workspace
        // folds it into the single inline banner rather than repeating it.
        model.frp.state_last_error = reason.into();
        assert_eq!(model.frp.display_error().as_deref(), Some(message.as_str()));

        // Non-FRP workspaces keep their existing code-prefixed diagnostics.
        model.apply_result(
            RequestKind::SettingsUpdate,
            Err(SidecarError::Remote(crate::ipc::IpcError {
                field: None,
                code: "listen_failed".into(),
                message: "端口被占用".into(),
            })),
        );
        assert!(model.settings.error.as_deref().unwrap().contains("listen_failed"));
    }

}
