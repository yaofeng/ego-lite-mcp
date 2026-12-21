//! Deterministic UI fixture loader for paired light/dark screenshots and
//! theme-switch state-retention tests (Task 7).
//!
//! The fixture is pure JSON applied through the same model appliers the real
//! sidecar responses use; it never spawns a sidecar or touches user data.

use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use super::app::AppModel;
use super::sessions::SessionDetailTab;
use super::{AdvancedCaps, TextFieldId, Workspace};

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FixtureDrafts {
    pub selected_key_id: Option<String>,
    pub key_wizard_show: bool,
    pub key_wizard_name: Option<String>,
    pub key_wizard_profile: Option<String>,
    pub key_wizard_domains: Option<String>,
    pub key_wizard_advanced: Option<AdvancedCaps>,
    pub key_wizard_ack: Option<bool>,
    pub key_edit_profile: Option<String>,
    pub key_edit_domains: Option<String>,
    pub key_edit_advanced_ack: Option<bool>,
    pub settings_network_mode: Option<String>,
    pub settings_listen_host: Option<String>,
    pub settings_listen_port: Option<String>,
    pub settings_external_url: Option<String>,
    pub settings_retention: Option<String>,
    pub settings_upload_roots: Option<String>,
    pub settings_download_root: Option<String>,
    pub settings_dev_allow_plaintext_remote: Option<bool>,
    pub audit_tool: Option<String>,
    pub audit_key_id: Option<String>,
    pub audit_session_id: Option<String>,
    pub audit_status: Option<String>,
    pub audit_decision: Option<String>,
    pub audit_selected_id: Option<String>,
    pub selected_session_id: Option<String>,
    pub detail_tab: Option<String>,
    pub dialog_approval_id: Option<String>,
    pub focused_field: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FixtureNotification {
    pub level: String,
    pub source: String,
    pub body: String,
    pub sticky: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UiFixture {
    #[serde(default)]
    pub name: String,
    pub now_unix: i64,
    #[serde(default)]
    pub utc_offset_seconds: i64,
    pub status: Value,
    pub doctor: Value,
    pub keys: Value,
    pub profiles: Value,
    pub sessions: Value,
    pub approvals: Value,
    pub audit_page: Value,
    pub audit_stats: Value,
    pub today_stats: Value,
    pub yesterday_stats: Value,
    pub recent: Value,
    pub settings: Value,
    #[serde(default)]
    pub drafts: FixtureDrafts,
    /// Optional embedded-frps state (the same JSON shape as `frp.get`), plus
    /// optional UI-only `one_time_token`, `error`, `error_field` and
    /// `active_tab` keys for layout acceptance fixtures.
    #[serde(default)]
    pub frp: Option<Value>,
    /// Optional pre-seeded notification items for toast layout fixtures.
    #[serde(default)]
    pub notifications: Vec<FixtureNotification>,
    /// Leave the audit page/stats unloaded so acceptance can render and test
    /// the pre-first-fetch loading state of the History workspace.
    #[serde(default)]
    pub audit_loading: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureScreen {
    Overview,
    Keys,
    Settings,
    History,
    SessionDetail,
    ApprovalDialog,
}

impl FixtureScreen {
    pub const ALL: [FixtureScreen; 6] = [
        FixtureScreen::Overview,
        FixtureScreen::Keys,
        FixtureScreen::Settings,
        FixtureScreen::History,
        FixtureScreen::SessionDetail,
        FixtureScreen::ApprovalDialog,
    ];

    pub fn id(&self) -> &'static str {
        match self {
            FixtureScreen::Overview => "overview",
            FixtureScreen::Keys => "keys",
            FixtureScreen::Settings => "settings",
            FixtureScreen::History => "history",
            FixtureScreen::SessionDetail => "session-detail",
            FixtureScreen::ApprovalDialog => "approval-dialog",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "overview" => Some(FixtureScreen::Overview),
            "keys" => Some(FixtureScreen::Keys),
            "settings" => Some(FixtureScreen::Settings),
            "history" => Some(FixtureScreen::History),
            "session-detail" | "session_detail" | "detail" => Some(FixtureScreen::SessionDetail),
            "approval-dialog" | "approval_dialog" | "approval" => Some(FixtureScreen::ApprovalDialog),
            _ => None,
        }
    }

    pub fn workspace(&self) -> Workspace {
        match self {
            FixtureScreen::Overview => Workspace::Overview,
            FixtureScreen::Keys => Workspace::Keys,
            FixtureScreen::Settings => Workspace::Settings,
            FixtureScreen::History | FixtureScreen::SessionDetail | FixtureScreen::ApprovalDialog => {
                Workspace::History
            }
        }
    }
}

pub fn parse_text_field(key: &str) -> Option<TextFieldId> {
    Some(match key.trim() {
        "key-name" => TextFieldId::KeyName,
        "key-profile" => TextFieldId::KeyProfile,
        "key-domains" => TextFieldId::KeyDomains,
        "key-edit-profile" => TextFieldId::KeyEditProfile,
        "key-edit-domains" => TextFieldId::KeyEditDomains,
        "settings-host" => TextFieldId::SettingsHost,
        "settings-port" => TextFieldId::SettingsPort,
        "settings-external-url" => TextFieldId::SettingsExternalUrl,
        "settings-retention" => TextFieldId::SettingsRetention,
        "settings-upload-roots" => TextFieldId::SettingsUploadRoots,
        "settings-download-root" => TextFieldId::SettingsDownloadRoot,
        "settings-max-upload" => TextFieldId::SettingsMaxUpload,
        "settings-max-download-file" => TextFieldId::SettingsMaxDownloadFile,
        "settings-max-download-session" => TextFieldId::SettingsMaxDownloadSession,
        "settings-allowed-hosts" => TextFieldId::SettingsAllowedHosts,
        "settings-allowed-origins" => TextFieldId::SettingsAllowedOrigins,
        "audit-tool" => TextFieldId::AuditTool,
        "audit-key-id" => TextFieldId::AuditKeyId,
        "audit-session-id" => TextFieldId::AuditSessionId,
        "frp-listen-host" => TextFieldId::FrpListenHost,
        "frp-listen-port" => TextFieldId::FrpListenPort,
        "frp-proxy-bind-host" => TextFieldId::FrpProxyBindHost,
        "frp-allowed-ports" => TextFieldId::FrpAllowedPorts,
        "frp-http-port" => TextFieldId::FrpHttpPort,
        "frp-https-port" => TextFieldId::FrpHttpsPort,
        _ => return None,
    })
}

impl UiFixture {
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read fixture: {e}"))?;
        serde_json::from_str(&raw).map_err(|e| format!("parse fixture: {e}"))
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        serde_json::from_str(raw).map_err(|e| format!("parse fixture: {e}"))
    }

    /// Apply the fixture through the normal model response appliers and
    /// return a model configured for the requested screen.
    pub fn build_model(&self, screen: FixtureScreen) -> AppModel {
        let mut model = AppModel::new("托盘：已创建（显示窗口 / 退出）");
        model.clock_unix_override = Some(self.now_unix);
        model.utc_offset_override = Some(self.utc_offset_seconds);
        model.sidecar_running = true;
        model.initial_loaded = true;
        model.sidecar_line = "sidecar: 运行中".into();
        let _ = model.overview.apply_status_value(&self.status);
        model.status_line = model.overview.summary_line.clone();
        let _ = model.overview.apply_doctor_value(&self.doctor);
        let _ = model.keys.apply_profiles_result(&self.profiles);
        let _ = model.keys.apply_list_result(&self.keys);
        let _ = model.keys.apply_list_result(&self.keys);
        let _ = model.sessions.apply_sessions_list(&self.sessions);
        let _ = model.sessions.apply_approvals_list(&self.approvals);
        if !self.audit_loading {
            let _ = model.audit.apply_page_result(&self.audit_page, super::audit::PageApplyMode::First);
            model.audit.mark_refreshed(self.now_unix.saturating_mul(1000));
            let _ = model.audit.apply_stats_result(&self.audit_stats);
        }
        let _ = model.settings.apply_get_result(&self.settings);
        let _ = model.overview.apply_today_stats(&self.today_stats);
        let _ = model.overview.apply_yesterday_stats(&self.yesterday_stats);
        let _ = model.overview.apply_recent(&self.recent);
        if let Some(frp) = &self.frp {
            let _ = model.frp.apply_state_value(frp, true);
            model.overview.frp_last_success_unix = Some(self.now_unix);
            model.overview.frp_refresh_failed = false;
            if let Some(token) = frp
                .get("one_time_token")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
            {
                model.frp.one_time_token = Some(token.to_string());
            }
            if let Some(err) = frp.get("error").and_then(Value::as_str) {
                model.frp.set_error_with_field(
                    frp.get("error_field")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    err,
                );
            } else if let Some(field) = frp.get("error_field").and_then(Value::as_str) {
                model.frp.error_field = Some(field.to_string());
            }
            if let Some(tab) = frp.get("active_tab").and_then(Value::as_str) {
                model.frp.active_tab = match tab {
                    "clients" => super::FrpTabs::Clients,
                    "services" => super::FrpTabs::Services,
                    _ => super::FrpTabs::Config,
                };
            }
        }
        model.overview.status_last_success_unix = Some(self.now_unix);
        model.overview.doctor_checked_unix = Some(self.now_unix);
        model.overview.mcp_stale = false;
        let now_ms = model.now_unix_ms();
        for item in &self.notifications {
            if let Some(level) = crate::notifications::NotificationLevel::parse(&item.level) {
                if item.sticky {
                    model
                        .notifications
                        .push_sticky(level, &item.source, &item.body, now_ms);
                } else {
                    model
                        .notifications
                        .push(level, &item.source, &item.body, now_ms);
                }
            }
        }

        // Seed non-default drafts so theme switches can prove they preserve
        // unsaved inputs, filters, selections and counts.
        let d = &self.drafts;
        if let Some(id) = &d.selected_key_id {
            model.keys.select(id);
        }
        model.keys.show_wizard = d.key_wizard_show;
        if let Some(v) = &d.key_wizard_name {
            model.keys.wizard.name = v.clone();
        }
        if let Some(v) = &d.key_wizard_profile {
            model.keys.wizard.profile = v.clone();
        }
        if let Some(v) = &d.key_wizard_domains {
            model.keys.wizard.allowed_domains = v.clone();
        }
        if let Some(v) = d.key_wizard_advanced {
            model.keys.wizard.advanced = v;
        }
        if let Some(v) = d.key_wizard_ack {
            model.keys.wizard.advanced_ack = v;
        }
        if let Some(v) = &d.key_edit_profile {
            model.keys.edit.profile = v.clone();
        }
        if let Some(v) = &d.key_edit_domains {
            model.keys.edit.allowed_domains = v.clone();
        }
        if let Some(v) = d.key_edit_advanced_ack {
            model.keys.edit.advanced_ack = v;
        }
        if let Some(v) = &d.settings_network_mode {
            model.settings.form.network_mode = v.clone();
        }
        if let Some(v) = &d.settings_listen_host {
            model.settings.form.listen_host = v.clone();
            model.settings.form.sync_listen_host_selection();
        }
        if let Some(v) = &d.settings_listen_port {
            model.settings.form.listen_port = v.clone();
        }
        if let Some(v) = &d.settings_external_url {
            model.settings.form.external_url = v.clone();
        }
        if let Some(v) = &d.settings_retention {
            model.settings.form.retention_days = v.clone();
        }
        if let Some(v) = &d.settings_upload_roots {
            model.settings.form.upload_roots = v.clone();
        }
        if let Some(v) = &d.settings_download_root {
            model.settings.form.download_root = v.clone();
        }
        if let Some(v) = d.settings_dev_allow_plaintext_remote {
            model.settings.form.dev_allow_plaintext_remote = v;
        }
        if let Some(v) = &d.audit_tool {
            model.audit.filter_form.tool = v.clone();
        }
        if let Some(v) = &d.audit_key_id {
            model.audit.filter_form.key_id = v.clone();
        }
        if let Some(v) = &d.audit_session_id {
            model.audit.filter_form.session_id = v.clone();
        }
        if let Some(v) = &d.audit_status {
            model.audit.filter_form.statuses = v
                .split(',')
                .map(|part| part.trim().to_string())
                .filter(|part| !part.is_empty())
                .collect();
        }
        if let Some(v) = &d.audit_decision {
            model.audit.filter_form.decisions = v
                .split(',')
                .map(|part| part.trim().to_string())
                .filter(|part| !part.is_empty())
                .collect();
        }
        if let Some(id) = &d.audit_selected_id {
            if !self.audit_loading {
                model.audit.select(id);
            }
        }

        // Session detail selection: only the detail/approval screens open the
        // sub-page; other screens keep the selection without detail_open.
        let detail_screen = matches!(
            screen,
            FixtureScreen::SessionDetail | FixtureScreen::ApprovalDialog
        );
        if let Some(sid) = d
            .selected_session_id
            .clone()
            .or_else(|| first_session_id(&self.sessions))
        {
            model.sessions.selected_session = model
                .sessions
                .sessions
                .iter()
                .find(|s| s.id == sid)
                .cloned();
            if detail_screen {
                model.sessions.begin_detail(&sid);
            } else {
                model.sessions.selected_session_id = Some(sid.clone());
                model.sessions.detail_open = false;
            }
            let rows = self
                .audit_page
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut session_rows = Vec::new();
            for item in rows {
                let item_sid = item.get("browser_session_id").and_then(Value::as_str).unwrap_or("");
                if detail_screen && item_sid == sid {
                    if let Ok(rec) = serde_json::from_value::<super::AuditRecord>(item) {
                        session_rows.push(rec);
                    }
                }
            }
            if detail_screen && !session_rows.is_empty() {
                model.sessions.audit_rows = session_rows;
                model.sessions.audit_total = Some(model.sessions.audit_rows.len());
            } else if detail_screen {
                if let Some(total) = self.audit_page.get("total").and_then(Value::as_u64) {
                    model.sessions.audit_total = Some(total as usize);
                }
            }
            if detail_screen {
                if let Some(tab) = &d.detail_tab {
                    let tab = match tab.as_str() {
                        "tools" => SessionDetailTab::Tools,
                        "pages" => SessionDetailTab::Pages,
                        "audit" => SessionDetailTab::Audit,
                        _ => SessionDetailTab::Timeline,
                    };
                    model.sessions.set_detail_tab(tab);
                }
            }
        }

        // The approval modal is only open on its dedicated screen; other
        // screens keep the same pending approvals in their lists/cards.
        if screen == FixtureScreen::ApprovalDialog {
            let aid = d
                .dialog_approval_id
                .clone()
                .or_else(|| first_pending_approval_id(&self.approvals));
            if let Some(aid) = aid {
                let _ = model.sessions.open_approval_dialog(&aid, self.now_unix);
            }
        } else if screen == FixtureScreen::Overview || screen == FixtureScreen::History {
            // Keep fixture deterministic even if the model is reused later.
        }

        model.select_workspace(screen.workspace());
        model
    }
}

fn first_session_id(sessions: &Value) -> Option<String> {
    sessions
        .get("sessions")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|s| s.get("id"))
        .and_then(Value::as_str)
        .map(|s| s.to_string())
}

fn first_pending_approval_id(approvals: &Value) -> Option<String> {
    approvals
        .get("approvals")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .find(|x| x.get("status").and_then(Value::as_str) == Some("awaiting_user_approval"))
        })
        .and_then(|s| s.get("id"))
        .and_then(Value::as_str)
        .map(|s| s.to_string())
}

/// Convenience constructor used by tests to validate a fixture round-trip.
pub fn empty_fixture_json() -> Value {
    json!({})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::overview;
    use crate::theme::{SystemAppearance, ThemeMode, ThemePreference, ThemeState};

    const FIXTURE_JSON: &str = include_str!("../../testdata/ui_fixture.json");

    fn fixture() -> UiFixture {
        UiFixture::from_json(FIXTURE_JSON).expect("fixture parses")
    }

    #[test]
    fn fixture_parses_to_expected_overview_and_detail_state() {
        let f = fixture();
        assert_eq!(f.now_unix, 1_797_606_000);
        let model = f.build_model(FixtureScreen::Overview);
        assert_eq!(model.workspace, Workspace::Overview);
        let m = overview::metrics(&model);
        assert_eq!(m.active_sessions, 3);
        assert_eq!(m.pending_approvals, 2);
        assert_eq!(m.today_calls, 128);
        assert_eq!(m.success_rate, Some(98.4));
        assert_eq!(m.avg_ms, Some(246.0));
        assert_eq!(m.delta_pct, Some(-12));
        let cards = overview::approval_cards(&model, f.now_unix);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].remaining_seconds, 98);
        assert_eq!(cards[0].title, "整理 Q4 产品更新");
        assert_eq!(cards[0].subtitle, "Claude Code · 工作");
        let rows = overview::session_rows(&model, f.utc_offset_seconds);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].title, "整理 Q4 产品更新");
        assert_eq!(rows[0].last_active, "22:32:18");
        let clients = overview::client_counts(&model);
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[0].sessions, 2);
        assert_eq!(overview::recent_rows(&model, 5).len(), 5);

        // Non-detail screens keep the selection but do not open the sub-page.
        for screen in [FixtureScreen::Overview, FixtureScreen::History, FixtureScreen::Keys, FixtureScreen::Settings] {
            let m = f.build_model(screen);
            assert!(!m.sessions.detail_open, "{} must not open detail", screen.id());
            assert!(m.sessions.dialog.is_none(), "{} must not open dialog", screen.id());
            assert_eq!(m.workspace, screen.workspace());
        }
        let hist = f.build_model(FixtureScreen::History);
        assert_eq!(hist.sessions.selected_session_id.as_deref(), Some("sess_8043670578c7c15"));
        assert_eq!(hist.audit.selected_id.as_deref(), Some("req_navigate_01"));

        // audit_loading leaves audit data at the pre-first-fetch state.
        let mut loading_json: Value =
            serde_json::from_str(FIXTURE_JSON).expect("fixture JSON");
        loading_json["audit_loading"] = json!(true);
        let loading = UiFixture::from_json(&loading_json.to_string())
            .expect("loading fixture parses")
            .build_model(FixtureScreen::History);
        assert_eq!(loading.audit.last_refreshed_ms, 0);
        assert!(!loading.audit.page.has_loaded);
        assert!(loading.audit.stats.is_none());
        assert_eq!(loading.audit.selected_id, None);
        assert_eq!(loading.audit.last_updated_label(f.utc_offset_seconds), "加载中…");

        // Session detail model.
        let detail = f.build_model(FixtureScreen::SessionDetail);
        assert!(detail.sessions.detail_open);
        assert_eq!(
            detail.sessions.selected_session_id.as_deref(),
            Some("sess_8043670578c7c15")
        );
        assert_eq!(detail.session_detail_title(), "整理 Q4 产品更新");
        assert!(detail.sessions.audit_total.unwrap_or(0) >= 4);
        assert_eq!(detail.sessions.detail_tab, SessionDetailTab::Timeline);

        // Approval dialog model.
        let dialog_model = f.build_model(FixtureScreen::ApprovalDialog);
        let dialog = dialog_model.sessions.dialog.as_ref().expect("dialog open");
        assert_eq!(dialog.approval_id, "appr_q4_resume");
        assert_eq!(dialog.remaining_seconds, 98);
        assert!(!dialog.expired);
        assert!(dialog_model.sessions.detail_open);
        let view = dialog_model.approval_dialog_view().expect("dialog view");
        assert_eq!(view.key_display, "Claude Code · key_···9c2e");
        assert_eq!(view.session_id, "sess_8043670578c7c15");
        assert_eq!(view.profile, "工作");
        assert_eq!(view.current_page, "intranet.example.com");
        assert_eq!(view.space_name, "egomcp-sess_8043670578c7c15");
        assert!(view.reason.contains("登录已完成"));
        assert_eq!(view.remaining_seconds, 98);
        assert!(!view.expired);
    }

    #[test]
    fn light_and_dark_models_are_identical_except_theme() {
        let f = fixture();
        let mut light_state = ThemeState::new(ThemePreference::Light, SystemAppearance::Light);
        let mut dark_state = ThemeState::new(ThemePreference::Dark, SystemAppearance::Dark);
        assert_eq!(light_state.mode(), ThemeMode::Light);
        assert_eq!(dark_state.mode(), ThemeMode::Dark);
        for screen in FixtureScreen::ALL {
            let a = f.build_model(screen);
            let b = f.build_model(screen);
            assert_eq!(a, b, "screen {} model must be deterministic", screen.id());
            // Theme state changes never touch the model.
            let before = a.clone();
            light_state.set_preference(ThemePreference::System, SystemAppearance::Dark);
            dark_state.set_preference(ThemePreference::Light, SystemAppearance::Light);
            assert_eq!(a, before);
        }
        assert_eq!(light_state.theme.mode, ThemeMode::Dark);
        assert_eq!(dark_state.theme.mode, ThemeMode::Light);
    }

    #[test]
    fn stress_fixture_keeps_long_chinese_long_url_and_drafts() {
        let raw = include_str!("../../testdata/ui_fixture_stress.json");
        let f = UiFixture::from_json(raw).expect("stress fixture parses");
        assert!(f.sessions["sessions"][0]["title"].as_str().unwrap().chars().count() > 30);
        assert!(f.settings["url"].as_str().unwrap().len() > 60);
        assert!(f.keys["keys"][0]["name"].as_str().unwrap().chars().count() > 15);
        let model = f.build_model(FixtureScreen::ApprovalDialog);
        let long_url = f.settings["url"].as_str().unwrap();
        assert_eq!(model.current_url(), long_url);
        let long_title = f.sessions["sessions"][0]["title"].as_str().unwrap();
        assert_eq!(model.session_detail_title(), long_title);
        let dialog = model.sessions.dialog.as_ref().expect("dialog open");
        assert_eq!(dialog.approval_id, "appr_q4_resume");
        assert_eq!(dialog.remaining_seconds, 98);
        let view = model.approval_dialog_view().expect("dialog view");
        assert!(view.reason.chars().count() > 40);
        // Copy always uses the complete address even when the UI truncates it.
        let mut m2 = model.clone();
        assert_eq!(m2.copy_connection_url().as_deref(), Some(long_url));
        assert!(m2.clipboard_notice.as_deref().unwrap_or("").contains(long_url));
        // The stress drafts are still present for theme-switch retention.
        assert_eq!(model.keys.wizard.name, f.drafts.key_wizard_name.clone().unwrap());
        assert!(!model.keys.show_wizard);
        assert_eq!(model.settings.form.listen_port, "38999");
    }

    #[test]
    fn fixture_seeds_frp_state_error_token_and_notifications() {
        let mut value: serde_json::Value = serde_json::from_str(FIXTURE_JSON).unwrap();
        value["frp"] = serde_json::json!({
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
            "token_masked": "egofrp_••••••••",
            "version": "0.72.1",
            "last_error": "listen tcp 127.0.0.1:7000: bind: address already in use",
            "metrics": {"online_clients": 2, "registered_proxies": 3, "offline_proxies": 1},
            "one_time_token": "egofrp_fixture_token",
            "error": "应用配置并重启 frps 失败：listen tcp 127.0.0.1:7000: bind: address already in use；已保留草稿",
            "error_field": "listen_port",
            "active_tab": "config"
        });
        value["notifications"] = serde_json::json!([
            {"level": "error", "source": "内网穿透", "body": "操作失败：长错误提示"},
            {"level": "warning", "source": "监听与权限", "body": "第二条通知"},
            {"level": "success", "source": "API Key", "body": "第三条通知"}
        ]);
        let f = UiFixture::from_json(&value.to_string()).unwrap();
        let model = f.build_model(FixtureScreen::Overview);
        assert!(model.frp.loaded);
        assert!(model.frp.running);
        assert_eq!(model.frp.active_tab, super::super::FrpTabs::Config);
        assert_eq!(model.frp.one_time_token.as_deref(), Some("egofrp_fixture_token"));
        assert_eq!(model.frp.error_field.as_deref(), Some("listen_port"));
        let banner = model.frp.display_error().unwrap();
        assert!(banner.contains("address already in use"));
        assert!(!banner.contains("frp_apply_failed"));
        assert_eq!(model.frp.metrics.online_clients, 2);
        assert_eq!(model.notifications.items.len(), 3);
        assert_eq!(model.notifications.toasts(model.now_unix_ms()).len(), 3);
    }

}
