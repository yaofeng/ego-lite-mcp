#!/usr/bin/env python3
"""End-to-end M1 flow against a real egomcp sidecar.

Starts a local testpage server and the egomcp sidecar (isolated temp data dir
and ephemeral loopback port), then drives:
  IPC: keys.create -> MCP 2026-07-28 stateless tools/list -> session_create ->
       navigate -> snapshot -> click -> fill -> screenshot -> handoff ->
       blocked tool -> resume_request -> IPC approvals.decide(approve) ->
       snapshot_required -> snapshot -> click -> session_close -> audit.query
  Legacy stateful: initialize(2025-06-18) -> notifications/initialized ->
       tools/list -> DELETE
Prints a summary and exits non-zero on the first failed assertion.

Usage: python3 scripts/e2e_m1.py [--ego-browser bin/fakeego]
"""
import argparse
import json
import os
import shutil
import socket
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


class Sidecar:
    def __init__(self, bin_path, ego_browser, data_dir, port, log_path):
        self.log = open(log_path, "wb")
        env = os.environ.copy()
        env.update({
            "EGOMCP_DATA_DIR": data_dir,
            "EGOMCP_LISTEN_ADDR": f"127.0.0.1:{port}",
            "EGOMCP_EGO_BROWSER_PATH": ego_browser,
            "FAKEEGO_SCENARIO": env.get("FAKEEGO_SCENARIO", "ok"),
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

    def post(self, body, headers=None):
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
        result = parsed.get("result") or {}
        return result


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ego-browser", default="bin/fakeego")
    args = ap.parse_args()
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    egomcp = os.path.join(root, "bin", "egomcp")
    testpage_bin = os.path.join(root, "bin", "testpage")
    ego_browser = args.ego_browser if os.path.isabs(args.ego_browser) else os.path.join(root, args.ego_browser)
    for p in (egomcp, testpage_bin):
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
    try:
        steps = []
        def ok(step, detail=""):
            steps.append(step)
            print(f"PASS  {step} {detail}")

        # 1. IPC create key + default surface.
        created = sidecar.call("keys.create", {"name": "e2e", "profile": "Default"})
        if not created.get("token"):
            raise AssertionError(f"keys.create failed: {created}")
        token = created["token"]
        key_id = created["key"]["id"]
        ok("ipc.keys.create", f"key_id={key_id}")

        client = MCPClient(url, token)
        _, listing = client.rpc("tools/list", {})
        names = [t["name"] for t in listing["result"]["tools"]]
        assert len(names) == 18, f"default tools/list = {len(names)}"
        assert "page_evaluate" not in names
        ok("mcp.2026.tools/list", f"{len(names)} core tools, 0 advanced")

        # 2. session_create + navigate + snapshot.
        res = client.tool("session_create", {})
        assert not res.get("isError"), res
        sid = res["structuredContent"]["session_id"]
        ok("mcp.session_create", f"session={sid}")

        res = client.tool("navigate", {"browser_session_id": sid, "url": f"http://127.0.0.1:{testpage_port}/index.html"})
        assert not res.get("isError"), res
        res = client.tool("snapshot", {"browser_session_id": sid, "scope": "full_page"})
        assert not res.get("isError"), res
        snap_id = res["structuredContent"]["snapshot_id"]
        ok("mcp.navigate+snapshot", f"snapshot={snap_id}")

        # 3. click (ref requires matching snapshot), fill, screenshot.
        res = client.tool("click", {"browser_session_id": sid, "ref": "@1", "snapshot_id": snap_id})
        assert not res.get("isError"), res
        res = client.tool("click", {"browser_session_id": sid, "ref": "@1", "snapshot_id": snap_id})
        assert res.get("isError") and res["structuredContent"]["error_code"] == "stale_snapshot_ref", res
        res = client.tool("fill", {"browser_session_id": sid, "selector": "#name-input", "value": "测试员"})
        assert not res.get("isError"), res
        res = client.tool("screenshot", {"browser_session_id": sid})
        assert not res.get("isError"), res
        shot_id = res["structuredContent"]["screenshot_id"]
        ok("mcp.click+fill+screenshot", f"screenshot={shot_id}")

        # 4. handoff -> blocked -> resume_request -> user approval via IPC.
        res = client.tool("handoff", {"browser_session_id": sid, "reason": "e2e handoff"})
        assert not res.get("isError") and res["structuredContent"]["state"] == "waiting_user", res
        res = client.tool("navigate", {"browser_session_id": sid, "url": "http://127.0.0.1:%d/page2.html" % testpage_port})
        assert res.get("isError") and res["structuredContent"]["error_code"] == "session_handed_off", res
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
        res = client.tool("click", {"browser_session_id": sid, "ref": "@1", "snapshot_id": snap2})
        assert not res.get("isError"), res
        ok("mcp.resume+fresh_snapshot+click")

        # 5. screenshot fetch (session cache), session_close (clears cache),
        # audit query/stats.
        shot = sidecar.call("screenshots.get", {"id": shot_id})
        assert shot.get("data_base64"), shot
        res = client.tool("session_close", {"browser_session_id": sid})
        assert not res.get("isError"), res
        gone = sidecar.call("screenshots.get", {"id": shot_id})
        assert not gone.get("ok") and gone["error"]["code"] == "screenshot_not_found", gone
        audit = sidecar.call("audit.query", {"tool": "navigate", "limit": 10})
        assert len(audit.get("items", [])) >= 3, audit
        stats = sidecar.call("audit.stats", {"key_id": key_id})
        assert stats.get("total", 0) >= 10, stats
        ok("mcp.session_close+audit/screenshots", f"audit_total={stats.get('total')}")

        # 6. Legacy stateful protocol 2025-06-18.
        legacy = MCPClient(url, token)
        init_headers, init_parsed = legacy.rpc("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"},
        }, version="2025-06-18")
        legacy_sid = init_headers.get("Mcp-Session-Id") or init_headers.get("mcp-session-id")
        assert legacy_sid, f"missing Mcp-Session-Id: {init_headers}"
        # notification
        status, _, _ = legacy.post({"jsonrpc": "2.0", "method": "notifications/initialized"}, {
            "MCP-Protocol-Version": "2025-06-18", "Mcp-Session-Id": legacy_sid})
        assert status == 202, status
        _, listing = legacy.rpc("tools/list", {}, version="2025-06-18", session_id=legacy_sid)
        legacy_names = [t["name"] for t in listing["result"]["tools"]]
        assert len(legacy_names) == 18, len(legacy_names)
        req = urllib.request.Request(url, headers={"Authorization": "Bearer " + token,
                                                   "MCP-Protocol-Version": "2025-06-18",
                                                   "Mcp-Session-Id": legacy_sid}, method="DELETE")
        with urllib.request.urlopen(req, timeout=10) as resp:
            assert resp.status < 300, resp.status
        ok("mcp.legacy_stateful", f"session={legacy_sid}")

        print(f"\nALL PASS ({len(steps)} steps)")
        return 0
    finally:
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