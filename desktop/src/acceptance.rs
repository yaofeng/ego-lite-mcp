//! Offscreen GPUI visual acceptance driver (Task 7 / client-smoke).
//!
//! Derived from the portable T25 driver (`egomcp-offscreen-gpui-driver-555ebab`)
//! and extended for the theme rework:
//!   * `--fixture <path> [--screen overview|keys|settings|history|session-detail|approval-dialog]`
//!     renders deterministic fixture models without a real sidecar/status loop;
//!   * commands `theme <system|light|dark>`, `simulate-appearance <light|dark>`,
//!     `fixture <path> [screen]`, `focus <field-key>`; `state` includes theme,
//!     focused field and dialog state; `tick` advances the fixture clock too;
//!   * original commands `state/click/move/scroll/type/key/pump/shot/a11y/
//!     message/hold/apply_held/sidecar/quit` stay compatible with the portable
//!     `g2lib.py` used by `scripts/client-smoke/claude_https_gpui.py`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext, EntityInputHandler, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Point,
    ScrollDelta, ScrollEvent, TouchPhase, VisualTestAppContext, WindowHandle, point, px, size,
};
use gpui_platform::current_platform;
use serde_json::{Value, json};

use crate::app::{AppView, FieldRef, FrpFocusTarget, SharedAppModel, build_tray, wire_status_loop};
use crate::instance::SingleInstance;
use crate::ipc::IpcError;
use crate::model::fixture::{FixtureScreen, UiFixture, parse_text_field};
use crate::model::{AppModel, FrpAddressField, FrpTabs, RequestKind, RequestOrigin, RequestSpec, TextFieldId};
use crate::sidecar::{Sidecar, SidecarConfig, SidecarError};
use crate::sidecar_slot::SidecarSlot;
use crate::text_edit;
use crate::theme::{SystemAppearance, ThemePreference};
use crate::tray_protocol::TrayCommand;

fn model_json(m: &AppModel) -> Value {
    let requests: Vec<Value> = m.request_log.iter().map(|spec| {
        json!({
            "seq": spec.seq, "method": spec.method, "kind": spec.kind.name(),
            "kind_debug": format!("{:?}", spec.kind),
            "origin": format!("{:?}", spec.origin), "params": spec.params,
        })
    }).collect();
    let keys: Vec<Value> = m.keys.keys.iter().map(|k| json!({
        "id": k.id, "name": k.name, "profile": k.profile, "scopes": k.scopes,
        "advanced": k.advanced, "allowed_domains": k.allowed_domains,
        "disabled": k.disabled, "revoked": k.revoked, "status_label": k.status_label(),
        "created_at": k.created_at, "updated_at": k.updated_at,
    })).collect();
    let profiles: Vec<Value> = m.keys.profiles.iter().map(|p| json!({
        "id": p.id, "name": p.name, "is_default": p.is_default,
    })).collect();
    let audit_items: Vec<Value> = m.audit.page.items.iter().map(|r| json!({
        "id": r.id, "ts": r.ts, "mcp_method": r.mcp_method, "tool": r.tool,
        "key_id": r.key_id, "key_name": r.key_name, "browser_session_id": r.browser_session_id,
        "space_id": r.space_id, "profile": r.profile, "decision": r.decision,
        "result_status": r.result_status, "error_code": r.error_code,
        "duration_ms": r.duration_ms, "params_redacted": r.params_redacted,
        "result_summary": r.result_summary, "screenshot_id": r.screenshot_id,
    })).collect();
    let sessions: Vec<Value> = m.sessions.sessions.iter().map(|s| json!({
        "id": s.id, "key_id": s.key_id, "space_id": s.space_id, "space_name": s.space_name,
        "profile": s.profile, "state": s.state, "ownership": s.ownership,
        "fresh_read_required": s.fresh_read_required, "snapshot_id": s.snapshot_id,
        "current_url": s.current_url, "title": s.title,
        "created_at": s.created_at, "updated_at": s.updated_at, "closed_at": s.closed_at,
        "is_waiting_user": s.is_waiting_user(),
        "waiting_indicator": s.waiting_indicator(),
    })).collect();
    let pending: Vec<Value> = m.sessions.pending_approvals().iter().map(|a| json!({
        "id": a.id, "session_id": a.session_id, "key_id": a.key_id, "reason": a.reason,
        "status": a.status, "created_at": a.created_at, "expires_at": a.expires_at,
        "decided_at": a.decided_at,
    })).collect();
    let approvals: Vec<Value> = m.sessions.approvals.iter().map(|a| json!({
        "id": a.id, "session_id": a.session_id, "key_id": a.key_id, "reason": a.reason,
        "status": a.status, "created_at": a.created_at, "expires_at": a.expires_at,
        "decided_at": a.decided_at,
    })).collect();
    let dialog_can_submit = m.sessions.build_decision_params(true).is_ok();
    let settings_preview = m.settings.form.url_preview();
    let settings_validation_error = m.settings.form.pre_validate().err();
    let overview_offset = m.utc_offset_seconds();
    let mcp_status = crate::model::overview::mcp_status_view(m);
    let browser_check = crate::model::overview::browser_check_view(m, overview_offset);
    let frp_card = crate::model::overview::frp_card_view(m, overview_offset);
    let risk = crate::model::network_mode_risk(
        m.overview
            .status
            .as_ref()
            .map(|s| s.network_mode.as_str())
            .unwrap_or("loopback"),
    );
    let toast_ids: Vec<u64> = m
        .notifications
        .toasts(m.now_unix_ms())
        .iter()
        .map(|n| n.id)
        .collect();
    let frp_services_current: Vec<Value> = m
        .frp
        .current_proxies()
        .iter()
        .map(|p| json!({
            "name": p.name, "state": p.state, "client": m.frp.proxy_client_name(p),
        }))
        .collect();
    let frp_services_history: Vec<Value> = m
        .frp
        .history_proxies()
        .iter()
        .map(|p| json!({
            "name": p.name, "state": p.state, "client": m.frp.proxy_client_name(p),
        }))
        .collect();
    let frp_clients_current: Vec<Value> = m
        .frp
        .current_clients()
        .iter()
        .map(|c| json!({
            "name": c.name, "client_id": c.client_id, "online": c.online,
            "first_connected_at": c.first_connected_at, "disconnected_at": c.disconnected_at,
        }))
        .collect();
    let frp_clients_history: Vec<Value> = m
        .frp
        .history_clients()
        .iter()
        .map(|c| json!({
            "name": c.name, "client_id": c.client_id, "online": c.online,
            "first_connected_at": c.first_connected_at, "disconnected_at": c.disconnected_at,
        }))
        .collect();
    json!({
        "workspace": format!("{:?}", m.workspace),
        "model_meta": {
            "next_request_seq": m.next_request_seq,
            "last_feedback_seq": m.last_feedback_seq,
            "domain_seq": m.domain_seq,
            "requests": requests,
        },
        "auto_refresh": {
            "tunnel_hint": m.tunnel_refresh_hint(),
            "history_hint": m.history_refresh_hint(),
            "pending": m.pending_auto_refresh_kinds(),
            "failures": m.auto_refresh.failures.iter().map(|(k, h)| (
                (*k).to_string(),
                json!({"consecutive_failures": h.consecutive_failures, "last_error": h.last_error}),
            )).collect::<serde_json::Map<String, Value>>(),
        },
        "tray_line": m.tray_line,
        "sidecar_line": m.sidecar_line,
        "status_line": m.status_line,
        "sidecar_running": m.sidecar_running,
        "initial_loaded": m.initial_loaded,
        "last_action": m.last_action,
        "last_error": m.last_error,
        "clipboard_notice": m.clipboard_notice,
        "events": m.events.lines(),
        "connection_url": m.current_url(),
        "notifications": {
            "unread": m.notifications.unread_count(),
            "toasts": toast_ids,
            "items": m.notifications.items.iter().map(|n| json!({
                "id": n.id, "level": n.level.id(), "source": n.source, "body": n.body,
                "created_at_ms": n.created_at_ms, "read": n.read, "dismissed": n.dismissed,
                "sticky": n.sticky,
            })).collect::<Vec<_>>(),
        },
        "overview": {
            "status": m.overview.status,
            "doctor_summary": m.overview.doctor.as_ref().map(|d| d.summary()),
            "doctor": m.overview.doctor.as_ref().map(|d| json!({
                "compatible": d.compatible, "cli_available": d.cli_available,
                "run_version": d.run_version, "disk_version": d.disk_version,
                "skill_version": d.skill_version, "skill_compatible": d.skill_compatible,
                "probe_ok": d.probe_ok, "issues": d.issues(),
                "checks": d.checks.iter().map(|c| json!({"name": c.name, "ok": c.ok, "detail": c.detail})).collect::<Vec<_>>(),
            })),
            "summary_line": m.overview.summary_line,
            "last_result": m.overview.last_result,
            "error": m.overview.error,
            "today_stats": m.overview.today_stats,
            "yesterday_stats": m.overview.yesterday_stats,
            "recent": m.overview.recent.iter().map(|r| json!({
                "id": r.id, "ts": r.ts, "tool": r.tool, "browser_session_id": r.browser_session_id,
                "result_status": r.result_status, "decision": r.decision, "duration_ms": r.duration_ms,
            })).collect::<Vec<_>>(),
            "mcp_stale": m.overview.mcp_stale,
            "doctor_checked_unix": m.overview.doctor_checked_unix,
            "status_last_success_unix": m.overview.status_last_success_unix,
            "frp_last_success_unix": m.overview.frp_last_success_unix,
            "frp_refresh_failed": m.overview.frp_refresh_failed,
            "service_cards": {
                "mcp_status": mcp_status.0,
                "mcp_status_tone": format!("{:?}", mcp_status.1),
                "mcp_stale_time": crate::model::overview::mcp_stale_time(m, overview_offset),
                "browser_label": browser_check.label,
                "browser_compatible": browser_check.compatible,
                "risk_mode": risk.mode,
                "risk_label": risk.short_label(),
                "risk_level": format!("{:?}", risk.level),
                "frp_status_label": frp_card.status_label,
                "frp_tone": format!("{:?}", frp_card.tone),
                "frp_stale": frp_card.stale,
                "frp_dimmed": frp_card.dimmed,
                "frp_headline": frp_card.headline,
                "frp_detail": frp_card.detail,
                "frp_action": format!("{:?}", frp_card.action),
                "frp_action_label": frp_card.action_label,
                "frp_online_clients": frp_card.online_clients,
                "frp_registered_proxies": frp_card.registered_proxies,
                "frp_current_connections": frp_card.current_connections,
            },
        },
        "keys": {
            "count": m.keys.keys.len(),
            "keys": keys,
            "profiles": profiles,
            "show_wizard": m.keys.show_wizard,
            "wizard": {
                "name": m.keys.wizard.name, "profile": m.keys.wizard.profile,
                "profile_id": m.keys.wizard.profile_id,
                "allowed_domains": m.keys.wizard.allowed_domains,
                "advanced": m.keys.wizard.advanced, "advanced_ack": m.keys.wizard.advanced_ack,
            },
            "selected_id": m.keys.selected_id,
            "edit": {
                "key_id": m.keys.edit.key_id, "profile": m.keys.edit.profile,
                "profile_id": m.keys.edit.profile_id,
                "allowed_domains": m.keys.edit.allowed_domains,
                "advanced": m.keys.edit.advanced, "advanced_ack": m.keys.edit.advanced_ack,
            },
            "profile_load": m.keys.profile_load.id(),
            "profile_load_error": m.keys.profile_load.error(),
            "profile_dropdown": m.keys.profile_dropdown.as_ref().map(|d| json!({
                "field": d.field.key(),
                "active_index": d.active_index,
                "hint": d.hint,
                "options": m.keys.dropdown_profile_options(d.field).iter().map(|o| json!({
                    "id": o.profile.id, "name": o.profile.name,
                    "is_default": o.profile.is_default,
                    "duplicate_name": o.duplicate_name,
                    "display_label": o.display_label,
                })).collect::<Vec<_>>(),
            })),
            "profile_dialog": m.keys.profile_dialog.as_ref().map(|d| json!({
                "field": d.field.key(),
                "input": d.input,
                "state": d.state.id(),
                "error": d.state.error(),
                "action": {"kind": d.action.kind(), "key_id": d.action.key_id()},
                "confirm_message": d.confirm_message(),
                "failed_message": d.failed_message(),
            })),
            "pending_submit": m.keys.pending_submit.as_ref().map(|a| json!({
                "kind": a.kind(), "key_id": a.key_id(),
            })),
            "profile_created_flow": m.keys.profile_created_flow.as_ref().map(|f| json!({
                "action": {"kind": f.action.kind(), "key_id": f.action.key_id()},
                "profile_id": f.profile_id, "profile_name": f.profile_name,
            })),
            "one_time_secret": m.keys.one_time_secret.as_ref().map(|s| json!({
                "key_id": s.key_id, "key_name": s.key_name, "title": s.title, "token": s.token,
            })),
            "last_result": m.keys.last_result,
            "error": m.keys.error,
        },
        "settings": {
            "current": m.settings.current,
            "form": {
                "listen_host": m.settings.form.listen_host,
                "listen_host_mode": m.settings.form.listen_host_mode.id(),
                "custom_listen_host": m.settings.form.custom_listen_host,
                "host_select_all": m.settings.form.host_select_all,
                "host_cursor": m.settings.form.host_cursor,
                "listen_host_dropdown_open": m.settings.listen_host_dropdown_open,
                "listen_port": m.settings.form.listen_port,
                "network_mode": m.settings.form.network_mode,
                "external_url": m.settings.form.external_url,
                "dev_allow_plaintext_remote": m.settings.form.dev_allow_plaintext_remote,
                "retention_days": m.settings.form.retention_days,
                "screenshot_storage": m.settings.form.screenshot_storage,
                "upload_roots": m.settings.form.upload_roots,
                "download_root": m.settings.form.download_root,
                "max_upload_bytes": m.settings.form.max_upload_bytes,
                "max_download_file_bytes": m.settings.form.max_download_file_bytes,
                "max_download_session_bytes": m.settings.form.max_download_session_bytes,
                "allowed_hosts": m.settings.form.allowed_hosts,
                "allowed_origins": m.settings.form.allowed_origins,
            },
            "url": m.settings.url,
            "local_url": m.settings.local_url,
            "effective_url": m.settings.effective_url(),
            "listen_addr": m.settings.listen_addr,
            "preview": {
                "local_url": settings_preview.local_url,
                "access_url": settings_preview.access_url,
                "pending": settings_preview.pending,
                "host_suggestion": settings_preview.host_suggestion,
                "origin_suggestion": settings_preview.origin_suggestion,
            },
            "chain_preview": m.settings.form.chain_preview_text(),
            "validation_error": settings_validation_error,
            "mode_changes": m.settings.mode_changes.iter().map(|c| json!({
                "field": c.field, "before": c.before, "after": c.after,
            })).collect::<Vec<_>>(),
            "loaded": m.settings.loaded,
            "last_result": m.settings.last_result,
            "error": m.settings.error,
        },
        "frp": {
            "loaded": m.frp.loaded,
            "status": m.frp.status,
            "running": m.frp.running,
            "status_label": m.frp.status_label(),
            "stale": m.frp.stale,
            "snapshot_error": m.frp.snapshot_error,
            "applied_summary": m.frp.applied_summary(),
            "started_at": m.frp.started_at,
            "dirty": m.frp.dirty,
            "form_dirty": m.frp.form_dirty,
            "active_tab": m.frp.active_tab.id(),
            "token_configured": m.frp.token_configured,
            "version": m.frp.version,
            "stale": m.frp.stale,
            "snapshot_at": m.frp.snapshot_at,
            "snapshot_error": m.frp.snapshot_error,
            "state_last_error": m.frp.state_last_error,
            "error": m.frp.error,
            "error_field": m.frp.error_field,
            "last_result": m.frp.last_result,
            "metrics": m.frp.metrics,
            "proxies_count": m.frp.proxies.len(),
            "clients_count": m.frp.clients.len(),
            "services_history_expanded": m.frp.services_history_expanded,
            "clients_history_expanded": m.frp.clients_history_expanded,
            "services_current": frp_services_current,
            "services_history": frp_services_history,
            "clients_current": frp_clients_current,
            "clients_history": frp_clients_history,
            "pending_confirm": m.frp.pending_confirm.as_ref().map(|c| c.id()),
            "token_visible": m.frp.one_time_token.is_some(),
            "form": {
                "listen_host": m.frp.form.listen_host,
                "listen_port": m.frp.form.listen_port,
                "proxy_bind_host": m.frp.form.proxy_bind_host,
                "tls_force": m.frp.form.tls_force,
                "allowed_ports": m.frp.form.allowed_ports,
                "http_port": m.frp.form.http_port,
                "https_port": m.frp.form.https_port,
                "addresses_count": m.frp.form.external_addresses.len(),
            },
        },
        "audit": {
            "filter_form": {
                "tool": m.audit.filter_form.tool, "key_id": m.audit.filter_form.key_id,
                "session_id": m.audit.filter_form.session_id,
                "statuses": m.audit.filter_form.statuses, "decisions": m.audit.filter_form.decisions,
            },
            "filter": {
                "tool": m.audit.filter.tool, "key_id": m.audit.filter.key_id,
                "session_id": m.audit.filter.session_id,
                "statuses": m.audit.filter.statuses, "decisions": m.audit.filter.decisions,
            },
            "page": {
                "items": audit_items,
                "total": m.audit.page.total,
                "next_cursor": m.audit.page.next_cursor,
                "current_cursor": m.audit.page.current_cursor,
                "prev_cursors": m.audit.page.prev_cursors,
                "has_loaded": m.audit.page.has_loaded,
                "page_size": m.audit.page_size,
            },
            "selected_id": m.audit.selected_id,
            "selected_record": m.audit.selected_record().map(|r| json!({
                "id": r.id, "ts": r.ts, "mcp_method": r.mcp_method, "tool": r.tool,
                "key_id": r.key_id, "key_name": r.key_name,
                "browser_session_id": r.browser_session_id, "space_id": r.space_id,
                "profile": r.profile, "protocol_version": r.protocol_version,
                "transport_mode": r.transport_mode, "remote_addr": r.remote_addr,
                "decision": r.decision, "result_status": r.result_status,
                "error_code": r.error_code, "duration_ms": r.duration_ms,
                "params_redacted": r.params_redacted, "result_summary": r.result_summary,
                "screenshot_id": r.screenshot_id, "has_screenshot": r.has_screenshot(),
            })),
            "stats": m.audit.stats,
            "screenshot": m.audit.screenshot.as_ref().map(|s| json!({
                "id": s.id, "mime": s.mime, "size_bytes": s.size_bytes,
                "path": s.path.display().to_string(), "byte_len": s.bytes.len(),
            })),
            "screenshot_error": m.audit.screenshot_error.as_ref().map(|e| json!({
                "id": e.id, "message": e.message,
            })),
            "last_result": m.audit.last_result,
            "error": m.audit.error,
            "new_ids": m.audit.new_ids,
            "last_refreshed_ms": m.audit.last_refreshed_ms,
            "last_updated_label": m.audit.last_updated_label(m.utc_offset_seconds()),
            "labels": {
                "status": m.audit.filter_form.status_label(),
                "decision": m.audit.filter_form.decision_label(),
                "match_count": crate::model::audit::audit_match_count_label(m.audit.page.total),
            },
        },
        "sessions": {
            "sessions": sessions,
            "approvals": approvals,
            "pending": pending,
            "selected_session_id": m.sessions.selected_session_id,
            "selected_session": m.sessions.selected_session,
            "audit_rows": m.sessions.audit_rows.iter().map(|r| json!({
                "id": r.id, "tool": r.tool, "mcp_method": r.mcp_method,
                "decision": r.decision, "result_status": r.result_status,
                "error_code": r.error_code, "duration_ms": r.duration_ms,
                "params_redacted": r.params_redacted, "result_summary": r.result_summary,
                "screenshot_id": r.screenshot_id,
            })).collect::<Vec<_>>(),
            "audit_total": m.sessions.audit_total,
            "detail_open": m.sessions.detail_open,
            "detail_tab": m.sessions.detail_tab.id(),
            "detail_title": m.session_detail_title(),
            "approval_dialog_view": m.approval_dialog_view().map(|v| json!({
                "approval_id": v.approval_id, "key_display": v.key_display,
                "session_id": v.session_id, "profile": v.profile,
                "current_page": v.current_page, "space_name": v.space_name,
                "reason": v.reason, "remaining_seconds": v.remaining_seconds,
                "expired": v.expired,
            })),
            "dialog": m.sessions.dialog.as_ref().map(|d| json!({
                "approval_id": d.approval_id, "session_id": d.session_id,
                "reason": d.reason, "expires_at": d.expires_at,
                "remaining_seconds": d.remaining_seconds, "expired": d.expired,
                "can_submit": dialog_can_submit,
            })),
            "last_result": m.sessions.last_result,
            "error": m.sessions.error,
        },
    })
}

fn build_spec(v: &Value) -> Result<RequestSpec, String> {
    let kind = v.get("kind").and_then(|x| x.as_str()).unwrap_or("");
    let id_arg = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let approve = v.get("approve").and_then(|x| x.as_bool()).unwrap_or(true);
    let default_params = v.get("params").cloned().unwrap_or(Value::Null);
    let (method, req_kind, params): (&'static str, RequestKind, Value) = match kind {
        "status" => ("system.status", RequestKind::Status, json!({})),
        "doctor" => ("system.doctor", RequestKind::Doctor, json!({})),
        "pause" => {
            let paused = v.get("paused").and_then(|x| x.as_bool()).unwrap_or(true);
            ("system.pause", RequestKind::Pause, json!({"paused": paused}))
        }
        "keys_list" => ("keys.list", RequestKind::KeysList, json!({})),
        "profiles_list" => ("profiles.list", RequestKind::ProfilesList, json!({})),
        "profiles_create" => {
            let name = default_params
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("New Profile")
                .to_string();
            (
                "profiles.create",
                RequestKind::ProfileCreate { name: name.clone() },
                json!({"name": name}),
            )
        }
        "key_revoke" => ("keys.revoke", RequestKind::KeyRevoke { id: id_arg.clone() }, json!({"id": id_arg})),
        "settings_get" => ("settings.get", RequestKind::SettingsGet, json!({})),
        "settings_update" => ("settings.update", RequestKind::SettingsUpdate, json!({})),
        "audit_query" => ("audit.query", RequestKind::AuditQuery, json!({})),
        "audit_stats" => ("audit.stats", RequestKind::AuditStats, json!({})),
        "sessions_list" => ("sessions.list", RequestKind::SessionsList, json!({})),
        "approvals_list" => ("approvals.list", RequestKind::ApprovalsList, json!({})),
        "session_detail" => ("sessions.get", RequestKind::SessionDetail { id: id_arg.clone() }, json!({"id": id_arg})),
        "session_audit" => ("audit.session", RequestKind::SessionAudit { id: id_arg.clone() }, json!({"session_id": id_arg, "limit": 50})),
        "approval_decide" => (
            "approvals.decide",
            RequestKind::ApprovalDecide { id: id_arg.clone(), approve },
            json!({"id": id_arg, "decision": if approve { "approve" } else { "reject" }}),
        ),
        "session_cancel" => ("sessions.cancel", RequestKind::SessionCancel { id: id_arg.clone() }, json!({"id": id_arg})),
        "session_close" => ("sessions.close", RequestKind::SessionClose { id: id_arg.clone() }, json!({"id": id_arg})),
        "session_recover" => ("sessions.recover", RequestKind::SessionRecover { id: id_arg.clone() }, json!({"id": id_arg})),
        other => return Err(format!("unknown spec kind: {other}")),
    };
    let params = if default_params.is_null() { params } else { default_params };
    let origin = if v.get("origin").and_then(|x| x.as_str()) == Some("background") {
        RequestOrigin::Background
    } else {
        RequestOrigin::User
    };
    Ok(RequestSpec { method, params, kind: req_kind, origin, seq: v.get("seq").and_then(|x| x.as_u64()).unwrap_or(0) })
}

fn ok(id: u64, result: Value) -> Value {
    json!({"ok": true, "id": id, "result": result})
}
fn err(id: u64, message: impl Into<String>) -> Value {
    json!({"ok": false, "id": id, "error": message.into()})
}

fn parse_mouse_modifiers(tokens: &[&str]) -> Modifiers {
    let mut modifiers = Modifiers::default();
    for token in tokens {
        match *token {
            "shift" => modifiers.shift = true,
            "ctrl" | "control" => modifiers.control = true,
            "alt" | "option" => modifiers.alt = true,
            "cmd" | "platform" | "win" => modifiers.platform = true,
            _ => {}
        }
    }
    modifiers
}

fn parse_pref(s: &str) -> Option<ThemePreference> {
    match s.trim() {
        "system" => Some(ThemePreference::System),
        "light" => Some(ThemePreference::Light),
        "dark" => Some(ThemePreference::Dark),
        _ => None,
    }
}

fn parse_appearance(s: &str) -> Option<SystemAppearance> {
    match s.trim() {
        "light" => Some(SystemAppearance::Light),
        "dark" => Some(SystemAppearance::Dark),
        "vibrant-light" | "vibrant_light" => Some(SystemAppearance::VibrantLight),
        "vibrant-dark" | "vibrant_dark" => Some(SystemAppearance::VibrantDark),
        _ => None,
    }
}

/// Parse `--fixture <path> [--screen <id>] [--width N] [--height N]` (or
/// `--size WxH`) from process arguments. Default window size is 1280x800.
fn parse_driver_args() -> (Option<PathBuf>, Option<FixtureScreen>, f32, f32) {
    let mut args = std::env::args().skip(1);
    let mut fixture: Option<PathBuf> = None;
    let mut screen: Option<FixtureScreen> = None;
    let mut width: f32 = 1280.0;
    let mut height: f32 = 800.0;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fixture" => fixture = args.next().map(PathBuf::from),
            "--screen" => screen = args.next().and_then(|s| FixtureScreen::parse(&s)),
            "--width" => {
                if let Some(w) = args.next().and_then(|s| s.parse::<f32>().ok()) {
                    if w >= 600.0 {
                        width = w;
                    }
                }
            }
            "--height" => {
                if let Some(h) = args.next().and_then(|s| s.parse::<f32>().ok()) {
                    if h >= 600.0 {
                        height = h;
                    }
                }
            }
            "--size" => {
                if let Some(spec) = args.next() {
                    let lower = spec.to_lowercase();
                    let parts: Vec<&str> = lower.split(['x', '*']).collect();
                    if parts.len() == 2 {
                        if let (Ok(w), Ok(h)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>()) {
                            if w >= 600.0 && h >= 600.0 {
                                width = w;
                                height = h;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    (fixture, screen, width, height)
}

pub fn run_cli() {
    let (fixture_arg, screen_arg, win_width, win_height) = parse_driver_args();
    let fixture_data = fixture_arg
        .as_ref()
        .map(|p| UiFixture::load(p).unwrap_or_else(|e| {
            eprintln!("acceptance: fixture load failed: {e}");
            std::process::exit(5);
        }));
    let mut cx = VisualTestAppContext::new(current_platform(false));

    // Single-instance lock mirrors app.rs start().
    let lock_path = SingleInstance::default_lock_path();
    let instance = match SingleInstance::acquire(&lock_path) {
        Ok(lock) => lock,
        Err(err) => {
            eprintln!("acceptance: lock error: {err}");
            std::process::exit(3);
        }
    };

    let (model, tray, window): (SharedAppModel, Option<tray_icon::TrayIcon>, WindowHandle<AppView>) = if let Some(fixture) = &fixture_data {
        // Fixture mode never touches a real sidecar: use a no-op process so
        // AppView's slot exists, skip event/status wiring and build the model
        // deterministically from the fixture JSON.
        #[cfg(target_os = "macos")]
        let dummy_config = SidecarConfig::new("/usr/bin/true");
        #[cfg(target_os = "windows")]
        let dummy_config = SidecarConfig::new("cmd.exe").arg("/C").arg("exit");
        let sidecar = match Sidecar::spawn(dummy_config.clone()) {
            Ok(s) => Arc::new(s),
            Err(err) => {
                eprintln!("acceptance: fixture dummy sidecar: {err}");
                std::process::exit(4);
            }
        };
        let slot = Arc::new(SidecarSlot::new(dummy_config, sidecar));
        let screen = screen_arg.unwrap_or(FixtureScreen::Overview);
        let fixture_model = fixture.build_model(screen);
        let model: SharedAppModel = Rc::new(RefCell::new(fixture_model));
        let view = cx.new(|cx| {
            let mut view = AppView::new(cx, model.clone(), slot.clone());
            view.fixture_no_dispatch = true;
            view
        });
        let window: WindowHandle<AppView> = cx
            .open_offscreen_window(size(px(win_width), px(win_height)), move |_window, _cx| view)
            .expect("open offscreen window");
        // Restore fixture focus.
        if let Some(field_key) = &fixture.drafts.focused_field {
            if let Some(field) = parse_text_field(field_key) {
                let _ = window.update(&mut cx, |view, window, cx| {
                    view.focus_field(field, window, cx);
                });
            }
        }
        cx.run_until_parked();
        (model, None, window)
    } else {
        let resolution = crate::locate::resolve_paths();
        let program = resolution.sidecar_program.clone();
        eprintln!(
            "acceptance: starting sidecar from {} (source: {})",
            program.display(),
            resolution.sidecar_source
        );
        let mut config = SidecarConfig::new(program);
        if let Some(ego) = &resolution.ego_browser {
            config = config.env(
                "EGOMCP_EGO_BROWSER_PATH",
                ego.to_string_lossy().to_string(),
            );
        }
        let sidecar = match Sidecar::spawn(config.clone()) {
            Ok(s) => Arc::new(s),
            Err(err) => {
                eprintln!("acceptance: spawn sidecar: {err}");
                std::process::exit(4);
            }
        };
        let slot = Arc::new(SidecarSlot::new(config, sidecar));

        let (command_tx, _command_rx) = async_channel::unbounded::<TrayCommand>();
        let (tray, tray_line) = match build_tray(command_tx) {
            Ok(t) => (Some(t), "托盘：已创建（显示窗口 / 退出）".to_string()),
            Err(err) => {
                eprintln!("acceptance: tray setup failed: {err}");
                (None, format!("托盘创建失败：{err}"))
            }
        };

        let model: SharedAppModel = Rc::new(RefCell::new(AppModel::new(tray_line)));
        let view = cx.new(|cx| AppView::new(cx, model.clone(), slot.clone()));
        let view_for_notifs = view.clone();
        let _ = view_for_notifs.update(&mut cx, |view, cx| {
            view.load_persisted_notifications(cx);
        });
        view.update(&mut cx, |view, cx| {
            view.attach_events(cx, slot.current());
        });
        cx.update(|cx| wire_status_loop(cx, slot.clone(), model.clone(), view.clone()));

        let root_view = view.clone();
        let window: WindowHandle<AppView> = cx
            .open_offscreen_window(size(px(win_width), px(win_height)), move |_window, _cx| root_view)
            .expect("open offscreen window");

        // Let the status loop complete the first IPC round and initial load.
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            cx.run_until_parked();
            let ready = {
                let m = model.borrow();
                m.initial_loaded
                    && m.overview.status.is_some()
                    && m.settings.loaded
                    && m.audit.page.has_loaded
            };
            if ready || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!(
            "acceptance: ready initial_loaded={} sidecar_line={}",
            model.borrow().initial_loaded,
            model.borrow().sidecar_line
        );
        (model, tray, window)
    };

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut next_id = 0u64;
    let held: Rc<RefCell<HashMap<String, RequestSpec>>> = Rc::new(RefCell::new(HashMap::new()));
    let mut fixture_clock: Option<(i64, i64)> = fixture_data.as_ref().map(|f| (f.now_unix, 0));
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        next_id += 1;
        let id = next_id;
        let parts: Vec<&str> = line.splitn(2, ' ').collect();
        let cmd = parts[0];
        let arg = parts.get(1).copied().unwrap_or("");
        let response = match cmd {
            "ping" => ok(id, json!("pong")),
            "state" => {
                cx.run_until_parked();
                let m = model.borrow().clone();
                let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
                let theme_json = window_theme_json(&window, &mut cx);
                let mut v = model_json(&m);
                let layout = window_layout_json(&window, &mut cx);
                v["clipboard"] = json!(clipboard);
                v["window_open"] = json!(true);
                v["theme"] = theme_json;
                v["fixture_mode"] = json!(fixture_data.is_some());
                v["window_size"] = json!({"width": win_width, "height": win_height});
                v["build_info"] = json!({
                    "version": crate::build_info::VERSION,
                    "commit": crate::build_info::COMMIT,
                    "build_time": crate::build_info::BUILD_TIME,
                    "version_line": crate::build_info::version_line(),
                });
                v["ui_version"] = json!(crate::views::shell::displayed_version());
                let drag_events = window
                    .read_with(&cx, |view, _cx| view.drag_events.clone())
                    .unwrap_or_default();
                v["drag_events"] = json!(drag_events);
                v["scroll"] = layout["scroll"].clone();
                if let Some((base, elapsed)) = fixture_clock {
                    v["fixture_clock_unix"] = json!(base + elapsed / 1000);
                }
                ok(id, v)
            }
            "click" => {
                let nums: Vec<f32> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if nums.len() != 2 {
                    err(id, "usage: click x y")
                } else {
                    let pos: Point<gpui::Pixels> = point(px(nums[0]), px(nums[1]));
                    cx.simulate_mouse_move(window.into(), pos, None, Modifiers::default());
                    cx.simulate_click(window.into(), pos, Modifiers::default());
                    cx.run_until_parked();
                    let m = model.borrow();
                    ok(id, json!({"clicked": [nums[0], nums[1]], "workspace": format!("{:?}", m.workspace), "last_action": m.last_action, "error": m.last_error}))
                }
            }
            "draghit" => {
                // Simulate a left mouse down/up with an explicit click_count on
                // a custom titlebar drag region (acceptance records the hit).
                let nums: Vec<f32> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if nums.len() < 2 {
                    err(id, "usage: draghit x y [click_count]")
                } else {
                    let click_count = nums.get(2).copied().unwrap_or(1.0).max(1.0) as usize;
                    let pos: Point<gpui::Pixels> = point(px(nums[0]), px(nums[1]));
                    cx.simulate_mouse_move(window.into(), pos, None, Modifiers::default());
                    cx.simulate_event(
                        window.into(),
                        MouseDownEvent {
                            button: MouseButton::Left,
                            position: pos,
                            modifiers: Modifiers::default(),
                            click_count,
                            first_mouse: false,
                        },
                    );
                    cx.simulate_event(
                        window.into(),
                        MouseUpEvent {
                            button: MouseButton::Left,
                            position: pos,
                            modifiers: Modifiers::default(),
                            click_count,
                        },
                    );
                    cx.run_until_parked();
                    let drag_events = window
                        .read_with(&cx, |view, _cx| view.drag_events.clone())
                        .unwrap_or_default();
                    ok(id, json!({"draghit": [nums[0], nums[1]], "click_count": click_count, "drag_events": drag_events}))
                }
            }
            "mousedown" => {
                let tokens: Vec<&str> = arg.split_whitespace().collect();
                if tokens.len() < 2 {
                    err(id, "usage: mousedown x y [click_count] [modifiers...]")
                } else {
                    let x: f32 = tokens[0].parse().unwrap_or(0.0);
                    let y: f32 = tokens[1].parse().unwrap_or(0.0);
                    let mut index = 2;
                    let click_count = tokens
                        .get(index)
                        .and_then(|value| value.parse::<usize>().ok())
                        .map(|count| {
                            index += 1;
                            count.max(1)
                        })
                        .unwrap_or(1);
                    let modifiers = parse_mouse_modifiers(&tokens[index..]);
                    let pos: Point<gpui::Pixels> = point(px(x), px(y));
                    cx.simulate_mouse_move(window.into(), pos, None, modifiers);
                    cx.simulate_event(
                        window.into(),
                        MouseDownEvent {
                            button: MouseButton::Left,
                            position: pos,
                            modifiers,
                            click_count,
                            first_mouse: false,
                        },
                    );
                    cx.run_until_parked();
                    ok(id, json!({
                        "mousedown": [x, y],
                        "click_count": click_count,
                        "modifiers": format!("{modifiers:?}"),
                    }))
                }
            }
            "dragmove" => {
                let tokens: Vec<&str> = arg.split_whitespace().collect();
                if tokens.len() < 2 {
                    err(id, "usage: dragmove x y [modifiers...]")
                } else {
                    let x: f32 = tokens[0].parse().unwrap_or(0.0);
                    let y: f32 = tokens[1].parse().unwrap_or(0.0);
                    let modifiers = parse_mouse_modifiers(&tokens[2..]);
                    cx.simulate_mouse_move(
                        window.into(),
                        point(px(x), px(y)),
                        Some(MouseButton::Left),
                        modifiers,
                    );
                    cx.run_until_parked();
                    ok(id, json!({
                        "dragmove": [x, y],
                        "modifiers": format!("{modifiers:?}"),
                    }))
                }
            }
            "mouseup" => {
                let tokens: Vec<&str> = arg.split_whitespace().collect();
                if tokens.len() < 2 {
                    err(id, "usage: mouseup x y [modifiers...]")
                } else {
                    let x: f32 = tokens[0].parse().unwrap_or(0.0);
                    let y: f32 = tokens[1].parse().unwrap_or(0.0);
                    let modifiers = parse_mouse_modifiers(&tokens[2..]);
                    let pos: Point<gpui::Pixels> = point(px(x), px(y));
                    cx.simulate_event(
                        window.into(),
                        MouseUpEvent {
                            button: MouseButton::Left,
                            position: pos,
                            modifiers,
                            click_count: 1,
                        },
                    );
                    cx.run_until_parked();
                    ok(id, json!({
                        "mouseup": [x, y],
                        "modifiers": format!("{modifiers:?}"),
                    }))
                }
            }
            "simulate-window-active" => match arg.trim() {
                "active" => {
                    let _ = window.update(&mut cx, |view, window, cx| {
                        view.simulate_window_active(true, window, cx);
                    });
                    cx.run_until_parked();
                    let theme_json = window_theme_json(&window, &mut cx);
                    ok(id, json!({"window_active": true, "theme": theme_json}))
                }
                "inactive" => {
                    let _ = window.update(&mut cx, |view, window, cx| {
                        view.simulate_window_active(false, window, cx);
                    });
                    cx.run_until_parked();
                    let theme_json = window_theme_json(&window, &mut cx);
                    ok(id, json!({"window_active": false, "theme": theme_json}))
                }
                _ => err(id, "usage: simulate-window-active active|inactive"),
            },
            "move" => {
                let nums: Vec<f32> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if nums.len() != 2 {
                    err(id, "usage: move x y")
                } else {
                    cx.simulate_mouse_move(window.into(), point(px(nums[0]), px(nums[1])), None, Modifiers::default());
                    cx.run_until_parked();
                    ok(id, json!({"moved": [nums[0], nums[1]]}))
                }
            }
            "scroll" => {
                let nums: Vec<f32> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if nums.len() != 3 {
                    err(id, "usage: scroll x y dy")
                } else {
                    let pos: Point<gpui::Pixels> = point(px(nums[0]), px(nums[1]));
                    let ev = ScrollEvent {
                        position: pos,
                        delta: ScrollDelta::Pixels(point(px(0.0), px(nums[2]))),
                        modifiers: Modifiers::default(),
                        touch_phase: TouchPhase::default(),
                        source: Default::default(),
                    };
                    cx.simulate_mouse_move(window.into(), pos, None, Modifiers::default());
                    cx.simulate_event(window.into(), ev);
                    cx.run_until_parked();
                    ok(id, json!({"scrolled": nums}))
                }
            }
            "type" => {
                cx.simulate_input(window.into(), arg);
                cx.run_until_parked();
                ok(id, json!({"typed_len": arg.chars().count()}))
            }
            "key" => {
                cx.simulate_keystrokes(window.into(), arg);
                cx.run_until_parked();
                ok(id, json!({"key": arg}))
            }
            "tick" => {
                let ms: u64 = arg.trim().parse().unwrap_or(0);
                cx.advance_clock(Duration::from_millis(ms));
                if let Some((base, elapsed)) = fixture_clock.as_mut() {
                    *elapsed += ms as i64;
                    let now = *base + *elapsed / 1000;
                    {
                        let mut m = model.borrow_mut();
                        m.clock_unix_override = Some(now);
                        m.sessions.tick_approval(now);
                    }
                }
                cx.run_until_parked();
                let dialog = model.borrow().sessions.dialog.clone();
                ok(id, json!({"ticks_ms": ms, "dialog_remaining": dialog.as_ref().map(|d| d.remaining_seconds), "dialog_expired": dialog.as_ref().map(|d| d.expired)}))
            }
            "pump" => {
                let nums: Vec<u64> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                let real_ms = nums.first().copied().unwrap_or(100);
                let advance_ms = nums.get(1).copied().unwrap_or(0);
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(real_ms) {
                    std::thread::sleep(Duration::from_millis(10));
                    if advance_ms > 0 {
                        cx.advance_clock(Duration::from_millis(advance_ms));
                    }
                    cx.run_until_parked();
                }
                ok(id, json!({"pumped_ms": real_ms}))
            }
            "shot" => {
                let path = arg.trim();
                if path.is_empty() {
                    err(id, "usage: shot path")
                } else {
                    let _ = cx.update_window(window.into(), |_, window, _| {
                        window.refresh();
                    });
                    cx.run_until_parked();
                    match cx.capture_screenshot(window.into()) {
                        Ok(img) => {
                            let dims = json!([img.width(), img.height()]);
                            match img.save(path) {
                                Ok(()) => ok(id, json!({"path": path, "dims": dims, "bytes": std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)})),
                                Err(e) => err(id, format!("save png: {e}")),
                            }
                        }
                        Err(e) => err(id, format!("capture: {e}")),
                    }
                }
            }
            "a11y" => {
                let tree = cx
                    .update_window(window.into(), |_, window, _| window.debug_a11y_tree_json())
                    .ok()
                    .flatten();
                ok(id, json!({"tree": tree}))
            }
            "layout" => {
                let _ = cx.update_window(window.into(), |_, window, _| window.refresh());
                cx.run_until_parked();
                ok(id, window_layout_json(&window, &mut cx))
            }
            "respond" => {
                let request: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
                let seq = request.get("seq").and_then(|v| v.as_u64());
                let spec = seq.and_then(|seq| {
                    model.borrow().request_log.iter().find(|spec| spec.seq == seq).cloned()
                });
                let outcome: Option<Result<Value, SidecarError>> =
                    if let Some(error) = request.get("error") {
                        let code = error
                            .get("code")
                            .and_then(|v| v.as_str())
                            .unwrap_or("error")
                            .to_string();
                        let message = error
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or(code.as_str())
                            .to_string();
                        let field = error
                            .get("field")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        Some(Err(SidecarError::Remote(IpcError { field, code, message })))
                    } else {
                        request.get("value").cloned().map(Ok)
                    };
                match (fixture_data.is_some(), spec, outcome) {
                    (true, Some(spec), Some(outcome)) => {
                        let queued = {
                            let mut m = model.borrow_mut();
                            m.apply_response(&spec, outcome);
                            m.take_queued_requests()
                        };
                        let _ = window.update(&mut cx, |view, window, cx| {
                            if !queued.is_empty() {
                                view.send_specs(cx, queued);
                            }
                            view.reconcile_frp_focus(window, cx);
                            cx.notify();
                        });
                        cx.run_until_parked();
                        let m = model.borrow();
                        ok(id, json!({
                            "seq": seq, "last_action": m.last_action, "last_error": m.last_error,
                            "audit": {"error": m.audit.error, "last_result": m.audit.last_result,
                                       "screenshot_error": m.audit.screenshot_error.as_ref().map(|e| json!({"id": e.id, "message": e.message}))},
                            "keys": {"last_result": m.keys.last_result, "error": m.keys.error},
                            "settings": {"last_result": m.settings.last_result, "error": m.settings.error},
                            "sessions": {"last_result": m.sessions.last_result, "error": m.sessions.error},
                        }))
                    }
                    (false, _, _) => err(id, "respond command is disabled outside fixture mode"),
                    (true, None, _) => err(id, format!("request not found for seq: {seq:?}")),
                    (true, _, None) => err(id, "usage: respond {\"seq\":N,\"value\":{...}} or {\"seq\":N,\"error\":{\"code\":...,\"message\":...}}"),
                }
            }
            "poll" => {
                let seq_before = model.borrow().next_request_seq;
                let specs = {
                    let mut m = model.borrow_mut();
                    m.status_poll_count = m.status_poll_count.saturating_add(1);
                    let now_ms = m.now_unix_ms();
                    m.overview_poll_requests(now_ms)
                };
                let planned = specs.iter().map(|s| s.kind.name()).collect::<Vec<_>>();
                if !specs.is_empty() {
                    let _ = window.update(&mut cx, |view, _window, cx| {
                        view.send_auto_refresh_specs(cx, specs);
                    });
                    cx.run_until_parked();
                }
                let m = model.borrow();
                let issued: Vec<Value> = m
                    .request_log
                    .iter()
                    .filter(|r| r.seq > seq_before)
                    .map(|r| json!({
                        "seq": r.seq, "method": r.method, "kind": r.kind.name(),
                        "origin": format!("{:?}", r.origin), "params": r.params,
                    }))
                    .collect();
                ok(id, json!({
                    "poll_count": m.status_poll_count,
                    "planned": planned,
                    "requests": issued,
                }))
            }
            "fixture" => {
                let mut it = arg.split_whitespace();
                let path = it.next().unwrap_or("");
                let screen = it.next().and_then(FixtureScreen::parse);
                match UiFixture::load(std::path::Path::new(path)) {
                    Ok(f) => {
                        let screen = screen.unwrap_or(FixtureScreen::Overview);
                        let m = f.build_model(screen);
                        *model.borrow_mut() = m;
                        fixture_clock = Some((f.now_unix, 0));
                        if let Some(field_key) = &f.drafts.focused_field {
                            if let Some(field) = parse_text_field(field_key) {
                                let _ = window.update(&mut cx, |view, window, cx| {
                                    view.focus_field(field, window, cx);
                                });
                            }
                        }
                        let _ = window.update(&mut cx, |_view, _window, cx| cx.notify());
                        cx.run_until_parked();
                        ok(id, json!({"fixture": f.name, "screen": screen.id(), "now_unix": f.now_unix}))
                    }
                    Err(e) => err(id, e),
                }
            }
            "theme" => match parse_pref(arg) {
                None => err(id, "usage: theme system|light|dark"),
                Some(pref) => {
                    view_update_theme(&window, &mut cx, pref);
                    cx.run_until_parked();
                    let theme_json = window_theme_json(&window, &mut cx);
                    ok(id, json!({"theme": theme_json}))
                }
            },
            "simulate-appearance" => match parse_appearance(arg) {
                None => err(id, "usage: simulate-appearance light|dark"),
                Some(appearance) => {
                    let _ = window.update(&mut cx, |view, _window, cx| {
                        view.simulate_system_appearance(appearance, cx);
                    });
                    cx.run_until_parked();
                    let theme_json = window_theme_json(&window, &mut cx);
                    ok(id, json!({"appearance": format!("{appearance:?}"), "theme": theme_json}))
                }
            },
            "open-approval" => {
                let aid = arg.trim().to_string();
                if aid.is_empty() {
                    err(id, "usage: open-approval <approval-id>")
                } else {
                    let _ = window.update(&mut cx, |view, _window, cx| {
                        view.approval_open(cx, &aid);
                    });
                    cx.run_until_parked();
                    let dialog = model.borrow().sessions.dialog.clone();
                    ok(id, json!({"approval_id": dialog.as_ref().map(|d| d.approval_id.clone()), "error": model.borrow().last_error}))
                }
            }
            "nav" => {
                let ws = match arg.trim() {
                    "overview" => Some(crate::model::Workspace::Overview),
                    "keys" => Some(crate::model::Workspace::Keys),
                    "settings" => Some(crate::model::Workspace::Settings),
                    "tunnel" => Some(crate::model::Workspace::Tunnel),
                    "history" => Some(crate::model::Workspace::History),
                    _ => None,
                };
                match ws {
                    None => err(id, "usage: nav overview|keys|settings|history"),
                    Some(ws) => {
                        let _ = window.update(&mut cx, |view, _window, cx| {
                            view.select_workspace(cx, ws);
                        });
                        cx.run_until_parked();
                        ok(id, json!({"workspace": format!("{:?}", ws)}))
                    }
                }
            }
            "focus" => match parse_text_field(arg) {
                None => err(id, format!("unknown field key: {arg}")),
                Some(field) => {
                    let _ = window.update(&mut cx, |view, window, cx| {
                        view.focus_field(field, window, cx);
                    });
                    cx.run_until_parked();
                    ok(id, json!({"focused_field": field.key()}))
                }
            },
            "focus-frp" => {
                let mut it = arg.split_whitespace();
                let index = it.next().and_then(|s| s.parse::<usize>().ok());
                let key = it.next().unwrap_or("");
                let field = FrpAddressField::ALL
                    .iter()
                    .copied()
                    .find(|f| f.key() == key);
                match (index, field) {
                    (Some(index), Some(field)) => {
                        let _ = window.update(&mut cx, |view, window, cx| {
                            view.focus_frp_address(index, field, window, cx);
                        });
                        cx.run_until_parked();
                        ok(id, json!({
                            "focused": FieldRef::FrpAddress { index, field }.key(),
                        }))
                    }
                    _ => err(id, "usage: focus-frp <index> label|host|port"),
                }
            }
            "frp-tab" => {
                let tab = FrpTabs::ALL
                    .iter()
                    .copied()
                    .find(|tab| tab.id() == arg.trim());
                match tab {
                    Some(tab) => {
                        let _ = window.update(&mut cx, |view, window, cx| {
                            view.frp_set_tab(window, cx, tab);
                        });
                        cx.run_until_parked();
                        ok(id, json!({"frp_tab": tab.id()}))
                    }
                    None => err(id, "usage: frp-tab services|clients|config"),
                }
            }
            "ime" => {
                let mut it = arg.splitn(2, ' ');
                let op = it.next().unwrap_or("").trim();
                let rest = it.next().unwrap_or("");
                let known = matches!(op, "mark" | "commit" | "unmark" | "select" | "bounds");
                if !known {
                    err(
                        id,
                        "usage: ime mark <text> | ime commit <text> | ime unmark | ime select <start_utf16> <end_utf16> | ime bounds <start_utf16> <end_utf16>",
                    )
                } else {
                    let select_range = rest
                        .split_whitespace()
                        .filter_map(|s| s.parse::<usize>().ok())
                        .collect::<Vec<_>>();
                    if (op == "select" || op == "bounds") && select_range.len() != 2 {
                        err(id, format!("usage: ime {op} <start_utf16> <end_utf16>"))
                    } else {
                        let _ = window.update(&mut cx, |view, window, cx| match op {
                            "mark" => {
                                view.replace_and_mark_text_in_range(None, rest, None, window, cx);
                            }
                            "commit" => view.replace_text_in_range(None, rest, window, cx),
                            "unmark" => view.unmark_text(window, cx),
                            "select" => {
                                view.set_selected_text_range(
                                    select_range[0]..select_range[1],
                                    window,
                                    cx,
                                );
                            }
                            _ => {}
                        });
                        cx.run_until_parked();
                        let text_input = window
                            .read_with(&cx, |view, _| view.text_input_state_json())
                            .unwrap_or(Value::Null);
                        if op == "bounds" {
                            let bounds = window
                                .read_with(&cx, |view, _| {
                                    view.ime_bounds_json(select_range[0]..select_range[1])
                                })
                                .unwrap_or(Value::Null);
                            ok(id, json!({
                                "ime": op,
                                "range": select_range,
                                "bounds": bounds,
                                "text_input": text_input,
                            }))
                        } else {
                            ok(id, json!({"ime": op, "text_input": text_input}))
                        }
                    }
                }
            }
            "message" => {
                let msg: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
                let mut background_specs = Vec::new();
                let changed = {
                    let mut m = model.borrow_mut();
                    let msg_type = msg.get("type").and_then(|v| v.as_str());
                    match msg_type {
                        Some("push_event") | Some("push_event_refresh") => {
                            let ev = crate::ipc::Event {
                                v: 1,
                                event: msg.get("event").and_then(|v| v.as_str()).unwrap_or("test.event").to_string(),
                                seq: msg.get("seq").and_then(|v| v.as_u64()).unwrap_or(0),
                                data: msg.get("data").cloned(),
                            };
                            let pushed = m.push_event(&ev);
                            if pushed && msg_type == Some("push_event_refresh") {
                                background_specs = m.background_specs_for_event(&ev);
                            }
                            pushed
                        }
                        _ => false,
                    }
                };
                if !background_specs.is_empty() {
                    let _ = window.update(&mut cx, |view, _window, cx| {
                        view.send_auto_refresh_specs(cx, background_specs);
                    });
                }
                let _ = window.update(&mut cx, |_view, _window, cx| cx.notify());
                cx.run_until_parked();
                ok(id, json!({"changed": changed}))
            }
            "hold" => {
                let v: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
                let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("old").to_string();
                match build_spec(&v) {
                    Ok(spec) => {
                        let issued = model.borrow_mut().issue_request(spec);
                        let seq = issued.seq;
                        held.borrow_mut().insert(name.clone(), issued);
                        let m = model.borrow();
                        ok(id, json!({"held": name, "seq": seq, "last_feedback_seq": m.last_feedback_seq, "next_request_seq": m.next_request_seq}))
                    }
                    Err(e) => err(id, e),
                }
            }
            "apply_held" => {
                let v: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
                let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("old");
                let spec = held.borrow_mut().remove(name);
                match spec {
                    None => err(id, format!("held spec not found: {name}")),
                    Some(spec) => {
                        let okv = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(true);
                        let result = if okv {
                            Ok(v.get("value").cloned().unwrap_or(json!({})))
                        } else {
                            let code = v.get("error_code").and_then(|x| x.as_str()).unwrap_or("stale_error").to_string();
                            let message = v.get("error_message").and_then(|x| x.as_str()).unwrap_or("stale error response").to_string();
                            Err(SidecarError::Remote(IpcError { field: None, code, message }))
                        };
                        let seq = spec.seq;
                        {
                            let mut m = model.borrow_mut();
                            m.apply_response(&spec, result);
                        }
                        let _ = window.update(&mut cx, |_view, _window, cx| cx.notify());
                        cx.run_until_parked();
                        let m = model.borrow();
                        ok(id, json!({
                            "name": name, "seq": seq,
                            "last_action": m.last_action, "last_error": m.last_error,
                            "last_feedback_seq": m.last_feedback_seq,
                            "domain_seq": m.domain_seq,
                            "overview": {"last_result": m.overview.last_result, "error": m.overview.error, "status": m.overview.status},
                            "keys": {"last_result": m.keys.last_result, "error": m.keys.error},
                            "settings": {"last_result": m.settings.last_result, "error": m.settings.error},
                            "audit": {"last_result": m.audit.last_result, "error": m.audit.error},
                            "sessions": {"last_result": m.sessions.last_result, "error": m.sessions.error},
                        }))
                    }
                }
            }
            "sidecar" => {
                let v: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
                let method = v.get("method").and_then(|x| x.as_str()).unwrap_or("");
                let params = v.get("params").cloned().unwrap_or(json!({}));
                if fixture_data.is_some() {
                    err(id, "sidecar command is disabled in fixture mode")
                } else {
                    let res = model_slot(&window, &mut cx, |view| view.slot.current()).request(method, params);
                    cx.run_until_parked();
                    match res {
                        Ok(val) => ok(id, json!({"ipc_ok": true, "result": val})),
                        Err(e) => ok(id, json!({"ipc_ok": false, "error": e.to_string()})),
                    }
                }
            }
            "quit" => {
                let _ = model_slot(&window, &mut cx, |view| view.slot.current());
                if fixture_data.is_none() {
                    let sidecar = model_slot(&window, &mut cx, |view| view.slot.current());
                    sidecar.shutdown(Duration::from_secs(3));
                }
                let _ = cx.update_window(window.into(), |_, window, _| {
                    window.refresh();
                });
                drop(tray);
                drop(instance);
                let _ = writeln!(stdout, "{}", ok(id, json!({"quit": true})));
                let _ = stdout.flush();
                std::process::exit(0);
            }
            other => err(id, format!("unknown command: {other}")),
        };
        if writeln!(stdout, "{}", response).is_err() {
            break;
        }
        let _ = stdout.flush();
    }

    // EOF cleanup
    if fixture_data.is_none() {
        let sidecar = model_slot(&window, &mut cx, |view| view.slot.current());
        sidecar.shutdown(Duration::from_secs(3));
    }
    drop(tray);
    drop(instance);
}

fn window_theme_json(window: &WindowHandle<AppView>, cx: &mut VisualTestAppContext) -> Value {
    window
        .read_with(cx, |view, _cx| {
            let icon_hints = view.icon_hints.borrow().clone();
            let palette = view.theme();
            json!({
                "palette": {
                    "bg": palette.bg,
                    "surface": palette.surface,
                    "success": palette.success,
                    "success_soft": palette.success_soft,
                    "warning": palette.warning,
                    "danger": palette.danger,
                    "text": palette.text,
                    "text_muted": palette.text_muted,
                    "text_faint": palette.text_faint,
                },
                "preference": view.theme_preference().as_str(),
                "mode": view.theme_mode().as_str(),
                "system_mode": view.system_mode().as_str(),
                "focused_field": view.focused_field.map(|f| f.key()),
"frp_focused": view.frp_focused.map(|target| match target {
                    FrpFocusTarget::Tab(tab) => format!("tab:{}", tab.id()),
                    FrpFocusTarget::ServicesHistory => "services-history".to_string(),
                    FrpFocusTarget::ClientsHistory => "clients-history".to_string(),
                }),
                "text_input": view.text_input_state_json(),
                "notifications_open": view.notifications_open,
                "notification_filter": view.notification_filter.map(|l| l.id()),
                "audit_filter_panel_open": view.audit_filter_panel_open,
                "audit_status_menu_open": view.audit_status_menu_open,
                "audit_decision_menu_open": view.audit_decision_menu_open,
                "session_confirm": view.session_confirm.map(|a| a.as_str()),
                "session_overlay": view.session_overlay.map(|o| o.as_str()),
                "audit_detail_expanded": view.audit_detail_expanded.borrow().iter().cloned().collect::<Vec<_>>(),
                "icon_hints": icon_hints,
                "appearance_notifications": view.appearance_notifications,
                "appearance_observer_registered": view.appearance_observer_registered(),
                "render_count": view.render_count,
            })
        })
        .unwrap_or_else(|_| json!({"error": "window not readable"}))
}

fn window_layout_json(window: &WindowHandle<AppView>, cx: &mut VisualTestAppContext) -> Value {
    window
        .read_with(cx, |view, _cx| {
            let offset = view.workspace_scroll.offset();
            let max_offset = view.workspace_scroll.max_offset();
            let viewport = view.workspace_scroll.bounds();
            let audit_offset = view.audit_scroll.offset();
            let audit_max = view.audit_scroll.max_offset();
            let audit_viewport = view.audit_scroll.bounds();
            let detail_offset = view.session_detail_scroll.offset();
            let detail_max = view.session_detail_scroll.max_offset();
            let detail_viewport = view.session_detail_scroll.bounds();
            let controls = view.control_bounds.borrow();
            let control_bounds: serde_json::Map<String, Value> = controls.iter().map(|(id, bounds)| {
                (id.clone(), json!({
                    "x0": bounds.left().as_f32(), "y0": bounds.top().as_f32(),
                    "x1": bounds.right().as_f32(), "y1": bounds.bottom().as_f32(),
                    "w": bounds.size.width.as_f32(), "h": bounds.size.height.as_f32(),
                }))
            }).collect();
            let host_field = FieldRef::Text(TextFieldId::SettingsHost);
            let host_input = view
                .field_geometries
                .get(&host_field)
                .map(|geometry| {
                    let text = geometry.value.clone();
                    let cursor = text_edit::clamp_boundary(
                        &text,
                        view.model.borrow().settings.form.host_cursor,
                    );
                    let caret_x = if text.is_empty() {
                        0.0
                    } else {
                        geometry.line.x_for_index(cursor).as_f32()
                    };
                    let caret_visible_x = caret_x - geometry.scroll_x.as_f32();
                    let focused = view.focused_field == Some(TextFieldId::SettingsHost);
                    let caret_bounds = focused
                        .then(|| geometry.caret_paint_bounds(cursor, geometry.bounds));
                    json!({
                        "text": text,
                        "cursor": cursor,
                        "caret_x": caret_x,
                        "caret_visible_x": caret_visible_x,
                        "scroll_x": geometry.scroll_x.as_f32(),
                        "text_width": geometry.line.width().as_f32(),
                        "view_width": geometry.bounds.size.width.as_f32(),
                        "content_x0": geometry.bounds.left().as_f32(),
                        "content_y0": geometry.bounds.top().as_f32(),
                        "content_w": geometry.bounds.size.width.as_f32(),
                        "content_h": geometry.bounds.size.height.as_f32(),
                        "line_height": geometry.line_height.as_f32(),
                        "caret_visible": focused && view.caret_visible,
                        "caret_bounds": caret_bounds.map(|b| json!({
                            "left": b.left().as_f32(),
                            "top": b.top().as_f32(),
                            "right": b.right().as_f32(),
                            "bottom": b.bottom().as_f32(),
                            "width": b.size.width.as_f32(),
                            "height": b.size.height.as_f32(),
                        })),
                    })
                });
            json!({
                "scroll": {
                    "x": offset.x.as_f32(), "y": offset.y.as_f32(),
                    "max_x": max_offset.x.as_f32(), "max_y": max_offset.y.as_f32(),
                    "left": viewport.origin.x.as_f32(), "top": viewport.origin.y.as_f32(),
                    "bottom": viewport.bottom().as_f32(),
                    "width": viewport.size.width.as_f32(),
                    "height": viewport.size.height.as_f32(),
                },
                "audit_scroll": {
                    "x": audit_offset.x.as_f32(), "y": audit_offset.y.as_f32(),
                    "max_x": audit_max.x.as_f32(), "max_y": audit_max.y.as_f32(),
                    "left": audit_viewport.origin.x.as_f32(), "top": audit_viewport.origin.y.as_f32(),
                    "bottom": audit_viewport.bottom().as_f32(),
                    "width": audit_viewport.size.width.as_f32(),
                    "height": audit_viewport.size.height.as_f32(),
                },
                "detail_scroll": {
                    "x": detail_offset.x.as_f32(), "y": detail_offset.y.as_f32(),
                    "max_x": detail_max.x.as_f32(), "max_y": detail_max.y.as_f32(),
                    "left": detail_viewport.origin.x.as_f32(), "top": detail_viewport.origin.y.as_f32(),
                    "bottom": detail_viewport.bottom().as_f32(),
                    "width": detail_viewport.size.width.as_f32(),
                    "height": detail_viewport.size.height.as_f32(),
                },
                "control_bounds": control_bounds,
                "host_input": host_input,
            })
        })
        .unwrap_or_else(|_| json!({"error": "window not readable"}))
}

fn view_update_theme(
    window: &WindowHandle<AppView>,
    cx: &mut VisualTestAppContext,
    pref: ThemePreference,
) {
    let _ = window.update(cx, |view, _window, cx| {
        view.set_theme_preference(cx, pref);
    });
}

fn model_slot<R>(
    window: &WindowHandle<AppView>,
    cx: &mut VisualTestAppContext,
    f: impl FnOnce(&AppView) -> R,
) -> R {
    window
        .read_with(cx, |view, _cx| f(view))
        .expect("window readable")
}
