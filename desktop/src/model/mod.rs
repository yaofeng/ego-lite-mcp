//! Platform-independent state models for the GPUI management workspaces.

pub mod app;
pub mod audit;
pub mod fixture;
pub mod keys;
pub mod overview;
pub mod sessions;
pub mod settings;

pub use app::{
    ActionId, AppModel, DoctorReport, EventEntry, EventLog, OverviewState, RequestKind,
    RequestOrigin, RequestSpec, StatusInfo, TextFieldId, Workspace,
};
pub use audit::{
    AuditFilter, AuditFilterForm, AuditPageState, AuditRecord, AuditState, AuditStats,
    PageApplyMode, ScreenshotPreview,
};
pub use keys::{
    ADVANCED_CAPS, AdvancedCap, AdvancedCapInfo, AdvancedCaps, KeyEditState, KeyRecord, KeyWizard,
    KeysState, OneTimeSecret, ProfileInfo,
};
pub use overview::{
    ApprovalCardView, ClientCount, OverviewMetrics, SessionRowView, StatusTone,
    approval_cards, client_counts, compute_metrics_from_stats, format_local_hms,
    local_day_bounds_ms, local_utc_offset_seconds, metrics as overview_metrics,
    recent_rows, session_display_title, session_rows, short_token, url_host,
};
pub use sessions::{
    ApprovalDialog, ApprovalDialogView, ApprovalRecord, SessionDetailTab, SessionRecord,
    SessionsState, WAITING_DETAIL_NOTICE, WAITING_HIGHLIGHT_LABEL, parse_rfc3339_utc,
};
pub use settings::{
    FieldChange, NETWORK_MODES, NetworkModeSummary, NetworkRisk, RiskLevel, Settings,
    SettingsForm, SettingsState, UrlPreview, network_mode_risk, network_mode_summary,
};
