#!/usr/bin/env python3
"""Platform acceptance checks for EgoLite MCP (Task 19 / Task 21).

Drives a real `egomcp` sidecar over IPC and the Streamable HTTP /mcp endpoint
against a loopback test page, using a temporary API key and isolated data dir.
Works with a real `ego-browser` CLI (default) or, for script self-tests, with
`bin/fakeego` (`--allow-fake-ego`; page-content / redirect / Space checks are
then reported as SKIP instead of fabricated passes).

Checks:
  * sidecar ready + optional expected version/commit
  * system.doctor compatible
  * default key: tools/list = 18 core tools, 0 advanced
  * core chain: session_create -> navigate -> snapshot -> click -> wait_for ->
    fill -> submit -> extract -> screenshot (PNG) -> handoff -> blocked
    navigate -> resume_request (not auto-approved) -> explicit IPC approve ->
    fresh snapshot required -> fresh snapshot -> click -> extract -> close
  * 4 concurrent sessions (unique markers, no cross-page leakage) + cleanup
  * timeout and sessions.cancel / system.cancel_children process-tree cleanup
  * optional domain allowlist redirect block (real ego-browser)
  * Space count before/after via `ego-browser nodejs` (real ego-browser)

Usage:
  python3 scripts/lib/platform_checks.py --egomcp bin/egomcp --ego-browser bin/fakeego --allow-fake-ego
  python3 scripts/lib/platform_checks.py --egomcp /path/EgoLiteMCP.app/Contents/Resources/egomcp \
      --ego-browser "$(command -v ego-browser)" --out build/platform-checks.json
"""
import argparse
import base64
import concurrent.futures
import hashlib
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CORE_TOOLS = [
    "session_create", "session_list", "session_close", "navigate", "page_info",
    "snapshot", "tabs_list", "tab_new", "tab_select", "tab_close", "click",
    "fill", "wait_for", "extract", "screenshot", "batch_steps", "handoff",
    "resume_request",
]
ADVANCED_TOOLS = ["page_evaluate", "cdp_command", "file_upload", "file_download"]


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def png_dims(data):
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError("not a PNG")
    return struct.unpack(">II", data[16:24])


class Sidecar:
    def __init__(self, egomcp, ego_browser, data_dir, port, log_path, extra_env=None):
        os.makedirs(data_dir, exist_ok=True)
        self.logf = open(log_path, "ab")
        path_dirs = [os.path.dirname(os.path.abspath(ego_browser))]
        for d in os.environ.get("PATH", "").split(os.pathsep):
            if d and d not in path_dirs:
                path_dirs.append(d)
        for d in ("/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"):
            if d not in path_dirs:
                path_dirs.append(d)
        env = {
            "HOME": os.environ.get("HOME", ""),
            "PATH": os.pathsep.join(path_dirs),
            "TMPDIR": os.environ.get("TMPDIR", tempfile.gettempdir()),
            "EGOMCP_DATA_DIR": data_dir,
            "EGOMCP_LISTEN_ADDR": "127.0.0.1:%d" % port,
            "EGOMCP_EGO_BROWSER_PATH": ego_browser,
        }
        if extra_env:
            env.update(extra_env)
        self.proc = subprocess.Popen(
            [egomcp], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=self.logf, env=env, text=True, bufsize=1)
        self.port = port
        self.url = "http://127.0.0.1:%d/mcp" % port
        self._id = 0
        self._pending = {}
        self._lock = threading.Lock()
        self.events = []
        self._closed = False
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except Exception:
                continue
            if "event" in msg:
                self.events.append(msg)
                continue
            rid = msg.get("id")
            with self._lock:
                fut = self._pending.pop(rid, None)
            if fut is not None and not fut.done():
                fut.set_result(msg)

    def call(self, method, params=None, timeout=30):
        self._id += 1
        rid = self._id
        fut = concurrent.futures.Future()
        with self._lock:
            self._pending[rid] = fut
            frame = {"v": 1, "id": rid, "method": method, "params": params or {}}
            try:
                self.proc.stdin.write(json.dumps(frame, ensure_ascii=False) + "\n")
                self.proc.stdin.flush()
            except Exception as e:
                self._pending.pop(rid, None)
                return {"ok": False, "error": {"code": "write_failed", "message": str(e)}}
        try:
            msg = fut.result(timeout=timeout)
        except concurrent.futures.TimeoutError:
            with self._lock:
                self._pending.pop(rid, None)
            return {"ok": False, "error": {"code": "client_timeout", "message": method}}
        if not msg.get("ok"):
            return {"ok": False, "error": msg.get("error") or {}}
        result = msg.get("result", {})
        if isinstance(result, dict):
            result = dict(result)
            result.setdefault("ok", True)
            return result
        return {"ok": True, "value": result}

    def wait_ready(self, timeout=12):
        deadline = time.time() + timeout
        last = None
        while time.time() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError("sidecar exited rc=%s" % self.proc.returncode)
            st = self.call("system.status", timeout=2)
            last = st
            if st.get("ok"):
                return st
            time.sleep(0.05)
        raise RuntimeError("sidecar not ready: %s" % last)

    def shutdown(self):
        if self._closed:
            return
        self._closed = True
        try:
            self.call("system.shutdown", timeout=5)
        except Exception:
            pass
        try:
            self.proc.wait(timeout=5)
        except Exception:
            try:
                self.proc.terminate()
                self.proc.wait(timeout=2)
            except Exception:
                try:
                    self.proc.kill()
                except Exception:
                    pass
        try:
            self.logf.close()
        except Exception:
            pass


class MCPClient:
    def __init__(self, url, token, timeout=45):
        self.url = url
        self.token = token
        self.timeout = timeout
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
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw = resp.read()
                ctype = resp.headers.get("Content-Type", "")
                if "text/event-stream" in ctype:
                    parsed = {}
                    for line in raw.decode(errors="replace").splitlines():
                        if line.startswith("data:"):
                            p = line[5:].strip()
                            if p:
                                parsed = json.loads(p)
                                break
                else:
                    parsed = json.loads(raw) if raw.strip() else {}
                return resp.status, dict(resp.headers), parsed
        except urllib.error.HTTPError as e:
            raw = e.read()
            try:
                parsed = json.loads(raw)
            except Exception:
                parsed = {"raw": raw.decode(errors="replace")}
            return e.code, dict(e.headers), parsed

    def rpc(self, method, params=None, tool=None, version="2026-07-28"):
        self.next_id += 1
        p = dict(params or {})
        meta = dict(p.get("_meta") or {})
        meta["io.modelcontextprotocol/protocolVersion"] = version
        meta["io.modelcontextprotocol/clientCapabilities"] = meta.get("io.modelcontextprotocol/clientCapabilities", {})
        p["_meta"] = meta
        body = {"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": p}
        headers = {"MCP-Protocol-Version": version, "Mcp-Method": method}
        if tool is not None:
            headers["Mcp-Name"] = tool
        return self.post(body, headers)

    def tools_list(self):
        status, _, parsed = self.rpc("tools/list", {"_meta": {}})
        tools = [t.get("name") for t in ((parsed.get("result") or {}).get("tools") or [])]
        return status, tools

    def tool(self, name, arguments, timeout=None):
        if timeout is not None:
            old, self.timeout = self.timeout, timeout
        else:
            old = None
        try:
            status, _, parsed = self.rpc("tools/call", {"name": name, "arguments": arguments}, tool=name)
        finally:
            if old is not None:
                self.timeout = old
        res = parsed.get("result") or {}
        sc = res.get("structuredContent") or {}
        is_err = bool(res.get("isError")) or status != 200
        err = None
        if is_err:
            err = sc.get("error_code")
            if not err:
                content = res.get("content") or []
                if content and isinstance(content[0], dict):
                    err = content[0].get("text")
            if not err:
                err = (parsed.get("error") or {}).get("code") or ("http_%d" % status)
        return {"status": status, "isError": is_err, "error": err, "sc": sc, "raw": res, "parsed": parsed}


class PageServer:
    """Loopback test page with unique markers, form, and redirect endpoint."""

    def __init__(self, nonce):
        self.nonce = nonce
        self.markers = {}
        outer = self

        class H(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *a):
                pass

            def _send(self, code, body, ctype="text/html; charset=utf-8", extra=None):
                data = body.encode()
                self.send_response(code)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(data)))
                self.send_header("Cache-Control", "no-store")
                if extra:
                    for k, v in extra.items():
                        self.send_header(k, v)
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):
                path, _, query = self.path.partition("?")
                if path == "/redirect":
                    q = {}
                    for part in query.split("&"):
                        if "=" in part:
                            k, v = part.split("=", 1)
                            q[k] = v
                    name = q.get("name", "redirect")
                    to = q.get("to", "localhost")
                    loc = "http://%s:%d/page/%s/%s" % (to, outer.port, "safe" if to == "127.0.0.1" else "cross", name)
                    self._send(302, "", "text/plain", {"Location": loc})
                    return
                if path.startswith("/page/"):
                    self._page(path[len("/page/"):])
                    return
                self._send(404, "not found", "text/plain")

            def _page(self, name):
                marker = "EGO-%s-%s-%s" % (outer.nonce, name, hashlib.sha256(name.encode()).hexdigest()[:8])
                outer.markers[name] = marker
                html = """<!doctype html><html><head><meta charset="utf-8"><title>EgoTest %(name)s</title></head>
<body><h1 id="marker">%(marker)s</h1>
<p id="intro">Unique marker for %(name)s: %(marker)s</p>
<p>sentinel CrossSecret-%(nonce)s</p>
<button id="start-btn" type="button">运行测试</button>
<p>状态：<span id="status">待开始</span></p>
<p>计数：<span id="count">0</span></p>
<p>异步结果：<span id="async"></span></p>
<form id="name-form"><label for="name-input">姓名</label>
<input id="name-input" name="name" type="text" autocomplete="off" placeholder="请输入姓名">
<button id="submit-btn" type="submit">提交</button></form>
<p id="greeting"></p>
<script>
(function(){
  var count=0;
  document.getElementById('start-btn').addEventListener('click', function(){
    document.getElementById('status').textContent='已点击运行';
    setTimeout(function(){ count+=1; document.getElementById('count').textContent=String(count);
      document.getElementById('async').textContent='第 '+count+' 次点击'; }, 250);
  });
  document.getElementById('name-form').addEventListener('submit', function(ev){
    ev.preventDefault();
    var v=document.getElementById('name-input').value.trim();
    document.getElementById('greeting').textContent='你好，'+v;
  });
})();
</script></body></html>""" % {"name": name, "marker": marker, "nonce": outer.nonce}
                self._send(200, html)

        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.srv.daemon_threads = True
        self.port = self.srv.server_address[1]
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def url(self, path):
        return "http://127.0.0.1:%d%s" % (self.port, path)

    def stop(self):
        try:
            self.srv.shutdown()
            self.srv.server_close()
        except Exception:
            pass


def run_ego_js(ego_browser, js, timeout=30):
    p = subprocess.run([ego_browser, "nodejs"], input=js, text=True, capture_output=True, timeout=timeout)
    return p.returncode, p.stdout, p.stderr


def list_spaces(ego_browser):
    js = """
const spaces = await listTaskSpaces();
const mine = spaces.filter((s) => s.name && s.name.startsWith("egomcp-sess_"));
console.log(JSON.stringify({count: spaces.length, own_count: mine.length}));
"""
    rc, out, err = run_ego_js(ego_browser, js)
    for line in reversed((out + "\n" + err).splitlines()):
        line = line.strip()
        if line.startswith("{") and "own_count" in line:
            try:
                d = json.loads(line)
                d["user_count"] = d["count"] - d["own_count"]
                return d
            except Exception:
                pass
    return {"error": "list_spaces_failed", "rc": rc, "stderr_tail": err[-300:]}


def cleanup_own_spaces(ego_browser):
    js = """
const spaces = await listTaskSpaces();
for (const s of spaces) {
  if (!s.name || !s.name.startsWith("egomcp-sess_")) continue;
  try {
    let task = await useTaskSpace(s.name);
    await task.finish({ keep: [] });
  } catch (e) {
    try {
      let task = await takeOverTaskSpace(s.name);
      await task.finish({ keep: [] });
    } catch (e2) {}
  }
}
console.log(JSON.stringify({cleaned: true}));
"""
    run_ego_js(ego_browser, js)
    return list_spaces(ego_browser)


def pid_alive(pid):
    try:
        os.kill(int(pid), 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    except Exception:
        return False


def make_hybrid_fakeego(fake_path, workdir):
    """Self-test helper: fakeego that hangs only for the wait_for op."""
    wrapper = os.path.join(workdir, "fakeego-hybrid")
    script = """#!/bin/sh
case "${1:-}" in
  --version|skill) exec "%(fake)s" "$@" ;;
esac
tmp="$(mktemp "${TMPDIR:-/tmp}/fakeego-hybrid.XXXXXX")" || exit 2
cat > "$tmp"
if grep -q '__EGOMCP_OP.*wait_for' "$tmp"; then
  FAKEEGO_SCENARIO=hang FAKEEGO_HANG_MS="${FAKEEGO_HANG_MS:-30000}" "%(fake)s" "$@" < "$tmp"
  rc=$?
else
  "%(fake)s" "$@" < "$tmp"
  rc=$?
fi
rm -f "$tmp"
exit $rc
""" % {"fake": os.path.abspath(fake_path)}
    with open(wrapper, "w", encoding="utf-8") as f:
        f.write(script)
    os.chmod(wrapper, 0o755)
    return wrapper


class Checks:
    def __init__(self, out_path=None):
        self.items = []
        self.skips = []
        self.extra = {}
        self.out_path = out_path

    def check(self, name, ok, detail=None):
        ok = bool(ok)
        self.items.append({"name": name, "ok": ok, "detail": detail})
        print(("PASS  " if ok else "FAIL  ") + name +
              ((" " + json.dumps(detail, ensure_ascii=False)) if detail is not None else ""), flush=True)
        return ok

    def skip(self, name, reason, detail=None):
        self.skips.append({"name": name, "reason": reason, "detail": detail})
        print("SKIP  %s (%s)" % (name, reason), flush=True)

    def summary(self):
        passed = sum(1 for c in self.items if c["ok"])
        return {"total": len(self.items), "passed": passed, "failed": len(self.items) - passed,
                "skipped": len(self.skips)}


def run_core_chain(chk, sidecar, client, page, is_fake, profile):
    status, tools = client.tools_list()
    chk.check("tools.default_18_core", status == 200 and len(tools) == 18 and set(tools) == set(CORE_TOOLS) and
              not [t for t in ADVANCED_TOOLS if t in tools],
              {"status": status, "count": len(tools), "missing": sorted(set(CORE_TOOLS) - set(tools)),
               "extra": sorted(set(tools) - set(CORE_TOOLS))})

    sid = None
    old_snap = None
    shot_id = None
    try:
        r = client.tool("session_create", {})
        sid = r["sc"].get("session_id")
        chk.check("chain.session_create", not r["isError"] and bool(sid), {"session_id": sid, "error": r["error"]})
        if not sid:
            return
        sg = sidecar.call("sessions.get", {"id": sid}).get("session") or {}
        chk.check("chain.session_profile", sg.get("profile") == profile, {"profile": sg.get("profile"), "expected": profile})

        r = client.tool("navigate", {"browser_session_id": sid, "url": page.url("/page/main")})
        chk.check("chain.navigate", not r["isError"], {"error": r["error"]})
        r = client.tool("page_info", {"browser_session_id": sid})
        chk.check("chain.page_info", not r["isError"] and page.url("/page/main") in str(r["sc"].get("url", "")),
                  {"url": r["sc"].get("url"), "error": r["error"]})
        r = client.tool("snapshot", {"browser_session_id": sid, "scope": "full_page"})
        old_snap = r["sc"].get("snapshot_id")
        chk.check("chain.snapshot", not r["isError"] and bool(old_snap), {"snapshot_id": old_snap, "error": r["error"]})
        r = client.tool("click", {"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": old_snap})
        chk.check("chain.click", not r["isError"], {"error": r["error"]})
        r = client.tool("wait_for", {"browser_session_id": sid, "text": "第 1 次点击", "timeout_ms": 3000})
        chk.check("chain.wait_for", not r["isError"], {"error": r["error"]})
        r = client.tool("fill", {"browser_session_id": sid, "selector": "#name-input", "value": "PlatformCheck"})
        chk.check("chain.fill", not r["isError"], {"error": r["error"]})
        r = client.tool("click", {"browser_session_id": sid, "selector": "#submit-btn"})
        chk.check("chain.submit_click", not r["isError"], {"error": r["error"]})
        r = client.tool("extract", {"browser_session_id": sid, "mode": "text", "selector": "#greeting"})
        if is_fake:
            chk.check("chain.extract", not r["isError"], {"error": r["error"], "content_assert": "skipped_fakeego"})
        else:
            blob = json.dumps([r["sc"].get("items"), r["sc"].get("text"), r.get("raw")], ensure_ascii=False)
            chk.check("chain.extract", not r["isError"] and "你好，PlatformCheck" in blob,
                      {"error": r["error"], "items": r["sc"].get("items")})
        r = client.tool("screenshot", {"browser_session_id": sid})
        shot_id = r["sc"].get("screenshot_id") or r["sc"].get("id")
        chk.check("chain.screenshot", not r["isError"] and bool(shot_id), {"screenshot_id": shot_id, "error": r["error"]})
        if shot_id:
            sg = sidecar.call("screenshots.get", {"id": shot_id})
            try:
                dims = png_dims(base64.b64decode(sg.get("data_base64") or ""))
                png_ok = sg.get("ok") is True and dims[0] > 0 and dims[1] > 0
            except Exception as e:
                dims, png_ok = None, False
            chk.check("chain.screenshot_png", png_ok, {"ok": sg.get("ok"), "dims": dims})
        r = client.tool("handoff", {"browser_session_id": sid, "reason": "platform checks handoff"})
        chk.check("chain.handoff", not r["isError"] and r["sc"].get("state") == "waiting_user",
                  {"state": r["sc"].get("state"), "error": r["error"]})
        r = client.tool("navigate", {"browser_session_id": sid, "url": page.url("/page/main")})
        chk.check("chain.handed_off_blocks", r["isError"] and r["error"] == "session_handed_off",
                  {"isError": r["isError"], "error": r["error"]})
        r = client.tool("resume_request", {"browser_session_id": sid, "reason": "platform checks resume"})
        aid = r["sc"].get("approval_id")
        chk.check("chain.resume_request", not r["isError"] and bool(aid), {"approval_id": aid, "error": r["error"]})
        time.sleep(0.25)
        pending = [a for a in (sidecar.call("approvals.list", {}).get("approvals") or [])
                   if a.get("id") == aid and a.get("status") == "awaiting_user_approval"]
        chk.check("chain.not_auto_approved", bool(aid) and len(pending) == 1,
                  {"approval_id": aid, "still_pending": len(pending)})
        dec = sidecar.call("approvals.decide", {"id": aid, "decision": "approve"})
        sess = dec.get("session") or {}
        chk.check("chain.explicit_ipc_approve", dec.get("ok") is True and sess.get("state") == "active" and
                  sess.get("fresh_read_required") is True,
                  {"ok": dec.get("ok"), "state": sess.get("state"), "fresh_read_required": sess.get("fresh_read_required")})
        r = client.tool("click", {"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": old_snap})
        chk.check("chain.old_snapshot_rejected", r["isError"] and r["error"] == "snapshot_required",
                  {"isError": r["isError"], "error": r["error"]})
        r = client.tool("snapshot", {"browser_session_id": sid})
        snap2 = r["sc"].get("snapshot_id")
        chk.check("chain.fresh_snapshot", not r["isError"] and bool(snap2), {"snapshot_id": snap2, "error": r["error"]})
        r = client.tool("click", {"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": snap2})
        chk.check("chain.post_resume_click", not r["isError"], {"error": r["error"]})
        r = client.tool("extract", {"browser_session_id": sid, "mode": "text", "selector": "#count"})
        if is_fake:
            chk.check("chain.post_resume_extract", not r["isError"], {"error": r["error"], "content_assert": "skipped_fakeego"})
        else:
            blob = json.dumps([r["sc"].get("items"), r["sc"].get("text"), r.get("raw")], ensure_ascii=False)
            chk.check("chain.post_resume_extract", not r["isError"] and "2" in blob, {"items": r["sc"].get("items")})
        r = client.tool("session_close", {"browser_session_id": sid})
        chk.check("chain.session_close", not r["isError"] and r["sc"].get("state") == "closed", {"error": r["error"]})
        if shot_id:
            sg = sidecar.call("screenshots.get", {"id": shot_id})
            chk.check("chain.screenshot_cache_cleared", sg.get("ok") is False and (sg.get("error") or {}).get("code") == "screenshot_not_found",
                      {"ok": sg.get("ok"), "error": sg.get("error")})
        sid = None
    finally:
        if sid:
            try:
                client.tool("session_close", {"browser_session_id": sid})
            except Exception:
                pass


def run_concurrency(chk, sidecar, client, page, is_fake):
    sessions = []
    try:
        for i in range(4):
            r = client.tool("session_create", {})
            sid = r["sc"].get("session_id")
            if r["isError"] or not sid:
                chk.check("concurrency.session_create_%d" % (i + 1), False, {"error": r["error"]})
                return
            sessions.append(sid)
        chk.check("concurrency.four_sessions_created", len(set(sessions)) == 4, {"sessions": sessions})
        markers = {}

        def worker(i, sid):
            name = "space%d" % (i + 1)
            marker = "EGO-%s-%s-%s" % (page.nonce, name, hashlib.sha256(name.encode()).hexdigest()[:8])
            markers[sid] = marker
            r1 = client.tool("navigate", {"browser_session_id": sid, "url": page.url("/page/" + name)})
            r2 = client.tool("snapshot", {"browser_session_id": sid})
            r3 = client.tool("extract", {"browser_session_id": sid, "mode": "text"})
            blob = json.dumps([r2["sc"].get("snapshot"), r3["sc"].get("items"), r3["sc"].get("text")], ensure_ascii=False)
            own = marker in blob
            leaked = [m for s, m in markers.items() if s != sid and m and m in blob]
            errs = [r["error"] for r in (r1, r2, r3) if r["isError"]]
            return {"sid": sid, "name": name, "errors": errs, "own_marker": own, "leaked": leaked,
                    "native": any(m and m in blob for m in markers.values())}

        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as ex:
            results = list(ex.map(lambda p: worker(*p), enumerate(sessions)))
        bad = [r for r in results if r["errors"]]
        chk.check("concurrency.actions_no_error", not bad, {"bad": bad})
        if is_fake:
            chk.skip("concurrency.no_cross_page_markers", "fakeego_does_not_render_real_pages",
                     {"sessions": len(sessions)})
        else:
            leak = [r for r in results if r["leaked"] or not r["own_marker"]]
            chk.check("concurrency.no_cross_page_markers", not leak,
                      {"results": [{"name": r["name"], "own": r["own_marker"], "leaked": r["leaked"]} for r in results]})
    finally:
        closed = [client.tool("session_close", {"browser_session_id": s}) for s in sessions]
        chk.check("concurrency.all_sessions_closed", all(not r["isError"] or r["sc"].get("state") == "closed" or
                                                         "closed" in str(r["error"]) for r in closed),
                  {"errors": [r["error"] for r in closed if r["isError"]]})


def run_cancel_timeout(chk, egomcp, ego_browser, workdir, client_factory, page, is_fake):
    if is_fake:
        # Use the hybrid wrapper so wait_for hangs while other ops respond.
        ego_browser = make_hybrid_fakeego(ego_browser, workdir)
    data_dir = os.path.join(workdir, "cancel-data")
    sidecar = None
    sid = None
    try:
        sidecar = Sidecar(egomcp, ego_browser, data_dir, free_port(), os.path.join(workdir, "cancel-sidecar.log"))
        st = sidecar.wait_ready(12)
        sidecar_pid = st.get("pid")
        mk = sidecar.call("keys.create", {"name": "platform-cancel", "profile": "Default"})
        if not mk.get("ok"):
            chk.check("cancel.setup", False, {"error": mk})
            return
        c = MCPClient(sidecar.url, mk["token"], timeout=60)
        r = c.tool("session_create", {})
        sid = r["sc"].get("session_id")
        c.tool("navigate", {"browser_session_id": sid, "url": page.url("/page/cancel")})
        t0 = time.monotonic()
        to = c.tool("wait_for", {"browser_session_id": sid, "selector": "#never-timeout", "timeout_ms": 500})
        elapsed = round(time.monotonic() - t0, 3)
        time.sleep(0.25)
        status_after = sidecar.call("system.status", {})
        chk.check("cancel.timeout_returns_error",
                  to["isError"] and to["error"] in ("upstream_error", "upstream_timeout", "wait_timeout") and
                  0.4 <= elapsed <= 10 and status_after.get("active_children") == 0,
                  {"error": to["error"], "elapsed_s": elapsed, "active_children": status_after.get("active_children")})
        chk.check("cancel.sidecar_healthy_after_timeout", sidecar.call("system.status", {}).get("ok") is True, {})

        def slow_wait(selector):
            return MCPClient(sidecar.url, mk["token"], timeout=60).tool(
                "wait_for", {"browser_session_id": sid, "selector": selector, "timeout_ms": 30000})

        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as ex:
            fut = ex.submit(slow_wait, "#never-cancel-1")
            child = None
            deadline = time.time() + 10
            while time.time() < deadline:
                children = sidecar.call("system.status", {}).get("children") or []
                if children:
                    child = children[0]
                    break
                if fut.done():
                    break
                time.sleep(0.05)
            canceled = sidecar.call("sessions.cancel", {"id": sid})
            try:
                r_cancel = fut.result(timeout=15)
            except Exception as e:
                r_cancel = {"isError": True, "error": "join:%s" % e}
            time.sleep(0.25)
            status_after = sidecar.call("system.status", {})
            child_alive = pid_alive(child["pid"]) if child else None
        chk.check("cancel.session_cancel_kills_tree",
                  child is not None and canceled.get("canceled", 0) >= 1 and r_cancel.get("isError") is True and
                  r_cancel.get("error") == "canceled" and status_after.get("active_children") == 0 and child_alive is False,
                  {"child": child, "canceled": canceled.get("canceled"), "error": r_cancel.get("error"),
                   "active_after": status_after.get("active_children"), "child_alive": child_alive})
        chk.check("cancel.sidecar_healthy_after_cancel", sidecar.call("system.status", {}).get("ok") is True, {})

        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as ex:
            fut2 = ex.submit(slow_wait, "#never-cancel-2")
            child2 = None
            deadline = time.time() + 10
            while time.time() < deadline:
                children = sidecar.call("system.status", {}).get("children") or []
                if children:
                    child2 = children[0]
                    break
                if fut2.done():
                    break
                time.sleep(0.05)
            killed = sidecar.call("system.cancel_children", {})
            try:
                r_kill = fut2.result(timeout=15)
            except Exception as e:
                r_kill = {"isError": True, "error": "join:%s" % e}
            time.sleep(0.25)
            status_after2 = sidecar.call("system.status", {})
            child2_alive = pid_alive(child2["pid"]) if child2 else None
        chk.check("cancel.cancel_children_kills_tree",
                  child2 is not None and killed.get("killed") == 1 and r_kill.get("isError") is True and
                  r_kill.get("error") == "canceled" and status_after2.get("active_children") == 0 and child2_alive is False,
                  {"child": child2, "killed": killed.get("killed"), "error": r_kill.get("error"),
                   "active_after": status_after2.get("active_children"), "child_alive": child2_alive})
        try:
            sidecar.call("sessions.close", {"id": sid})
        except Exception:
            pass
        sid = None
    finally:
        if sidecar is not None and sid:
            try:
                sidecar.call("sessions.close", {"id": sid})
            except Exception:
                pass
        if sidecar is not None:
            sidecar.shutdown()


def run_domain(chk, sidecar, page, profile, is_fake):
    if is_fake:
        chk.skip("domain.allowlist_redirect_block", "fakeego_does_not_perform_http_navigation")
        return
    mk = sidecar.call("keys.create", {"name": "platform-domain", "profile": profile, "allowed_domains": ["127.0.0.1"]})
    if not mk.get("ok"):
        chk.check("domain.key_create", False, {"error": mk})
        return
    c = MCPClient(sidecar.url, mk["token"])
    sid = None
    try:
        r = c.tool("session_create", {})
        sid = r["sc"].get("session_id")
        chk.check("domain.session_create", not r["isError"] and bool(sid), {"error": r["error"]})
        r = c.tool("navigate", {"browser_session_id": sid, "url": page.url("/page/safe/first")})
        chk.check("domain.first_allowed_navigate", not r["isError"], {"error": r["error"]})
        sg = sidecar.call("sessions.get", {"id": sid}).get("session") or {}
        chk.check("domain.first_navigate_active", sg.get("state") == "active", {"state": sg.get("state")})
        before_url = str(sg.get("current_url") or "")
        r = c.tool("navigate", {"browser_session_id": sid, "url": page.url("/redirect?name=cross&to=localhost")})
        sg2 = sidecar.call("sessions.get", {"id": sid}).get("session") or {}
        blob = json.dumps(r.get("raw"), ensure_ascii=False)
        chk.check("domain.cross_redirect_denied_same_call",
                  r["isError"] and r["error"] == "domain_not_allowed" and sg2.get("state") == "domain_blocked",
                  {"isError": r["isError"], "error": r["error"], "state": sg2.get("state")})
        chk.check("domain.cross_redirect_no_page_content",
                  "CrossSecret" not in blob and str(sg2.get("current_url") or "") == before_url,
                  {"current_url_unchanged": str(sg2.get("current_url") or "") == before_url,
                   "sentinel_in_response": "CrossSecret" in blob})
        pi = c.tool("page_info", {"browser_session_id": sid})
        sn = c.tool("snapshot", {"browser_session_id": sid})
        chk.check("domain.reads_blocked_after_cross_redirect",
                  pi["isError"] and pi["error"] == "domain_not_allowed" and
                  sn["isError"] and sn["error"] == "domain_not_allowed",
                  {"page_info_error": pi["error"], "snapshot_error": sn["error"]})
        audit = sidecar.call("audit.query", {"key_id": (mk.get("key") or {}).get("id"), "limit": 100})
        rows = [it for it in (audit.get("items") or [])
                if it.get("tool") == "navigate" and it.get("error_code") == "domain_not_allowed"]
        audit_ok = bool(rows) and all(it.get("decision") == "deny" and it.get("result_status") == "denied" and
                                      "CrossSecret" not in str(it.get("result_summary") or "") for it in rows)
        chk.check("domain.audit_denied_no_leak", audit_ok,
                  {"rows": [{"decision": r.get("decision"), "result_status": r.get("result_status"),
                             "result_summary": r.get("result_summary")} for r in rows[:3]]})
        r = c.tool("session_close", {"browser_session_id": sid})
        chk.check("domain.blocked_session_can_close", not r["isError"] and r["sc"].get("state") == "closed",
                  {"error": r["error"]})
        sid = None
        # Same-domain redirect remains allowed.
        r = c.tool("session_create", {})
        sid = r["sc"].get("session_id")
        r = c.tool("navigate", {"browser_session_id": sid, "url": page.url("/redirect?name=same&to=127.0.0.1")})
        pi = c.tool("page_info", {"browser_session_id": sid})
        chk.check("domain.same_domain_redirect_allowed",
                  not r["isError"] and not pi["isError"] and "/page/safe/same" in str(pi["sc"].get("url", "")),
                  {"navigate_error": r["error"], "url": pi["sc"].get("url")})
        c.tool("session_close", {"browser_session_id": sid})
        sid = None
    finally:
        if sid:
            try:
                c.tool("session_close", {"browser_session_id": sid})
            except Exception:
                pass


def main():
    ap = argparse.ArgumentParser(description="EgoLite MCP platform acceptance checks (IPC + MCP).")
    ap.add_argument("--egomcp", required=True, help="path to egomcp binary")
    ap.add_argument("--ego-browser", required=True, help="path to real ego-browser CLI (or fakeego with --allow-fake-ego)")
    ap.add_argument("--profile", default="Default")
    ap.add_argument("--expect-version", default=os.environ.get("EXPECT_VERSION", ""))
    ap.add_argument("--expect-commit", default=os.environ.get("EXPECT_COMMIT", ""))
    ap.add_argument("--allow-fake-ego", action="store_true", help="allow fakeego test double for script self-tests")
    ap.add_argument("--skip-domain", action="store_true")
    ap.add_argument("--out", default="", help="write JSON results to this path")
    ap.add_argument("--keep", action="store_true", help="keep temporary data directory")
    args = ap.parse_args()

    egomcp = os.path.abspath(os.path.expanduser(args.egomcp))
    ego_browser = os.path.abspath(os.path.expanduser(args.ego_browser))
    if not os.path.isfile(egomcp):
        print("platform_checks: egomcp not found: %s" % egomcp, file=sys.stderr)
        return 2
    if not os.path.isfile(ego_browser):
        print("platform_checks: ego-browser not found: %s" % ego_browser, file=sys.stderr)
        return 2
    is_fake = "fakeego" in os.path.basename(ego_browser).lower()
    if is_fake and not args.allow_fake_ego:
        print("platform_checks: fakeego is only allowed with --allow-fake-ego (use a real ego-browser for acceptance)",
              file=sys.stderr)
        return 2

    nonce = hashlib.sha256(("%s-%s" % (time.time(), os.getpid())).encode()).hexdigest()[:8]
    workdir = tempfile.mkdtemp(prefix="egomcp-platform-checks-")
    chk = Checks(args.out)
    sidecar = None
    page = PageServer(nonce)
    spaces_before = None
    try:
        data_dir = os.path.join(workdir, "data")
        sidecar = Sidecar(egomcp, ego_browser, data_dir, free_port(), os.path.join(workdir, "sidecar.log"))
        st = sidecar.wait_ready(15)
        details = {"version": st.get("version"), "commit": st.get("commit"), "pid": st.get("pid"),
                   "ego_browser": ego_browser, "fake_ego": is_fake}
        chk.extra["sidecar"] = details
        chk.check("sidecar.ready", bool(st.get("version")) and bool(st.get("commit")), details)
        if args.expect_version or args.expect_commit:
            ok = (not args.expect_version or st.get("version") == args.expect_version) and \
                 (not args.expect_commit or str(st.get("commit", "")).startswith(args.expect_commit))
            chk.check("sidecar.expected_build", ok,
                      {"version": st.get("version"), "commit": st.get("commit"),
                       "expect_version": args.expect_version, "expect_commit": args.expect_commit})

        doc = sidecar.call("system.doctor", {}, timeout=30)
        chk.extra["doctor"] = {k: doc.get(k) for k in ("ok", "compatible", "cli_available", "run_version",
                                                        "skill_version", "skill_compatible", "probe_ok", "warnings")}
        chk.check("doctor.compatible", doc.get("ok") is True and doc.get("compatible") is True and
                  doc.get("cli_available") is True, chk.extra["doctor"])

        if is_fake:
            chk.skip("spaces.before_after", "fakeego_has_no_real_task_spaces")
        else:
            spaces_before = list_spaces(ego_browser)
            chk.extra["spaces_before"] = spaces_before
            chk.check("spaces.baseline", "error" not in spaces_before and spaces_before.get("own_count") == 0,
                      spaces_before)

        mk = sidecar.call("keys.create", {"name": "platform-checks", "profile": args.profile})
        token = mk.get("token")
        chk.check("key.created_temp", mk.get("ok") is True and bool(token) and token.startswith("egomcp_"),
                  {"key_id": (mk.get("key") or {}).get("id"), "profile": (mk.get("key") or {}).get("profile")})
        if not token:
            raise RuntimeError("keys.create failed: %s" % mk)
        client = MCPClient(sidecar.url, token)

        run_core_chain(chk, sidecar, client, page, is_fake, args.profile)
        run_concurrency(chk, sidecar, client, page, is_fake)
        if args.skip_domain:
            chk.skip("domain.allowlist_redirect_block", "skipped_by_flag")
        else:
            run_domain(chk, sidecar, page, args.profile, is_fake)
        run_cancel_timeout(chk, egomcp, ego_browser, workdir, (lambda t: MCPClient(sidecar.url, t)), page, is_fake)

        if not is_fake and spaces_before is not None:
            after = cleanup_own_spaces(ego_browser) if False else list_spaces(ego_browser)
            chk.extra["spaces_after"] = after
            chk.check("spaces.cleaned_unchanged",
                      after.get("own_count") == spaces_before.get("own_count") and
                      after.get("user_count") == spaces_before.get("user_count"),
                      {"before": spaces_before, "after": after})
    except Exception as e:
        import traceback
        traceback.print_exc()
        chk.check("suite.completed_without_exception", False, {"exception": repr(e)})
    finally:
        if sidecar is not None:
            try:
                sidecar.shutdown()
            except Exception:
                pass
        page.stop()
        if not is_fake and spaces_before is not None:
            try:
                chk.extra["spaces_cleanup_final"] = cleanup_own_spaces(ego_browser)
            except Exception as e:
                chk.extra["spaces_cleanup_error"] = str(e)
        if not args.keep:
            shutil.rmtree(workdir, ignore_errors=True)
        summary = chk.summary()
        chk.extra["summary"] = summary
        chk.extra["host"] = {"platform": sys.platform, "python": sys.version.split()[0]}
        print("SUMMARY %d/%d passed, %d failed, %d skipped" %
              (summary["passed"], summary["total"], summary["failed"], summary["skipped"]), flush=True)
        if args.out:
            out = os.path.abspath(args.out)
            os.makedirs(os.path.dirname(out), exist_ok=True)
            with open(out, "w", encoding="utf-8") as f:
                json.dump({"suite": "platform_checks", "checks": chk.items, "skipped": chk.skips,
                           "extra": chk.extra, "summary": summary}, f, ensure_ascii=False, indent=2)
            print("results: " + out, flush=True)
    return 0 if summary["failed"] == 0 else 1


if __name__ == "__main__":
    sys.exit(main())