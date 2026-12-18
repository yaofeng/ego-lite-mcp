//! Platform-independent state models for the GPUI management workspaces.

pub mod app;
pub mod audit;
pub mod keys;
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
pub use sessions::{
    ApprovalDialog, ApprovalRecord, SessionRecord, SessionsState, WAITING_DETAIL_NOTICE,
    WAITING_HIGHLIGHT_LABEL, parse_rfc3339_utc,
};
pub use settings::{
    NETWORK_MODES, NetworkRisk, RiskLevel, Settings, SettingsForm, SettingsState,
    network_mode_risk,
};
