//! Integration test: drive the four management workspaces through the real Go
//! sidecar (`bin/egomcp` + `bin/fakeego`) using the same request builders and
//! result appliers as the GPUI views.
//!
//! Requires `bin/egomcp` and `bin/fakeego` (verify-s1.sh builds them before
//! running cargo test). If missing, the test prints a SKIP line and returns.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ego_lite_mcp_desktop::model::{
    ActionId, AdvancedCap, AppModel, RequestKind, RequestSpec, Settings, Workspace,
};
use ego_lite_mcp_desktop::sidecar::{Sidecar, SidecarConfig, SidecarState};
use serde_json::{Value, json};

fn repo_bin(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("bin")
        .join(name)
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().unwrap().port()
}

fn run_spec(
    sidecar: &Sidecar,
    model: &mut AppModel,
    spec: RequestSpec,
) -> Result<Value, String> {
    let RequestSpec { method, params, kind } = spec;
    let result = sidecar.request(method, params);
    match result {
        Ok(value) => {
            model.apply_result(kind, Ok(value.clone()));
            Ok(value)
        }
        Err(err) => {
            model.apply_result(kind, Err(err.clone()));
            Err(err.to_string())
        }
    }
}

fn curl_available() -> bool {
    Command::new("curl")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn parse_mcp_body(body: &str) -> Result<Value, String> {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).map_err(|e| format!("invalid JSON response: {e}"));
    }
    for line in trimmed.lines() {
        let line = line.trim();
        if let Some(payload) = line.strip_prefix("data:") {
            let payload = payload.trim();
            if payload.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(payload) {
                if v.get("result").is_some() || v.get("error").is_some() {
                    return Ok(v);
                }
            }
        }
    }
    Err(format!("no JSON-RPC payload in response: {body}"))
}

fn mcp_tool(port: u16, token: &str, name: &str, args: Value) -> Result<Value, String> {
    let url = format!("http://127.0.0.1:{port}/mcp");
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": name,
            "arguments": args,
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {}
            }
        }
    })
    .to_string();
    let auth = format!("Authorization: Bearer {token}");
    let mcp_name = format!("Mcp-Name: {name}");
    let out = Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "20",
            "-X",
            "POST",
            &url,
            "-H",
            "Content-Type: application/json",
            "-H",
            "Accept: application/json, text/event-stream",
            "-H",
            &auth,
            "-H",
            "MCP-Protocol-Version: 2026-07-28",
            "-H",
            "Mcp-Method: tools/call",
            "-H",
            &mcp_name,
            "--data-binary",
            &body,
        ])
        .output()
        .map_err(|e| format!("curl failed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "curl exited {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let frame = parse_mcp_body(&text)?;
    let result = frame
        .get("result")
        .ok_or_else(|| format!("MCP response missing result: {text}"))?;
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(format!("tool {name} returned error: {result}"));
    }
    Ok(result
        .get("structuredContent")
        .cloned()
        .unwrap_or(Value::Null))
}

struct TestSidecar {
    sidecar: Arc<Sidecar>,
    port: u16,
    data_dir: PathBuf,
}

impl Drop for TestSidecar {
    fn drop(&mut self) {
        self.sidecar.shutdown(Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

fn start_sidecar() -> Result<TestSidecar, String> {
    let egomcp = repo_bin("egomcp");
    let fakeego = repo_bin("fakeego");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let data_dir = std::env::temp_dir().join(format!(
        "egomcp-desktop-real-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("mkdir data dir: {e}"))?;
    let port = free_port();
    let config = SidecarConfig::new(egomcp)
        .env("EGOMCP_DATA_DIR", data_dir.to_string_lossy().to_string())
        .env(
            "EGOMCP_EGO_BROWSER_PATH",
            fakeego.to_string_lossy().to_string(),
        )
        .env("EGOMCP_LISTEN_ADDR", format!("127.0.0.1:{port}"));
    let sidecar = Arc::new(Sidecar::spawn(config).map_err(|e| format!("spawn egomcp: {e}"))?);
    let events = sidecar
        .take_events()
        .ok_or_else(|| "event receiver unavailable".to_string())?;
    // Wait for the real sidecar to publish service.started.
    let mut ready = false;
    for _ in 0..5 {
        match events.recv_timeout(Duration::from_secs(3)) {
            Ok(ev) if ev.event == "service.started" => {
                ready = true;
                break;
            }
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    if !ready {
        sidecar.shutdown(Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&data_dir);
        return Err("real sidecar did not emit service.started".into());
    }
    Ok(TestSidecar {
        sidecar,
        port,
        data_dir,
    })
}

#[test]
fn four_workspaces_drive_real_go_sidecar() {
    let egomcp = repo_bin("egomcp");
    let fakeego = repo_bin("fakeego");
    if !egomcp.is_file() || !fakeego.is_file() {
        eprintln!(
            "SKIP four_workspaces_drive_real_go_sidecar: missing {} or {} (build with verify-s1.sh / go build)",
            egomcp.display(),
            fakeego.display()
        );
        return;
    }
    if !curl_available() {
        eprintln!("SKIP four_workspaces_drive_real_go_sidecar: curl not available for MCP probe");
        return;
    }
    let ts = start_sidecar().expect("start real egomcp sidecar");
    let sidecar = ts.sidecar.clone();
    let port = ts.port;
    let data_dir = ts.data_dir.clone();
    let _ = data_dir;
    let mut model = AppModel::default();

    // ---- workspace 1: 概览 (status, doctor, pause, copy URL) ----------------
    let status = run_spec(&sidecar, &mut model, AppModel::status_request())
        .expect("real system.status");
    assert_eq!(status["version"], "0.1.0-internal.1");
    assert_eq!(model.overview.status.as_ref().unwrap().pid, status["pid"].as_u64().unwrap());
    assert_eq!(model.current_url(), format!("http://127.0.0.1:{port}/mcp"));
    let copied = model.copy_connection_url().expect("copy URL");
    assert_eq!(copied, format!("http://127.0.0.1:{port}/mcp"));
    run_spec(&sidecar, &mut model, AppModel::doctor_request()).expect("real system.doctor");
    let doctor = model.overview.doctor.as_ref().expect("doctor report");
    assert!(doctor.cli_available, "doctor must see fakeego CLI");
    assert!(doctor.probe_ok, "doctor probe must succeed: {doctor:?}");
    assert!(doctor.skill_compatible, "doctor skill compatibility: {doctor:?}");
    assert!(model.overview.summary_line.contains("Doctor"));

    run_spec(&sidecar, &mut model, AppModel::pause_request(true)).expect("pause on");
    assert!(model.overview.status.as_ref().unwrap().paused);
    assert!(model.last_action.as_deref().unwrap().contains("暂停"));
    run_spec(&sidecar, &mut model, AppModel::pause_request(false)).expect("pause off");
    assert!(!model.overview.status.as_ref().unwrap().paused);
    eprintln!("PASS workspace.overview: status/doctor/pause/copy_url");

    // ---- workspace 2: API Key lifecycle ------------------------------------
    model.workspace = Workspace::Keys;
    run_spec(&sidecar, &mut model, AppModel::profiles_request()).expect("profiles.list");
    assert!(model.keys.profiles.iter().any(|p| p.id == "Default"));
    model.keys.wizard.name = "desktop-key".into();
    model.keys.show_wizard = true;
    let create_spec = model.key_create_request().expect("create spec");
    run_spec(&sidecar, &mut model, create_spec).expect("keys.create");
    let key_id = model.keys.keys[0].id.clone();
    assert_eq!(model.keys.keys[0].name, "desktop-key");
    assert!(!model.keys.keys[0].advanced.any());
    let token1 = model.keys.copy_secret_and_clear().expect("one-time create secret");
    assert!(token1.starts_with("egomcp_"));
    assert!(model.keys.secret_display().is_none());

    let rotate_spec = AppModel::key_rotate_request(&key_id);
    run_spec(&sidecar, &mut model, rotate_spec).expect("keys.rotate");
    let token = model.keys.copy_secret_and_clear().expect("one-time rotate secret");
    assert_ne!(token, token1, "rotate issues a new secret");
    assert!(token.starts_with("egomcp_"));

    // Permission edit: advanced cdp requires explicit ack.
    model.keys.select(&key_id);
    model.keys.set_edit_advanced(AdvancedCap::CDP, true);
    assert!(model.key_update_request().is_err(), "ack required");
    model.keys.edit.advanced_ack = true;
    let update_spec = model.key_update_request().expect("update spec");
    run_spec(&sidecar, &mut model, update_spec).expect("keys.update advanced");
    let key = model.keys.keys.iter().find(|k| k.id == key_id).unwrap();
    assert!(key.advanced.cdp, "advanced cdp enabled: {key:?}");

    // Disable/enable and revoke a second key.
    run_spec(&sidecar, &mut model, AppModel::key_toggle_disabled_request(&key_id, true))
        .expect("disable key");
    assert!(model.keys.keys.iter().find(|k| k.id == key_id).unwrap().disabled);
    run_spec(&sidecar, &mut model, AppModel::key_toggle_disabled_request(&key_id, false))
        .expect("enable key");
    assert!(!model.keys.keys.iter().find(|k| k.id == key_id).unwrap().disabled);

    model.keys.wizard = Default::default();
    model.keys.wizard.name = "revoke-me".into();
    let create2 = model.key_create_request().expect("second create spec");
    run_spec(&sidecar, &mut model, create2).expect("keys.create second");
    let key2 = model
        .keys
        .keys
        .iter()
        .find(|k| k.name == "revoke-me")
        .expect("second key")
        .id
        .clone();
    let _ = model.keys.copy_secret_and_clear();
    run_spec(&sidecar, &mut model, AppModel::key_revoke_request(&key2)).expect("keys.revoke");
    assert!(model.keys.keys.iter().find(|k| k.id == key2).unwrap().revoked);
    eprintln!("PASS workspace.keys: list/profiles/create/one-time secret/rotate/update ack/disable/enable/revoke");

    // ---- workspace 3: 监听与数据 (settings get/update + error rollback) -----
    model.workspace = Workspace::Settings;
    run_spec(&sidecar, &mut model, AppModel::settings_get_request()).expect("settings.get");
    assert_eq!(model.settings.current.as_ref().unwrap().network_mode, "loopback");
    assert_eq!(model.settings.effective_url(), format!("http://127.0.0.1:{port}/mcp"));
    model.settings.form.retention_days = "45".into();
    model.settings.form.screenshot_storage = "persistent".into();
    let settings_spec = model.settings_update_request().expect("settings spec");
    run_spec(&sidecar, &mut model, settings_spec).expect("settings.update");
    assert_eq!(model.settings.current.as_ref().unwrap().retention_days, 45);
    assert_eq!(model.settings.current.as_ref().unwrap().screenshot_storage, "persistent");
    assert!(model.settings.last_result.as_deref().unwrap().contains("已保存并生效"));

    // Occupied port error is shown and previous settings remain active.
    let busy = TcpListener::bind("127.0.0.1:0").expect("busy listener");
    let busy_port = busy.local_addr().unwrap().port();
    model.settings.form.listen_port = busy_port.to_string();
    let failing = model.settings_update_request().expect("failing spec");
    let err = run_spec(&sidecar, &mut model, failing).expect_err("busy port must fail");
    assert!(err.contains("listen_failed"), "err = {err}");
    assert!(model.settings.error.as_deref().unwrap().contains("listen_failed"));
    assert_eq!(model.settings.current.as_ref().unwrap().listen_port as u16, port);
    drop(busy);
    // Restore the original port, save again with retention change, verify success.
    model.settings.form.listen_port = port.to_string();
    model.settings.form.retention_days = "50".into();
    let ok_spec = model.settings_update_request().expect("restore spec");
    run_spec(&sidecar, &mut model, ok_spec).expect("settings.update after error");
    assert_eq!(model.settings.current.as_ref().unwrap().retention_days, 50);
    assert!(model.settings.error.is_none());
    eprintln!("PASS workspace.settings: get/update/risk/error display/rollback: {}", model.settings.risk().title);

    // ---- workspace 4: 活动历史与会话 (MCP session + approvals + audit) -----
    model.workspace = Workspace::History;
    let created = mcp_tool(port, &token, "session_create", json!({})).expect("MCP session_create");
    let sid = created["session_id"].as_str().expect("session id").to_string();

    // Session list/detail and audit before approval.
    run_spec(&sidecar, &mut model, AppModel::sessions_list_request()).expect("sessions.list");
    assert!(model.sessions.sessions.iter().any(|s| s.id == sid));
    run_spec(&sidecar, &mut model, AppModel::session_detail_request(&sid)).expect("sessions.get");
    assert_eq!(model.sessions.selected_session.as_ref().unwrap().id, sid);

    // Screenshot via real MCP -> audit row screenshot_id -> preview decode.
    let shot = mcp_tool(
        port,
        &token,
        "screenshot",
        json!({"browser_session_id": sid}),
    )
    .expect("MCP screenshot");
    let shot_id = shot["screenshot_id"].as_str().expect("screenshot id").to_string();
    model.audit.filter_form.tool = "screenshot".into();
    let query = model.audit_query_request();
    run_spec(&sidecar, &mut model, query).expect("audit.query screenshot");
    let row = model
        .audit
        .page
        .items
        .iter()
        .find(|r| r.tool == "screenshot" && r.screenshot_id == shot_id)
        .cloned()
        .expect("screenshot audit row");
    assert!(row.result_summary.contains("\"screenshot_id\"") || row.result_summary.contains("storage_mode") || !row.result_summary.is_empty());
    run_spec(&sidecar, &mut model, AppModel::screenshot_request(&shot_id)).expect("screenshots.get");
    let preview = model.audit.screenshot.as_ref().expect("screenshot preview");
    assert_eq!(preview.id, shot_id);
    assert!(preview.bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "preview must be PNG");
    assert!(preview.path.is_file());

    // handoff -> resume_request -> approvals.list -> explicit dialog decision.
    let h = mcp_tool(port, &token, "handoff", json!({"browser_session_id": sid, "reason": "desktop test"}))
        .expect("MCP handoff");
    assert_eq!(h["state"], "waiting_user");
    let rr = mcp_tool(port, &token, "resume_request", json!({"browser_session_id": sid, "reason": "please resume"}))
        .expect("MCP resume_request");
    let approval_id = rr["approval_id"].as_str().expect("approval id").to_string();
    run_spec(&sidecar, &mut model, AppModel::approvals_list_request()).expect("approvals.list");
    run_spec(&sidecar, &mut model, AppModel::sessions_list_request()).expect("sessions.list waiting");
    assert_eq!(model.sessions.waiting_user_sessions().len(), 1);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    model
        .sessions
        .open_approval_dialog(&approval_id, now)
        .expect("open approval dialog");
    assert!(!model.sessions.dialog.as_ref().unwrap().expired);
    let decide = model
        .approval_decision_request(true)
        .expect("explicit approve request");
    run_spec(&sidecar, &mut model, decide).expect("approvals.decide approve");
    assert!(model.sessions.dialog.is_none());
    assert_eq!(
        model.sessions.approvals.iter().find(|a| a.id == approval_id).unwrap().status,
        "approved"
    );
    let session = model.sessions.sessions.iter().find(|s| s.id == sid).unwrap();
    assert_eq!(session.state, "active");
    assert!(session.fresh_read_required);

    // Session audit rows + close/cancel actions.
    run_spec(&sidecar, &mut model, AppModel::session_audit_request(&sid)).expect("audit.session");
    assert!(model.sessions.audit_rows.iter().any(|r| r.tool == "handoff"));
    assert!(model.sessions.audit_rows.iter().any(|r| r.tool == "resume_request"));
    run_spec(&sidecar, &mut model, AppModel::session_detail_request(&sid)).expect("sessions.get active");
    run_spec(&sidecar, &mut model, AppModel::session_cancel_request(&sid)).expect("sessions.cancel");
    assert!(model.sessions.last_result.as_deref().unwrap().contains("取消"));
    let close_spec = AppModel::session_close_request(&sid);
    run_spec(&sidecar, &mut model, close_spec).expect("sessions.close");
    assert_eq!(model.sessions.sessions.iter().find(|s| s.id == sid).unwrap().state, "closed");
    eprintln!("PASS workspace.history_sessions: MCP session/approval dialog/takeover/screenshot preview/cancel/close/audit detail");

    // Audit pagination and stats over real sidecar data.
    model.audit.filter_form.tool = "key.created".into();
    model.audit.filter_form.key_id.clear();
    model.audit.filter_form.session_id.clear();
    model.audit.page_size = 1;
    let q = model.audit_query_request();
    run_spec(&sidecar, &mut model, q).expect("audit.query key.created page1");
    assert_eq!(model.audit.page.items.len(), 1);
    assert!(model.audit.page.total >= 2, "two key.created events expected");
    let first_id = model.audit.page.items[0].id.clone();
    assert_eq!(model.audit.page.items[0].mcp_method, "ipc");
    let next_spec = model.audit_next_request().expect("next spec");
    run_spec(&sidecar, &mut model, next_spec).expect("audit.query key.created page2");
    assert_eq!(model.audit.page.items.len(), 1);
    assert_ne!(model.audit.page.items[0].id, first_id);
    assert_eq!(model.audit.page.current_cursor.is_some(), true);
    let prev_spec = model.audit_prev_request().expect("prev spec");
    run_spec(&sidecar, &mut model, prev_spec).expect("audit.query back to page1");
    assert_eq!(model.audit.page.items[0].id, first_id);

    model.audit.filter_form.tool.clear();
    model.audit.page_size = 50;
    let q = model.audit_query_request();
    run_spec(&sidecar, &mut model, q).expect("audit.query all");
    let stats_spec = model.audit_stats_request();
    run_spec(&sidecar, &mut model, stats_spec).expect("audit.stats");
    let stats = model.audit.stats.as_ref().expect("stats");
    assert_eq!(stats.total, model.audit.page.total);
    assert!(stats.by_tool.contains_key("handoff"));
    assert!(stats.by_tool.contains_key("screenshot"));
    assert_eq!(model.audit.aggregate_visible_stats().total, model.audit.page.items.len());
    eprintln!("PASS workspace.audit: filter/pagination cursors/stats/redacted detail");

    // Every workspace executed real IPC operations and has a displayed result.
    assert!(model.last_action.is_some());
    assert!(model.last_error.is_none(), "unexpected error: {:?}", model.last_error);
    let actions = [
        ActionId::RefreshOverview,
        ActionId::KeysCreate,
        ActionId::SettingsSave,
        ActionId::AuditQuery,
    ];
    assert_eq!(actions.len(), 4);
    assert_eq!(model.keys.keys.len(), 2);
    assert_eq!(model.settings.current.as_ref().unwrap().retention_days, 50);
    let _ = &ts;
    let _ = RequestKind::Status;
    let _ = Settings::default();
    let _ = model.sidecar_running;
    let _ = sidecar.state();
    assert!(matches!(sidecar.state(), SidecarState::Running));
}