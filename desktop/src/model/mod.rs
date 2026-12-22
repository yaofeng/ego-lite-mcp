//! Platform-independent state models for the GPUI management workspaces.

pub mod app;
pub mod audit;
pub mod fixture;
pub mod frp;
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
    PageApplyMode, ScreenshotError, ScreenshotPreview,
};
pub use frp::{
    AddressForm, ExternalAddress, FRP_DEFAULT_LISTEN_HOST, FRP_DEFAULT_LISTEN_PORT,
    FRP_MAX_LABEL_LEN, FrpAddressField, FrpClientView, FrpConfirm, FrpEventView, FrpForm,
    FrpFormError, FrpMetricsView, FrpProxyView, FrpPublicConfig, FrpState, FrpTabs,
    client_is_history, client_state_label, client_state_tone, format_unix_hms, frp_status_label,
    frp_status_tone, proxy_is_history, proxy_protocol_label, proxy_state_label, proxy_state_tone,
};
pub use keys::{
    ADVANCED_CAPS, AdvancedCap, AdvancedCapInfo, AdvancedCaps, KeyEditState, KeyRecord, KeySubmitAction,
    KeyWizard, KeysState, OneTimeSecret, ProfileCreateDialog, ProfileCreateDialogState,
    ProfileCreatedFlow, ProfileDropdownState, ProfileField, ProfileInfo, ProfileLoadState,
    ProfileMatch, ProfileOption, PROFILE_AMBIGUOUS_HINT, PROFILE_CREATED_KEY_FAILED_TEXT,
    PROFILE_DIALOG_CONFIRM_HINT, PROFILE_DIALOG_TITLE_CREATE, PROFILE_DIALOG_TITLE_FAILED,
    PROFILE_EMPTY_TEXT, PROFILE_LOAD_FAILED_TEXT, PROFILE_LOADING_TEXT, PROFILE_NO_MATCH_TEXT,
    PROFILE_UNSUPPORTED_TEXT,
};
pub use overview::{
    ApprovalCardView, BrowserCheckView, ClientCount, FrpCardAction, FrpCardView, OverviewMetrics,
    SessionRowView, StatusTone, approval_cards, browser_check_view, client_counts,
    compute_metrics_from_stats, format_local_hms, frp_card_view, frp_current_connections,
    frp_stale_time, local_day_bounds_ms, local_utc_offset_seconds, mcp_stale_time,
    mcp_status_view, metrics as overview_metrics, recent_rows, session_display_title,
    session_rows, short_token, url_host,
};
pub use sessions::{
    ApprovalDialog, ApprovalDialogView, ApprovalRecord, SessionDetailTab, SessionRecord,
    SessionsState, WAITING_DETAIL_NOTICE, WAITING_HIGHLIGHT_LABEL, parse_rfc3339_utc,
};
pub use settings::{
    FieldChange, LISTEN_HOST_CUSTOM_LABEL, LISTEN_HOST_PRESETS, ListenHostSelection,
    NETWORK_MODES, NetworkModeSummary, NetworkRisk, RiskLevel, Settings, SettingsForm,
    SettingsState, UrlPreview, is_listen_host_preset, network_mode_risk, network_mode_summary,
};
