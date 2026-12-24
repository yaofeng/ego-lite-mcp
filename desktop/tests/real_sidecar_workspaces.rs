//! Integration test: drive the four management workspaces through the real Go
//! sidecar (`bin/egomcp` + `bin/fakeego`, `.exe` on Windows) using the same
//! request builders and result appliers as the GPUI views.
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
use ego_lite_mcp_desktop::ipc::{Event, IpcError};
use ego_lite_mcp_desktop::notifications::NotificationLevel;
use ego_lite_mcp_desktop::sidecar::{Sidecar, SidecarConfig, SidecarError, SidecarState};
use serde_json::{Value, json};

fn repo_bin(name: &str) -> PathBuf {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("bin")
        .join(file)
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
    let spec = model.issue_request(spec);
    let method = spec.method;
    let params = spec.params.clone();
    let timeout = spec.request_timeout();
    let result = sidecar.request_timeout(method, params, timeout);
    match result {
        Ok(value) => {
            model.apply_response(&spec, Ok(value.clone()));
            Ok(value)
        }
        Err(err) => {
            model.apply_response(&spec, Err(err.clone()));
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
    events: std::sync::mpsc::Receiver<Event>,
}

/// Drain real sidecar events into the desktop model and execute the same
/// event -> background refresh mapping used by the GPUI app. Returns the
/// event names observed. Stops after a short idle period (250ms).
fn drain_events(ts: &TestSidecar, model: &mut AppModel, sidecar: &Sidecar) -> Vec<String> {
    let mut names = Vec::new();
    loop {
        match ts.events.recv_timeout(Duration::from_millis(250)) {
            Ok(ev) => {
                names.push(ev.event.clone());
                let pushed = model.push_event(&ev);
                if pushed {
                    let specs = model.background_specs_for_event(&ev);
                    for spec in specs {
                        let _ = run_spec(sidecar, model, spec);
                    }
                }
            }
            Err(_) => break,
        }
    }
    names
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
        .env("EGOMCP_LISTEN_ADDR", format!("127.0.0.1:{port}"))
        .env(
            "FAKEGO_PROFILES_STATE",
            data_dir.join("fakeego-profiles.json").to_string_lossy().to_string(),
        )
        .env("FAKEGO_PROFILE_CREATED_ID", "profile-created-9");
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
        events,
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
    let expected_version = std::env::var("EGOMCP_EXPECT_SIDECAR_VERSION")
        .or_else(|_| std::env::var("EGOMCP_EXPECT_BUILD_VERSION"))
        .unwrap_or_else(|_| ego_lite_mcp_desktop::build_info::VERSION.to_string());
    assert_eq!(status["version"], expected_version.as_str());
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

    // Profile creation: profiles.create returns {id,name}, the refreshed live
    // list contains it, and a Key submitted via the form flow binds to that ID.
    let created = run_spec(&sidecar, &mut model, AppModel::profile_create_request("QA Profile"))
        .expect("profiles.create");
    let created_id = created["id"].as_str().expect("created profile id").to_string();
    assert_eq!(created_id, "profile-created-9", "runtime-returned ID is preserved, not the name");
    assert_eq!(created["name"], "QA Profile");
    run_spec(&sidecar, &mut model, AppModel::profiles_request()).expect("profiles.list refresh");
    assert!(model.keys.profiles.iter().any(|p| p.id == created_id));
    model.keys.wizard = Default::default();
    model.keys.wizard.name = "profile-key".into();
    model.keys.wizard.profile = created_id.clone();
    model.submit_key_create();
    let queued = model.take_queued_requests();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].method, "keys.create");
    assert_eq!(queued[0].params["profile"], created_id);
    run_spec(&sidecar, &mut model, queued.into_iter().next().unwrap())
        .expect("keys.create with created profile");
    let profile_key = model
        .keys
        .keys
        .iter()
        .find(|k| k.name == "profile-key")
        .expect("profile key");
    assert_eq!(profile_key.profile, created_id);
    let _ = model.keys.copy_secret_and_clear();
    eprintln!("PASS workspace.keys: list/profiles/create/profile.create/one-time secret/rotate/update ack/disable/enable/revoke");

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

    // reverse_proxy requires an explicit persisted external HTTPS URL; the
    // sidecar returns it as the client-facing url while local_url stays local.
    model.settings.form.network_mode = "reverse_proxy".into();
    model.settings.form.listen_host = "127.0.0.1".into();
    model.settings.form.external_url = "https://mcp.example.test/mcp".into();
    let reverse_spec = model.settings_update_request().expect("reverse_proxy spec");
    run_spec(&sidecar, &mut model, reverse_spec).expect("settings.update reverse_proxy");
    assert_eq!(model.settings.effective_url(), "https://mcp.example.test/mcp");
    assert_eq!(model.current_url(), "https://mcp.example.test/mcp");
    assert_eq!(model.settings.local_url, format!("http://127.0.0.1:{port}/mcp"));
    assert_eq!(model.settings.current.as_ref().unwrap().external_url, "https://mcp.example.test/mcp");
    // Missing external_url is rejected by the sidecar in reverse_proxy mode.
    model.settings.form.external_url.clear();
    let missing_url = model.settings_update_request().expect_err("missing external_url");
    assert!(missing_url.contains("external_url_required"), "{missing_url}");
    // Restore loopback for the remaining MCP checks.
    model.settings.form.network_mode = "loopback".into();
    model.settings.form.external_url.clear();
    model.settings.form.allowed_hosts.clear();
    model.settings.form.allowed_origins.clear();
    let restore_spec = model.settings_update_request().expect("restore loopback spec");
    run_spec(&sidecar, &mut model, restore_spec).expect("settings.update loopback");
    assert_eq!(model.settings.effective_url(), format!("http://127.0.0.1:{port}/mcp"));
    eprintln!("PASS workspace.settings: get/update/risk/error display/rollback/external_url: {}", model.settings.risk().title);

    // ---- workspace 4: 内网穿透 (draft/apply/token once/start/stop) ----------
    model.workspace = Workspace::Tunnel;
    run_spec(&sidecar, &mut model, AppModel::frp_get_request()).expect("frp.get");
    assert_eq!(model.frp.status_label(), "未启用");
    let frp_listen_port = free_port();
    let external_port = if frp_listen_port == 17000 { 17001 } else { 17000 };
    {
        let frp = &mut model.frp;
        frp.form.listen_host = "127.0.0.1".into();
        frp.form.listen_port = frp_listen_port.to_string();
        frp.form.proxy_bind_host = "127.0.0.1".into();
        frp.form.allowed_ports = "6100-6110".into();
        frp.form.http_port.clear();
        frp.form.https_port.clear();
        frp.form.tls_force = true;
        frp.add_address();
        frp.form.external_addresses[0].label = "主入口".into();
        frp.form.external_addresses[0].host = "frp.example.com".into();
        frp.form.external_addresses[0].port = external_port.to_string();
        frp.form.external_addresses[0].enabled = true;
        frp.on_form_edited();
    }
    let save_spec = model.frp_save_draft_request().expect("frp.save_draft spec");
    let saved = run_spec(&sidecar, &mut model, save_spec).expect("frp.save_draft");
    assert!(!saved.to_string().contains("egofrp_"), "state must not expose token plaintext");
    assert!(!model.frp.token_configured);
    assert!(model.frp.applied.is_none());
    assert_eq!(model.frp.form.external_addresses.len(), 1);

    let gen_spec = model.issue_request(AppModel::frp_generate_token_request());
    let gen_res = sidecar
        .request(gen_spec.method, gen_spec.params.clone())
        .expect("frp.generate_token");
    let generated_token = gen_res["token"].as_str().expect("one-time token").to_string();
    assert!(generated_token.starts_with("egofrp_"));
    assert!(!gen_res["state"].to_string().contains(&generated_token), "state payload must be redacted");
    model.apply_response(&gen_spec, Ok(gen_res));
    assert_eq!(model.frp.one_time_token.as_deref(), Some(generated_token.as_str()));
    assert!(model.frp.token_configured);
    assert!(model.frp.token_masked.contains('•'));
    assert!(model.frp.take_one_time_token().is_some());
    assert!(model.frp.one_time_token.is_none());

    // Local validation rejects duplicate ports and localizes the field.
    model.frp.form.http_port = frp_listen_port.to_string();
    model.frp.on_form_edited();
    let local_conflict = model.frp_apply_request(false).expect_err("duplicate port rejected locally");
    assert_eq!(local_conflict.field, "http_port");
    model.frp.form.http_port.clear();
    model.frp.on_form_edited();

    // Server-side bind conflict (port occupied by another process) keeps the
    // draft/form and comes back with a field-localized sidecar error.
    let busy = TcpListener::bind("127.0.0.1:0").expect("busy listener");
    let busy_port = busy.local_addr().unwrap().port();
    if busy_port == 17000 || busy_port == 17001 || (6100..=6110).contains(&busy_port) {
        drop(busy);
    } else {
        model.frp.form.listen_port = busy_port.to_string();
        model.frp.on_form_edited();
        let busy_spec = model.frp_apply_request(true).expect("busy spec");
        let busy_err = run_spec(&sidecar, &mut model, busy_spec).expect_err("busy port must fail");
        assert!(busy_err.contains("frp_port_in_use") || busy_err.contains("已被占用"), "{busy_err}");
        assert_eq!(model.frp.error_field.as_deref(), Some("listen_port"));
        assert_eq!(model.frp.form.listen_port, busy_port.to_string());
        assert!(model.frp.applied.is_none());
        drop(busy);
        model.frp.form.listen_port = frp_listen_port.to_string();
        model.frp.on_form_edited();
    }

    let apply_spec = model.frp_apply_request(true).expect("frp.apply spec");
    let applied = run_spec(&sidecar, &mut model, apply_spec).expect("frp.apply start");
    assert_eq!(applied["state"]["running"], true, "frps should start: {applied}");
    assert_eq!(model.frp.status_label(), "运行中");
    assert_eq!(model.frp.applied.as_ref().map(|c| c.external_addresses.len()), Some(1));
    assert!(model.frp.state_last_error.is_empty());

    // Running apply with an occupied access listen port: frp.apply must return
    // field=listen_port so the desktop places the reason under that field,
    // keep the previous applied config and the edited draft, emit exactly one
    // readable error notification, and fold the matching state last_error
    // instead of duplicating the banner. Restore-and-start must recover the
    // previous config and clear all error state.
    let running_busy = loop {
        let listener = TcpListener::bind("127.0.0.1:0").expect("running busy listener");
        let port = listener.local_addr().unwrap().port();
        if port != frp_listen_port
            && port != 17000
            && port != 17001
            && !(6100..=6110).contains(&port)
        {
            break listener;
        }
    };
    let running_busy_port = running_busy.local_addr().unwrap().port();
    let frp_listen_port_u32 = u32::from(frp_listen_port);
    let running_busy_port_u32 = u32::from(running_busy_port);
    let errors_before = model
        .notifications
        .items
        .iter()
        .filter(|n| n.level == NotificationLevel::Error)
        .count();
    model.frp.form.listen_port = running_busy_port.to_string();
    model.frp.on_form_edited();
    let running_busy_spec = model.frp_apply_request(true).expect("running busy spec");
    let running_busy_err = run_spec(&sidecar, &mut model, running_busy_spec)
        .expect_err("running apply on busy port must fail");
    assert!(running_busy_err.contains("frp_apply_failed"), "{running_busy_err}");
    assert_eq!(model.frp.error_field.as_deref(), Some("listen_port"));
    let primary = model.frp.error.clone().expect("primary apply error");
    assert!(primary.contains(&running_busy_port.to_string()), "{primary}");
    assert!(
        primary.contains("listen_port") || primary.contains("已被占用"),
        "scope error to the listening port: {primary}"
    );
    assert!(!primary.contains("frp_apply_failed"), "{primary}");
    assert_eq!(model.frp.error_for("listen_port").map(str::to_string), Some(primary.clone()));
    assert_eq!(model.frp.form.listen_port, running_busy_port.to_string());
    assert_eq!(
        model.frp.applied.as_ref().map(|c| c.listen_port),
        Some(frp_listen_port_u32),
        "failed running apply must keep the previous applied config"
    );
    let errors_after = model
        .notifications
        .items
        .iter()
        .filter(|n| n.level == NotificationLevel::Error)
        .count();
    assert_eq!(errors_after, errors_before + 1, "one error notification for failed apply");
    let latest = model.notifications.items.first().expect("latest notification");
    assert_eq!(latest.level, NotificationLevel::Error);
    assert!(latest.body.contains(&running_busy_port.to_string()), "{}", latest.body);
    assert!(!latest.body.contains("frp_apply_failed"), "{}", latest.body);

    // Sidecar emits frp.updated after failure; the background frp.get
    // applies status/last_error without replacing the user's field error.
    let _ = drain_events(&ts, &mut model, &sidecar);
    assert_eq!(model.frp.status_label(), "启动失败");
    assert!(!model.frp.state_last_error.trim().is_empty());
    assert!(
        model.frp.state_last_error.contains(&running_busy_port.to_string()),
        "state last_error: {}",
        model.frp.state_last_error
    );
    assert_eq!(model.frp.error.as_deref(), Some(primary.as_str()));
    assert_eq!(model.frp.error_field.as_deref(), Some("listen_port"));
    let folded = model.frp.display_error().expect("merged error");
    assert_eq!(folded, primary);
    assert!(
        !folded.contains("最近错误"),
        "duplicate state error must be folded into one banner: {folded}"
    );
    assert_eq!(
        model
            .notifications
            .items
            .iter()
            .filter(|n| n.level == NotificationLevel::Error)
            .count(),
        errors_before + 1,
        "background refresh must not add a duplicate error notification"
    );
    assert_eq!(
        model.frp.applied.as_ref().map(|c| c.listen_port),
        Some(frp_listen_port_u32),
        "failed apply state must retain previous applied config"
    );
    assert_eq!(model.frp.draft.listen_port, running_busy_port_u32);
    assert_eq!(model.frp.form.listen_port, running_busy_port.to_string());

    let restore_spec = AppModel::frp_restore_and_start_request();
    let restored = run_spec(&sidecar, &mut model, restore_spec)
        .expect("frp.restore_and_start after running apply failure");
    assert_eq!(restored["state"]["running"], true, "{restored}");
    assert_eq!(model.frp.status_label(), "运行中");
    assert_eq!(
        model.frp.applied.as_ref().map(|c| c.listen_port),
        Some(frp_listen_port_u32)
    );
    assert_eq!(model.frp.draft.listen_port, frp_listen_port_u32);
    assert_eq!(model.frp.form.listen_port, frp_listen_port.to_string());
    assert!(!model.frp.form_dirty);
    assert!(model.frp.error.is_none());
    assert_eq!(model.frp.error_field, None);
    assert!(model.frp.state_last_error.is_empty(), "{}", model.frp.state_last_error);
    assert_eq!(model.frp.display_error(), None);
    drop(running_busy);

    let stop_spec = AppModel::frp_stop_request();
    let stopped = run_spec(&sidecar, &mut model, stop_spec).expect("frp.stop");
    assert_eq!(stopped["state"]["running"], false);
    assert!(!model.frp.running);
    assert_eq!(model.frp.status_label(), "已停止");
    eprintln!("PASS workspace.tunnel: frp.get/save_draft/token once/field error/apply+start/running apply field+restore+dedupe/stop");

    // ---- workspace 5: 活动历史与会话 (MCP session + approvals + audit) -----
    model.workspace = Workspace::History;
    let created = mcp_tool(port, &token, "session_create", json!({})).expect("MCP session_create");
    let sid = created["session_id"].as_str().expect("session id").to_string();
    let created_events = drain_events(&ts, &mut model, &sidecar);
    assert!(
        created_events.iter().any(|name| name == "audit.updated"),
        "MCP session_create must emit audit.updated: {created_events:?}"
    );
    assert!(
        model.audit.page.items.iter().any(|r| r.tool == "session_create"),
        "audit.updated background refresh must surface the new request: {:?}",
        model.audit.page.items.iter().map(|r| &r.tool).collect::<Vec<_>>()
    );
    assert!(
        model.sessions.sessions.iter().any(|s| s.id == sid && s.state == "active"),
        "MCP session_create must auto-sync desktop session list: {:?}",
        model.sessions.sessions
    );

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
    assert!(model.audit.screenshot_error_for(&shot_id).is_none());
    let preview = model.audit.screenshot.as_ref().expect("screenshot preview");
    assert_eq!(preview.id, shot_id);
    assert!(preview.bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "preview must be PNG");
    assert!(preview.path.is_file());
    let preview_path = preview.path.clone();
    let preview_bytes = preview.bytes.clone();
    let persisted_file = data_dir.join("screenshots").join(format!("{shot_id}.png"));
    assert!(
        persisted_file.is_file(),
        "persistent screenshot file must exist at {}",
        persisted_file.display()
    );

    // Existing history records keep loading while the original file exists,
    // and an automatic History refresh must keep the opened preview, selected
    // row and unsubmitted filter draft intact without raising notifications.
    model.audit.select(&row.id);
    model.audit.filter_form.tool = "draft-after-preview".into();
    let notifications_before_refresh = model.notifications.items.len();
    let action_before_refresh = model.last_action.clone();
    for spec in model.history_refresh_requests() {
        run_spec(&sidecar, &mut model, spec).expect("background history refresh");
    }
    assert_eq!(model.audit.selected_id.as_deref(), Some(row.id.as_str()));
    assert_eq!(model.audit.filter_form.tool, "draft-after-preview");
    assert_eq!(model.audit.filter.tool, "screenshot");
    assert!(model
        .audit
        .page
        .items
        .iter()
        .any(|r| r.id == row.id && r.screenshot_id == shot_id));
    let after_refresh = model.audit.screenshot.as_ref().expect("preview survives refresh");
    assert_eq!(after_refresh.id, shot_id);
    assert_eq!(after_refresh.path, preview_path);
    assert_eq!(after_refresh.bytes, preview_bytes);
    assert!(after_refresh.path.is_file());
    assert_eq!(model.notifications.items.len(), notifications_before_refresh);
    assert_eq!(model.last_action, action_before_refresh);
    // The original file is still readable for this existing record.
    run_spec(&sidecar, &mut model, AppModel::screenshot_request(&shot_id))
        .expect("screenshots.get after refresh with original present");
    // Session detail shares the same audit preview state and keeps its own
    // audit rows for the screenshot record.
    run_spec(&sidecar, &mut model, AppModel::session_audit_request(&sid))
        .expect("audit.session screenshot");
    assert!(model
        .sessions
        .audit_rows
        .iter()
        .any(|r| r.id == row.id && r.screenshot_id == shot_id));

    // Once the original file is gone, the real sidecar returns
    // screenshot_not_found; the desktop clears the old preview for that
    // screenshot, keeps the error inline on the record, leaves the row and its
    // other actions available, and raises no toast or page-level error banner.
    std::fs::remove_file(&persisted_file).expect("remove persistent screenshot original");
    let notifications_before_missing = model.notifications.items.len();
    let action_before_missing = model.last_action.clone();
    let missing_err = run_spec(&sidecar, &mut model, AppModel::screenshot_request(&shot_id))
        .expect_err("missing original must fail screenshots.get");
    assert!(missing_err.contains("screenshot_not_found"), "err = {missing_err}");
    assert!(
        model.audit.screenshot.is_none(),
        "reloading a deleted original must clear that screenshot's old preview"
    );
    let inline = model
        .audit
        .screenshot_error_for(&shot_id)
        .expect("inline screenshot error for missing original");
    assert!(inline.contains("截图原图已不存在"), "{inline}");
    assert!(model.audit.error.is_none(), "missing screenshot must not set page banner");
    assert_eq!(
        model.notifications.items.len(),
        notifications_before_missing,
        "missing screenshot must not add a notification"
    );
    assert_eq!(model.last_action, action_before_missing);
    assert!(
        !model.notifications.items.iter().any(|n| n.body.contains("screenshot_not_found")),
        "screenshot_not_found must not appear in notifications"
    );
    assert_eq!(model.audit.selected_id.as_deref(), Some(row.id.as_str()));
    assert!(model
        .audit
        .page
        .items
        .iter()
        .any(|r| r.id == row.id && r.screenshot_id == shot_id && r.tool == "screenshot"));
    assert!(model
        .sessions
        .audit_rows
        .iter()
        .any(|r| r.id == row.id && r.screenshot_id == shot_id));
    let _ = std::fs::remove_file(&preview_path);

    // handoff -> resume_request -> approvals.list -> explicit dialog decision.
    let h = mcp_tool(port, &token, "handoff", json!({"browser_session_id": sid, "reason": "desktop test"}))
        .expect("MCP handoff");
    assert_eq!(h["state"], "waiting_user");
    // Remote MCP handoff auto-syncs desktop session list/detail via events.
    let _ = drain_events(&ts, &mut model, &sidecar);
    assert_eq!(
        model.sessions.sessions.iter().find(|s| s.id == sid).map(|s| s.state.as_str()),
        Some("waiting_user"),
        "MCP handoff must auto-sync desktop session list"
    );
    assert_eq!(
        model.sessions.selected_session.as_ref().map(|s| s.state.as_str()),
        Some("waiting_user"),
        "MCP handoff must auto-sync selected session detail"
    );
    let rr = mcp_tool(port, &token, "resume_request", json!({"browser_session_id": sid, "reason": "please resume"}))
        .expect("MCP resume_request");
    let approval_id = rr["approval_id"].as_str().expect("approval id").to_string();
    let _ = drain_events(&ts, &mut model, &sidecar);
    assert!(
        model.sessions.pending_approvals().iter().any(|a| a.id == approval_id),
        "MCP resume_request must auto-sync desktop pending approval: {:?}",
        model.sessions.approvals
    );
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
    let approve_feedback = model.last_action.clone().expect("approve feedback");
    assert!(approve_feedback.contains("已授权恢复"), "{approve_feedback}");
    let ev_names = drain_events(&ts, &mut model, &sidecar);
    assert!(ev_names.iter().any(|n| n == "approval.decided"), "{ev_names:?}");
    assert_eq!(
        model.last_action.as_deref(),
        Some(approve_feedback.as_str()),
        "background approval events must not overwrite the user decision feedback"
    );
    assert_eq!(
        model.sessions.last_result.as_deref(),
        Some(approve_feedback.as_str()),
        "background session refresh must not overwrite sessions.last_result"
    );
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
    let close_feedback = model.last_action.clone().expect("close feedback");
    assert!(close_feedback.contains("已关闭会话"), "{close_feedback}");
    let _ = drain_events(&ts, &mut model, &sidecar);
    assert_eq!(
        model.last_action.as_deref(),
        Some(close_feedback.as_str()),
        "event refresh must not overwrite close feedback"
    );
    assert_eq!(model.sessions.sessions.iter().find(|s| s.id == sid).unwrap().state, "closed");

    // ---- Real MCP remote close -> desktop auto-sync (list/detail/approvals/dialog) ----
    let created2 = mcp_tool(port, &token, "session_create", json!({})).expect("second session_create");
    let sid2 = created2["session_id"].as_str().expect("second session id").to_string();
    let _ = drain_events(&ts, &mut model, &sidecar);
    assert!(model.sessions.sessions.iter().any(|s| s.id == sid2 && s.state == "active"));
    // Transient failure followed by real success must clear the stale failure
    // banner and preserve the previous explicit feedback (same order as the
    // fixture placeholder-sidecar error + deterministic respond path).
    let failed_detail = model.issue_request(AppModel::session_detail_request(&sid2));
    model.apply_response(
        &failed_detail,
        Err(SidecarError::Remote(IpcError {
            field: None,
            code: "sidecar_unavailable".into(),
            message: "sidecar is not running".into(),
        })),
    );
    assert!(model.last_action_is_error);
    assert!(model.last_error.is_some());
    assert!(model.last_action.as_deref().unwrap().contains("操作失败"));
    // User selects the second session (explicit detail load).
    run_spec(&sidecar, &mut model, AppModel::session_detail_request(&sid2)).expect("select second session");
    assert_eq!(model.last_error, None);
    assert!(!model.last_action_is_error);
    // Detail load updates the inline blue result inside the detail page but
    // must not raise a duplicate global green banner or overwrite prior
    // global feedback.
    assert_eq!(
        model.sessions.last_result.as_deref(),
        Some("已加载会话详情"),
        "detail response keeps the inline session result"
    );
    let select_feedback = model.last_action.clone().expect("prior feedback preserved");
    assert_eq!(
        select_feedback, close_feedback,
        "detail load must not raise a global last_action banner"
    );
    assert_eq!(model.sessions.selected_session_id.as_deref(), Some(sid2.as_str()));
    // Remote handoff -> selected session detail auto-syncs to waiting_user.
    let h2 = mcp_tool(port, &token, "handoff", json!({"browser_session_id": sid2, "reason": "remote close test"}))
        .expect("second handoff");
    assert_eq!(h2["state"], "waiting_user");
    let ev = drain_events(&ts, &mut model, &sidecar);
    assert!(ev.iter().any(|n| n == "session.updated"), "{ev:?}");
    assert_eq!(
        model.sessions.sessions.iter().find(|s| s.id == sid2).unwrap().state,
        "waiting_user"
    );
    assert_eq!(
        model.sessions.selected_session.as_ref().map(|s| s.state.as_str()),
        Some("waiting_user")
    );
    assert_eq!(model.last_action.as_deref(), Some(select_feedback.as_str()));
    // Remote resume_request -> pending approval auto-syncs.
    let rr2 = mcp_tool(port, &token, "resume_request", json!({"browser_session_id": sid2, "reason": "remote approval"}))
        .expect("second resume_request");
    let appr2 = rr2["approval_id"].as_str().expect("second approval id").to_string();
    let ev = drain_events(&ts, &mut model, &sidecar);
    assert!(ev.iter().any(|n| n == "approval.created"), "{ev:?}");
    assert!(
        model.sessions.pending_approvals().iter().any(|a| a.id == appr2),
        "remote resume_request must auto-sync pending approvals: {:?}",
        model.sessions.approvals
    );
    assert_eq!(model.last_action.as_deref(), Some(select_feedback.as_str()));
    // Open the approval dialog, then close the session remotely via MCP.
    let now2 = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    model.sessions.open_approval_dialog(&appr2, now2).expect("open second approval dialog");
    assert!(model.sessions.dialog.is_some());
    let remote_close = mcp_tool(port, &token, "session_close", json!({"browser_session_id": sid2}))
        .expect("remote MCP session_close");
    assert_eq!(remote_close["state"], "closed");
    let ev = drain_events(&ts, &mut model, &sidecar);
    assert!(ev.iter().any(|n| n == "session.updated"), "{ev:?}");
    let s2rec = model
        .sessions
        .sessions
        .iter()
        .find(|s| s.id == sid2)
        .expect("second session in list");
    assert_eq!(
        s2rec.state, "closed",
        "remote MCP close must auto-sync desktop session list"
    );
    assert_eq!(
        s2rec.ownership, "agentDelegatedToUser",
        "closing must preserve the real browser ownership record"
    );
    assert!(
        !s2rec.is_waiting_user(),
        "closed session with stale user ownership must not be treated as waiting_user"
    );
    assert_eq!(s2rec.waiting_indicator(), None, "closed row highlight must be cleared");
    let s2detail = model
        .sessions
        .selected_session
        .as_ref()
        .expect("second session selected");
    assert_eq!(
        s2detail.state, "closed",
        "remote MCP close must auto-sync selected session detail"
    );
    assert_eq!(
        s2detail.ownership, "agentDelegatedToUser",
        "detail keeps the real browser ownership record"
    );
    assert!(
        !s2detail.is_waiting_user(),
        "closed detail with stale user ownership must not be treated as waiting_user"
    );
    assert_eq!(
        s2detail.waiting_detail_notice(),
        None,
        "closed detail waiting explanation must be cleared"
    );
    assert!(
        model.sessions.waiting_user_sessions().is_empty(),
        "no session should be considered waiting after both sessions are closed"
    );
    assert!(
        model.sessions.pending_approvals().is_empty(),
        "remote close must clear pending approvals: {:?}",
        model.sessions.approvals
    );
    assert!(
        model.sessions.approvals.iter().any(|a| a.id == appr2 && a.status == "canceled"),
        "approval must be canceled on close: {:?}",
        model.sessions.approvals
    );
    assert!(model.sessions.dialog.is_none(), "approval dialog must close on remote session close");
    assert_eq!(
        model.last_action.as_deref(),
        Some(select_feedback.as_str()),
        "remote close sync must not overwrite latest user feedback"
    );
    eprintln!("PASS workspace.history_sessions: MCP session/approval dialog/takeover/screenshot preview/cancel/close/audit detail");
    eprintln!("PASS real_mcp_desktop_sync: MCP handoff/resume/close events auto-sync list/detail/pending approval/dialog; feedback preserved");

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
    assert_eq!(model.keys.keys.len(), 3);
    assert_eq!(model.settings.current.as_ref().unwrap().retention_days, 50);
    let _ = &ts;
    let _ = RequestKind::Status;
    let _ = Settings::default();
    let _ = model.sidecar_running;
    let _ = sidecar.state();
    assert!(matches!(sidecar.state(), SidecarState::Running));
}
