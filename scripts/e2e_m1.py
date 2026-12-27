#!/usr/bin/env python3
"""End-to-end M1 flow against a real egomcp sidecar.

Starts a local loopback testpage and the egomcp sidecar (isolated temp data
dir and ephemeral loopback port), then drives the real MCP entry:
  IPC profiles.list / keys.create -> MCP 2026-07-28 stateless tools/list ->
  session_create -> navigate -> snapshot -> click/fill -> real screenshot
  (PNG content verified via screenshots.get) -> advanced permissions enabled
  (tools/list 23) -> page_evaluate, cdp_command (incl. viewport emulation), file_upload (setInputFiles via
  loopback testpage file input), file_download (waitForEvent+saveAs) ->
  handoff -> blocked navigation -> resume_request -> IPC
  approvals.decide(approve) -> snapshot_required -> fresh snapshot -> click ->
  session_close -> screenshot cache cleared -> audit consistency/redaction
  check against every /mcp HTTP request -> legacy stateful 2025-06-18 flow.

Only self-created keys, temporary loopback pages, sample files and one
self-created task space (closed at the end) are used. Works with fakeego and a
real ego-browser (pass --ego-browser "$(command -v ego-browser)").

Usage: python3 scripts/e2e_m1.py [--ego-browser bin/fakeego]
"""
import argparse
import base64
import hashlib
import json
import os
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def parse_response(resp_body, content_type):
    if not resp_body.strip():
        return {}
    if "text/event-stream" in content_type:
        for line in resp_body.decode().splitlines():
            if line.startswith("data:"):
                payload = line[len("data:"):].strip()
                if payload:
                    return json.loads(payload)
        raise AssertionError("no data frame in SSE response")
    return json.loads(resp_body)


def png_dimensions(data):
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise AssertionError("screenshot is not a PNG (bad signature)")
    if len(data) < 33 or data[12:16] != b"IHDR":
        raise AssertionError("screenshot PNG missing IHDR chunk")
    width, height = struct.unpack(">II", data[16:24])
    if width <= 0 or height <= 0:
        raise AssertionError(f"invalid PNG dimensions {width}x{height}")
    return width, height


class Sidecar:
    def __init__(self, bin_path, ego_browser, data_dir, port, log_path):
        self.log = open(log_path, "wb")
        env = os.environ.copy()
        env.update({
            "EGOMCP_DATA_DIR": data_dir,
            "EGOMCP_LISTEN_ADDR": f"127.0.0.1:{port}",
            "EGOMCP_EGO_BROWSER_PATH": ego_browser,
            "FAKEGO_SCENARIO": env.get("FAKEGO_SCENARIO", "ok"),
        })
        self.proc = subprocess.Popen(
            [bin_path], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=self.log, env=env, text=True, bufsize=1)
        self.next_id = 0
        self.events = []

    def call(self, method, params=None):
        self.next_id += 1
        req_id = self.next_id
        frame = {"v": 1, "id": req_id, "method": method, "params": params or {}}
        self.proc.stdin.write(json.dumps(frame) + "\n")
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise AssertionError(f"sidecar exited during {method}")
            msg = json.loads(line)
            if "event" in msg:
                self.events.append(msg)
                continue
            if msg.get("id") != req_id:
                continue
            if not msg.get("ok"):
                return {"ok": False, "error": msg.get("error")}
            return msg.get("result", {})

    def close(self):
        try:
            self.call("system.shutdown")
        except Exception:
            pass
        try:
            self.proc.wait(timeout=3)
        except Exception:
            self.proc.kill()
        self.log.close()


class MCPClient:
    def __init__(self, url, token):
        self.url = url
        self.token = token
        self.next_id = 0
        self.request_count = 0

    def post(self, body, headers=None):
        self.request_count += 1
        h = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "Authorization": "Bearer " + self.token,
        }
        if headers:
            h.update(headers)
        req = urllib.request.Request(self.url, data=json.dumps(body).encode(), headers=h, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                return resp.status, dict(resp.headers), parse_response(resp.read(), resp.headers.get("Content-Type", ""))
        except urllib.error.HTTPError as e:
            raw = e.read()
            try:
                parsed = json.loads(raw)
            except Exception:
                parsed = {"raw": raw.decode(errors="replace")}
            return e.code, dict(e.headers), parsed

    def rpc(self, method, params=None, tool=None, version="2026-07-28", session_id=None, expect_http=200):
        self.next_id += 1
        p = dict(params or {})
        if version == "2026-07-28":
            meta = dict(p.get("_meta") or {})
            meta["io.modelcontextprotocol/protocolVersion"] = version
            meta["io.modelcontextprotocol/clientCapabilities"] = meta.get("io.modelcontextprotocol/clientCapabilities", {})
            p["_meta"] = meta
        body = {"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": p}
        headers = {"MCP-Protocol-Version": version}
        if version == "2026-07-28":
            headers["Mcp-Method"] = method
            if tool is not None:
                headers["Mcp-Name"] = tool
        if session_id:
            headers["Mcp-Session-Id"] = session_id
        status, resp_headers, parsed = self.post(body, headers)
        if status != expect_http:
            raise AssertionError(f"{method}: HTTP {status} != {expect_http}: {parsed}")
        return resp_headers, parsed

    def tool(self, name, arguments, version="2026-07-28", session_id=None):
        _, parsed = self.rpc("tools/call", {"name": name, "arguments": arguments}, tool=name, version=version, session_id=session_id)
        return parsed.get("result") or {}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ego-browser", default="bin/fakeego")
    args = ap.parse_args()
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    egomcp = os.path.join(root, "bin", "egomcp")
    testpage_bin = os.path.join(root, "bin", "testpage")
    ego_browser = args.ego_browser if os.path.isabs(args.ego_browser) else os.path.join(root, args.ego_browser)
    is_fake = "fakeego" in os.path.basename(ego_browser).lower()
    for p in (egomcp, testpage_bin, ego_browser):
        if not os.path.exists(p):
            sys.exit(f"missing {p}; build with: CGO_ENABLED=0 go build -o bin/egomcp ./cmd/egomcp && CGO_ENABLED=0 go build -o bin/testpage ./cmd/testpage")

    tmp = tempfile.mkdtemp(prefix="egomcp-e2e-")
    data_dir = os.path.join(tmp, "data")
    os.makedirs(data_dir)
    port = free_port()
    testpage_port = free_port()
    log_path = os.path.join(tmp, "egomcp.log")
    testpage_log = open(os.path.join(tmp, "testpage.log"), "wb")
    testpage = subprocess.Popen([testpage_bin, "-addr", f"127.0.0.1:{testpage_port}"],
                                stdout=testpage_log, stderr=testpage_log)
    time.sleep(0.3)
    sidecar = Sidecar(egomcp, ego_browser, data_dir, port, log_path)
    url = f"http://127.0.0.1:{port}/mcp"
    client = None
    legacy = None
    sid = None
    session_open = False
    try:
        steps = []
        def ok(step, detail=""):
            steps.append(step)
            print(f"PASS  {step} {detail}")

        # 1. IPC profiles.list + keys.create + default MCP surface.
        prof = sidecar.call("profiles.list", {})
        profiles = prof.get("profiles") or []
        assert profiles, f"profiles.list empty: {prof}"
        p0 = profiles[0]
        assert "id" in p0 and "name" in p0 and "is_default" in p0, f"profile shape: {p0}"
        created = sidecar.call("keys.create", {"name": "e2e", "profile": "Default"})
        if not created.get("token"):
            raise AssertionError(f"keys.create failed: {created}")
        token = created["token"]
        key_id = created["key"]["id"]
        assert created["key"]["profile"] == "Default", created["key"]
        ok("ipc.profiles.list+keys.create", f"key_id={key_id} profile_ids={[p['id'] for p in profiles]}")

        client = MCPClient(url, token)
        _, listing = client.rpc("tools/list", {})
        names = [t["name"] for t in listing["result"]["tools"]]
        assert len(names) == 19, f"default tools/list = {len(names)}"
        assert "page_evaluate" not in names
        ok("mcp.2026.tools/list", f"{len(names)} core tools, 0 advanced")

        # 2. session_create + navigate + snapshot + core clicks/fill/screenshot.
        res = client.tool("session_create", {})
        assert not res.get("isError"), res
        sid = res["structuredContent"]["session_id"]
        session_open = True
        sess_ipc = sidecar.call("sessions.get", {"id": sid})
        assert sess_ipc.get("session", {}).get("profile") == "Default", sess_ipc
        ok("mcp.session_create", f"session={sid} profile=Default")

        index_url = f"http://127.0.0.1:{testpage_port}/index.html"
        res = client.tool("navigate", {"browser_session_id": sid, "url": index_url})
        assert not res.get("isError"), res
        res = client.tool("snapshot", {"browser_session_id": sid, "scope": "full_page"})
        assert not res.get("isError"), res
        snap_id = res["structuredContent"]["snapshot_id"]
        snap_text = res["structuredContent"].get("snapshot") or ""
        ok("mcp.navigate+snapshot", f"snapshot={snap_id} chars={len(snap_text)}")

        res = client.tool("click", {"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": snap_id})
        assert not res.get("isError"), res
        # Stale snapshot ref is rejected before any runtime call.
        res = client.tool("click", {"browser_session_id": sid, "ref": "@1", "snapshot_id": snap_id})
        assert res.get("isError") and res["structuredContent"]["error_code"] == "stale_snapshot_ref", res
        res = client.tool("fill", {"browser_session_id": sid, "selector": "#name-input", "value": "测试员"})
        assert not res.get("isError"), res
        res = client.tool("screenshot", {"browser_session_id": sid})
        assert not res.get("isError"), res
        shot_id = res["structuredContent"]["screenshot_id"]
        shot = sidecar.call("screenshots.get", {"id": shot_id})
        assert shot.get("data_base64"), shot
        png_bytes = base64.b64decode(shot["data_base64"])
        png_w, png_h = png_dimensions(png_bytes)
        if not is_fake:
            assert len(png_bytes) >= 1000 and png_w >= 100 and png_h >= 100, f"real screenshot looks like a placeholder: {len(png_bytes)}B {png_w}x{png_h}"
        ok("mcp.click+fill+screenshot", f"screenshot={shot_id} png={len(png_bytes)}B {png_w}x{png_h}")

        # 3. Enable all four advanced capabilities and verify surface.
        upd = sidecar.call("keys.update", {
            "id": key_id,
            "advanced": {"page_script": True, "cdp": True, "file_upload": True, "file_download": True},
            "advanced_ack": True,
        })
        assert upd.get("key"), upd
        _, listing = client.rpc("tools/list", {})
        adv_names = [t["name"] for t in listing["result"]["tools"]]
        for adv in ("page_evaluate", "cdp_command", "file_upload", "file_download"):
            assert adv in adv_names, f"missing advanced tool {adv}: {adv_names}"
        assert len(adv_names) == 23, f"advanced tools/list = {len(adv_names)}"
        ok("mcp.advanced.tools/list", f"{len(adv_names)} tools (4 advanced)")

        # 3a. page_evaluate (string expression, real runtime accepts no 2nd arg).
        res = client.tool("page_evaluate", {"browser_session_id": sid, "expression": "1+2", "await_promise": True})
        assert not res.get("isError"), res
        if not is_fake:
            assert res["structuredContent"].get("result") == 3, res["structuredContent"]

        # 3b. cdp_command (whitelisted Browser.getVersion + viewport emulation).
        res = client.tool("cdp_command", {"browser_session_id": sid, "method": "Browser.getVersion", "params": {}})
        assert not res.get("isError"), res
        if not is_fake:
            rc = res["structuredContent"].get("result") or {}
            cdp_steps = rc.get("steps") or []
            last_step = cdp_steps[-1] if cdp_steps else rc
            assert last_step.get("product"), res["structuredContent"]

        def eval_viewport():
            ev = client.tool("page_evaluate", {
                "browser_session_id": sid,
                "expression": "JSON.stringify({w:window.innerWidth,h:window.innerHeight,dpr:window.devicePixelRatio})",
                "await_promise": True,
            })
            assert not ev.get("isError"), ev
            value = ev["structuredContent"].get("result")
            return json.loads(value) if isinstance(value, str) else value

        baseline_vp = eval_viewport() if not is_fake else None
        res = client.tool("cdp_command", {
            "browser_session_id": sid,
            "method": "Emulation.setDeviceMetricsOverride",
            "params": {"width": 390, "height": 844, "deviceScaleFactor": 2, "mobile": True},
        })
        assert not res.get("isError"), res
        if not is_fake:
            vp = eval_viewport()
            assert vp["w"] == 390 and vp["h"] == 844 and abs(vp["dpr"] - 2) < 0.01, f"emulation not applied: {vp} baseline={baseline_vp}"
        # Invalid params are rejected before reaching the runtime.
        res = client.tool("cdp_command", {
            "browser_session_id": sid,
            "method": "Emulation.setDeviceMetricsOverride",
            "params": {"width": 0, "height": 844, "deviceScaleFactor": 2, "mobile": True},
        })
        assert res.get("isError") and res["structuredContent"]["error_code"] == "cdp_params_invalid", res
        res = client.tool("cdp_command", {"browser_session_id": sid, "method": "Emulation.clearDeviceMetricsOverride", "params": {}})
        assert not res.get("isError"), res
        if not is_fake:
            restored = eval_viewport()
            assert restored == baseline_vp, f"emulation not cleared: {restored} baseline={baseline_vp}"
        ok("mcp.advanced.cdp_emulation", f"baseline={baseline_vp}")

        # 3c. file_upload via loopback testpage file input.
        upload_dir = os.path.join(data_dir, "uploads")
        os.makedirs(upload_dir, exist_ok=True)
        upload_path = os.path.join(upload_dir, "upload-sample.txt")
        upload_bytes = "hello-upload-测试\n".encode()
        with open(upload_path, "wb") as f:
            f.write(upload_bytes)
        res = client.tool("file_upload", {"browser_session_id": sid, "local_path": upload_path, "selector": "#file-input"})
        assert not res.get("isError"), res
        sc = res["structuredContent"]
        assert sc["name"] == "upload-sample.txt" and sc["size_bytes"] == len(upload_bytes), sc
        assert sc["sha256"] == hashlib.sha256(upload_bytes).hexdigest(), sc

        # 3d. file_download via loopback download link.
        res = client.tool("file_download", {"browser_session_id": sid, "selector": "#download-link"})
        assert not res.get("isError"), res
        dc = res["structuredContent"]
        assert dc.get("delivered") is True, dc
        dl_name = dc["name"]
        dl_path = os.path.join(data_dir, "downloads", sid, dl_name)
        assert os.path.exists(dl_path), f"delivered file missing: {dl_path}"
        with open(dl_path, "rb") as f:
            dl_bytes = f.read()
        assert len(dl_bytes) == dc["size_bytes"] and hashlib.sha256(dl_bytes).hexdigest() == dc["sha256"], dc
        if not is_fake:
            assert dl_name == "sample.txt", dc
            with open(os.path.join(root, "testdata", "testpage", "sample.txt"), "rb") as f:
                assert dl_bytes == f.read(), "downloaded content mismatch"
        ok("mcp.advanced.four_tools", f"eval+cdp+upload({sc['name']},{sc['size_bytes']}B)+download({dl_name},{len(dl_bytes)}B)")

        # 4. handoff -> blocked -> resume_request -> user approval -> takeover.
        # Set viewport emulation again so handoff's best-effort clear is exercised.
        res = client.tool("cdp_command", {
            "browser_session_id": sid,
            "method": "Emulation.setDeviceMetricsOverride",
            "params": {"width": 412, "height": 915, "deviceScaleFactor": 1.5, "mobile": True},
        })
        assert not res.get("isError"), res
        if not is_fake:
            vp = eval_viewport()
            assert vp["w"] == 412 and vp["h"] == 915 and abs(vp["dpr"] - 1.5) < 0.01, f"emulation not applied before handoff: {vp}"
        res = client.tool("handoff", {"browser_session_id": sid, "reason": "e2e handoff"})
        assert not res.get("isError") and res["structuredContent"]["state"] == "waiting_user", res
        res = client.tool("navigate", {"browser_session_id": sid, "url": "http://127.0.0.1:%d/page2.html" % testpage_port})
        assert res.get("isError") and res["structuredContent"]["error_code"] == "session_handed_off", res
        res = client.tool("page_evaluate", {"browser_session_id": sid, "expression": "1+1"})
        assert res.get("isError"), f"advanced tool must be blocked while handed off: {res}"
        ok("mcp.handoff_blocks_tools")

        res = client.tool("resume_request", {"browser_session_id": sid, "reason": "user please resume"})
        assert not res.get("isError"), res
        approval_id = res["structuredContent"]["approval_id"]
        assert sidecar.call("sessions.get", {"id": sid})["session"]["state"] == "waiting_user"
        decided = sidecar.call("approvals.decide", {"id": approval_id, "decision": "approve"})
        if not decided.get("session"):
            raise AssertionError(f"approvals.decide failed: {decided}")
        assert decided["session"]["state"] == "active" and decided["session"]["fresh_read_required"] is True
        ok("ipc.approvals.decide(approve)", f"approval={approval_id}")

        res = client.tool("navigate", {"browser_session_id": sid, "url": "http://127.0.0.1:%d/page2.html" % testpage_port})
        assert res.get("isError") and res["structuredContent"]["error_code"] == "snapshot_required", res
        res = client.tool("snapshot", {"browser_session_id": sid})
        assert not res.get("isError"), res
        snap2 = res["structuredContent"]["snapshot_id"]
        res = client.tool("click", {"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": snap2})
        assert not res.get("isError"), res
        if not is_fake:
            after_handoff = eval_viewport()
            assert after_handoff["w"] != 412 and after_handoff["h"] != 915 and abs(after_handoff["dpr"] - 1.5) > 0.01, \
                f"emulation still active after handoff: {after_handoff}"
            assert after_handoff == baseline_vp, f"viewport not restored after handoff: {after_handoff} baseline={baseline_vp}"
        ok("mcp.resume+fresh_snapshot+click")

        # 5. session_close (clears session_cache screenshot), then audit check.
        res = client.tool("session_close", {"browser_session_id": sid})
        assert not res.get("isError"), res
        session_open = False
        gone = sidecar.call("screenshots.get", {"id": shot_id})
        assert not gone.get("ok") and gone["error"]["code"] == "screenshot_not_found", gone

        # 6. Legacy stateful protocol 2025-06-18.
        legacy = MCPClient(url, token)
        init_headers, init_parsed = legacy.rpc("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"},
        }, version="2025-06-18")
        legacy_sid = init_headers.get("Mcp-Session-Id") or init_headers.get("mcp-session-id")
        assert legacy_sid, f"missing Mcp-Session-Id: {init_headers}"
        status, _, _ = legacy.post({"jsonrpc": "2.0", "method": "notifications/initialized"}, {
            "MCP-Protocol-Version": "2025-06-18", "Mcp-Session-Id": legacy_sid})
        assert status == 202, status
        _, listing = legacy.rpc("tools/list", {}, version="2025-06-18", session_id=legacy_sid)
        legacy_names = [t["name"] for t in listing["result"]["tools"]]
        assert len(legacy_names) == 23, len(legacy_names)
        req = urllib.request.Request(url, headers={"Authorization": "Bearer " + token,
                                                   "MCP-Protocol-Version": "2025-06-18",
                                                   "Mcp-Session-Id": legacy_sid}, method="DELETE")
        with urllib.request.urlopen(req, timeout=10) as resp:
            assert resp.status < 300, resp.status
        legacy.request_count += 1
        ok("mcp.legacy_stateful", f"session={legacy_sid}")

        # 7. End-to-end audit consistency + redaction checks.
        audit_page = sidecar.call("audit.query", {"limit": 200})
        items = audit_page.get("items", [])
        assert audit_page.get("total", len(items)) == len(items) and len(items) <= 200, audit_page.get("total")
        rows = [r for r in items if r.get("mcp_method") != "ipc"]
        mcp_requests = client.request_count + legacy.request_count
        assert len(rows) == mcp_requests, f"non-IPC audit rows {len(rows)} != /mcp HTTP requests {mcp_requests}"
        assert all(r.get("result_status") and r["result_status"] != "in_progress" for r in rows), [r.get("result_status") for r in rows]

        by_tool = {}
        for r in rows:
            if r.get("tool"):
                by_tool.setdefault(r["tool"], []).append(r)
        for tool in ("session_create", "navigate", "snapshot", "click", "fill", "screenshot",
                     "page_evaluate", "cdp_command", "file_upload", "file_download",
                     "handoff", "resume_request", "session_close"):
            assert tool in by_tool, f"missing audit rows for {tool}: {sorted(by_tool)}"
        for r in rows:
            if r.get("mcp_method") == "tools/call":
                assert r.get("decision") in ("allow", "deny"), r
                if r.get("result_status") == "success":
                    assert r.get("decision") == "allow" and not r.get("error_code"), r
                elif r.get("result_status") == "denied":
                    assert r.get("decision") == "deny" and r.get("error_code"), r
                elif r.get("result_status") == "error":
                    assert r.get("error_code"), r
                else:
                    raise AssertionError(f"unexpected result_status: {r}")
        stale_rows = [r for r in by_tool["click"] if r.get("error_code") == "stale_snapshot_ref"]
        assert stale_rows, f"stale click not audited as error: {by_tool['click']}"

        # Redaction invariants.
        def first_ok(tool):
            cands = [r for r in by_tool[tool] if r.get("result_status") == "success"]
            assert cands, f"no ok audit row for {tool}"
            return cands[0]
        fill_row = first_ok("fill")
        assert "测试员" not in fill_row["params_redacted"], fill_row["params_redacted"]
        assert "redacted" in fill_row["params_redacted"].lower() or "chars" in fill_row["params_redacted"], fill_row["params_redacted"]
        eval_row = first_ok("page_evaluate")
        assert "sha256" in eval_row["params_redacted"].lower() and "1+2" not in eval_row["params_redacted"], eval_row["params_redacted"]
        cdp_ok_rows = [r for r in by_tool["cdp_command"] if r.get("result_status") == "success"]
        cdp_row = next((r for r in cdp_ok_rows if "Browser.getVersion" in r["params_redacted"]), None)
        assert cdp_row, cdp_ok_rows
        em_rows = [r for r in cdp_ok_rows if "Emulation.setDeviceMetricsOverride" in r["params_redacted"]]
        assert em_rows, cdp_ok_rows
        for r in em_rows:
            assert '"params":' not in r["params_redacted"] and '"width":390' not in r["params_redacted"], r["params_redacted"]
            assert '"deviceScaleFactor"' in r["params_redacted"], r["params_redacted"]
        up_row = first_ok("file_upload")
        assert "upload-sample.txt" in up_row["params_redacted"] and data_dir not in up_row["params_redacted"], up_row["params_redacted"]
        assert data_dir not in up_row.get("result_summary", ""), up_row.get("result_summary")
        dl_row = first_ok("file_download")
        assert data_dir not in dl_row["params_redacted"] and data_dir not in dl_row.get("result_summary", ""), dl_row
        shot_row = first_ok("screenshot")
        assert shot_row.get("screenshot_id") == shot_id, shot_row
        dump = json.dumps(items, ensure_ascii=False)
        assert token not in dump, "API token leaked into audit"
        assert "测试员" not in dump, "fill value leaked into audit"
        stats = sidecar.call("audit.stats", {})
        assert stats.get("total") == audit_page["total"], (stats, audit_page["total"])
        assert stats.get("by_tool", {}).get("file_upload", 0) >= 1, stats
        ok("audit.consistency+redaction", f"mcp_requests={mcp_requests} rows={len(rows)} total={stats['total']}")

        print(f"\nALL PASS ({len(steps)} steps)")
        return 0
    finally:
        if session_open and client is not None and sid:
            try:
                client.tool("session_close", {"browser_session_id": sid})
            except Exception:
                pass
        sidecar.close()
        testpage.terminate()
        try:
            testpage.wait(timeout=2)
        except Exception:
            testpage.kill()
        testpage_log.close()
        if os.environ.get("E2E_KEEP") != "1":
            shutil.rmtree(tmp, ignore_errors=True)
        else:
            print("kept temp dir:", tmp)


if __name__ == "__main__":
    sys.exit(main())
