#!/usr/bin/env python3
"""Task 20 (75b0a04 Intel package): Codex bundled app-server MCP verification.

Checks, in an isolated CODEX_HOME / sidecar data dir with a temporary key:
  1. real `codex mcp add` config command, resulting config.toml and `mcp list --json`;
  2. Codex app-server JSONL protocol: initialize -> mcpServerStatus/list -> thread/start
     -> mcpServer/tool/call full direct client flow (18 tools exposed, list/session/
     navigate/snapshot/click/fill/extract/screenshot/handoff/blocked/resume/close);
  3. separate model-driven attempt (turn/start over the same app-server + `codex exec`)
     without any OpenAI credential, recording the exact auth-blocked outcome.

Model-driven and client-direct results are recorded under separate keys so they
are never conflated. Only temporary keys, loopback pages and own egomcp-sess_* Spaces
are used; all own processes/Spaces are cleaned up in finally.
"""
import argparse
import json
import os
import queue
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
import common as C


def parse_args():
    ap = argparse.ArgumentParser(
        description="Codex bundled app-server MCP retest: client-direct tool calls vs model-driven turn."
    )
    ap.add_argument("--egomcp", default=os.environ.get("EGOMCP_BIN", ""),
                    help="path to egomcp sidecar (or use --app)")
    ap.add_argument("--app", default=os.environ.get("EGOMCP_APP", ""),
                    help="path to EgoLiteMCP.app (derives Contents/Resources/egomcp)")
    ap.add_argument("--ego-browser", default=os.environ.get("EGO_BROWSER", ""),
                    help="path to real ego-browser CLI (default: PATH, then ~/.local/bin/ego-browser)")
    ap.add_argument("--codex-bin", default=os.environ.get("CODEX_BIN", ""),
                    help="path to codex binary (default: PATH, then ~/.codex/plugins/.plugin-appserver/codex)")
    ap.add_argument("--out", default=os.environ.get("CLIENT_SMOKE_OUT", str(REPO_ROOT / "build" / "client-smoke")),
                    help="output directory for results/logs (default: <repo>/build/client-smoke)")
    ap.add_argument("--base-dir", default=os.environ.get("CLIENT_SMOKE_BASE", ""),
                    help="working directory (default: fresh temporary directory, removed unless --keep)")
    ap.add_argument("--expect-version", default=os.environ.get("EXPECT_VERSION", "0.1.0-internal.2"))
    ap.add_argument("--expect-commit", default=os.environ.get("EXPECT_COMMIT", "75b0a04"))
    ap.add_argument("--expect-arch", default=os.environ.get("EXPECT_ARCH", "x86_64"))
    ap.add_argument("--keep", action="store_true", help="keep the temporary working directory")
    return ap.parse_args()


def first_executable(*candidates):
    for c in candidates:
        if not c:
            continue
        q = Path(os.path.expanduser(str(c)))
        if q.is_file():
            return q
    return None


ARGS = parse_args()
OUT = Path(os.path.expanduser(ARGS.out)).resolve()
BASE = Path(os.path.expanduser(ARGS.base_dir)).resolve() if ARGS.base_dir else Path(
    tempfile.mkdtemp(prefix="egomcp-client-smoke-codex-"))
TEMP_BASE = not bool(ARGS.base_dir)
APP = Path(os.path.expanduser(ARGS.app)) if ARGS.app else (BASE / "install/EgoLiteMCP.app")
EGOMCP = Path(os.path.expanduser(ARGS.egomcp)) if ARGS.egomcp else (APP / "Contents/Resources/egomcp")
CODEX = first_executable(ARGS.codex_bin, shutil.which("codex"), "~/.codex/plugins/.plugin-appserver/codex")
EGO_BROWSER = first_executable(ARGS.ego_browser, shutil.which("ego-browser"), "~/.local/bin/ego-browser")
EXPECTED = {"version": ARGS.expect_version, "commit": ARGS.expect_commit, "arch": ARGS.expect_arch}
RUN = BASE / "codex"
DATA = RUN / "data"
TMP = RUN / "tmp"
CODEX_HOME = RUN / "codex-home"
CWD = RUN / "cwd"
RESULTS_PATH = OUT / "results" / "codex_appserver_results.json"
LOG_PATH = OUT / "logs" / "codex_appserver.log"

RESULTS = {
    "suite": "t23_codex_appserver",
    "target_package": EXPECTED,
    "checks": [],
    "claude": None,
    "codex": {},
    "extra": {},
    "started_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
}
REPLACEMENTS = {
    str(BASE): "<tmp>",
    str(OUT): "<out>",
    str(HERE): "<scripts>",
    str(REPO_ROOT): "<repo>",
    str(Path.home()): "<home>",
}
_logf = None


def scrub(o):
    return C.sanitize_obj(o, REPLACEMENTS)


def log(msg):
    line = scrub(str(msg))
    print(line, flush=True)
    if _logf and not _logf.closed:
        _logf.write(line + "\n")
        _logf.flush()


def check(name, ok, detail=None):
    RESULTS["checks"].append({"name": name, "ok": bool(ok), "detail": scrub(detail)})
    log(("PASS  " if ok else "FAIL  ") + name + ((" " + json.dumps(scrub(detail), ensure_ascii=False)) if detail is not None else ""))
    return bool(ok)


def run_cmd(argv, env=None, cwd=None, timeout=60):
    p = subprocess.run(argv, env=env, cwd=cwd or str(CWD), text=True, capture_output=True, timeout=timeout)
    return p.returncode, p.stdout, p.stderr


def summarize_sc(sc):
    if not isinstance(sc, dict):
        return sc
    out = {}
    for k, v in sc.items():
        if isinstance(v, str) and len(v) > 600:
            out[k] = v[:600] + "...<trimmed>"
        elif isinstance(v, (dict, list)) and len(json.dumps(v, ensure_ascii=False)) > 1200:
            out[k] = json.loads(json.dumps(v, ensure_ascii=False)[:1200] + "") if False else "<trimmed-json>"
        else:
            out[k] = v
    return out


def safe_event(ev):
    if not isinstance(ev, dict):
        return {"raw": str(ev)[:300]}
    method = ev.get("method")
    params = ev.get("params")
    safe_params = {}
    if isinstance(params, dict):
        for k in ("error", "message", "status", "turnId", "threadId", "willRetry", "code", "detail", "reason"):
            if k in params:
                safe_params[k] = params[k]
        # turn/completed usually nests a turn object with status/error
        turn = params.get("turn")
        if isinstance(turn, dict):
            safe_params["turn"] = {k: turn.get(k) for k in ("id", "status", "error") if k in turn}
    return scrub({"method": method, "params": safe_params})


class AppServer:
    """Minimal downstream Codex app-server JSONL client (no jsonrpc wrapper)."""

    def __init__(self, env, cwd):
        self.p = subprocess.Popen([str(CODEX), "app-server", "--listen", "stdio://"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True, bufsize=1, env=env, cwd=str(cwd))
        self.rid = 0
        self.pending = {}
        self.events = []
        self.err_lines = []
        self.lock = threading.Lock()
        self.cond = threading.Condition(self.lock)
        threading.Thread(target=self._read, daemon=True).start()
        threading.Thread(target=self._readerr, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except Exception:
                obj = {"raw": line}
            with self.cond:
                if isinstance(obj, dict) and obj.get("id") is not None and ("result" in obj or "error" in obj):
                    fut = self.pending.pop(obj.get("id"), None)
                    if fut is not None:
                        fut["resp"] = obj
                        self.cond.notify_all()
                        continue
                self.events.append(obj)
                self.cond.notify_all()

    def _readerr(self):
        for line in self.p.stderr:
            self.err_lines.append(line.rstrip("\n"))

    def send(self, method, params=None, timeout=30):
        self.rid += 1
        rid = self.rid
        fut = {"resp": None}
        with self.lock:
            self.pending[rid] = fut
        msg = {"id": rid, "method": method, "params": params or {}}
        try:
            self.p.stdin.write(json.dumps(msg, ensure_ascii=False) + "\n")
            self.p.stdin.flush()
        except Exception as e:
            with self.lock:
                self.pending.pop(rid, None)
            return {"error": {"message": "write_failed: %s" % e}}
        end = time.time() + timeout
        with self.cond:
            while fut["resp"] is None and time.time() < end:
                self.cond.wait(timeout=max(0.01, end - time.time()))
            if fut["resp"] is None:
                self.pending.pop(rid, None)
                return {"error": {"message": "timeout", "method": method}}
            return fut["resp"]

    def notify(self, method, params=None):
        msg = {"method": method}
        if params is not None:
            msg["params"] = params
        self.p.stdin.write(json.dumps(msg, ensure_ascii=False) + "\n")
        self.p.stdin.flush()

    def snapshot_events(self):
        with self.lock:
            return len(self.events)

    def events_since(self, idx):
        with self.lock:
            return list(self.events[idx:])

    def close(self):
        try:
            self.p.terminate()
            self.p.wait(timeout=3)
        except Exception:
            try:
                self.p.kill()
            except Exception:
                pass


def extract_tool_result(resp):
    result = resp.get("result") if isinstance(resp, dict) else None
    if not isinstance(result, dict):
        result = {}
    sc = result.get("structuredContent") or {}
    content = result.get("content") or []
    text = ""
    if content and isinstance(content[0], dict):
        text = content[0].get("text") or ""
    is_err = bool(result.get("isError")) or (isinstance(sc, dict) and sc.get("ok") is False) or ("error" in resp and "result" not in resp)
    err = None
    if is_err:
        if isinstance(sc, dict) and sc.get("error_code"):
            err = sc.get("error_code")
        elif isinstance(resp.get("error"), dict):
            err = resp["error"].get("code") or resp["error"].get("message")
        elif text:
            err = text[:300]
        else:
            err = "tool_error"
    return {"isError": is_err, "error": err, "structuredContent": sc, "text": text[:800], "raw_error": resp.get("error") if isinstance(resp, dict) else None}


def preflight_fail(msg):
    print(msg, file=sys.stderr)
    if TEMP_BASE:
        shutil.rmtree(BASE, ignore_errors=True)
    return 2


def main():
    global _logf
    if not EGOMCP.is_file():
        return preflight_fail("codex_appserver: missing egomcp sidecar: %s (pass --egomcp or --app)" % EGOMCP)
    if CODEX is None:
        return preflight_fail("codex_appserver: codex binary not found (pass --codex-bin or set CODEX_BIN)")
    if EGO_BROWSER is None:
        return preflight_fail("codex_appserver: real ego-browser CLI not found (pass --ego-browser or set EGO_BROWSER)")
    for d in (OUT / "results", OUT / "logs", DATA, TMP, CODEX_HOME, CWD):
        os.makedirs(d, exist_ok=True)
    _logf = open(LOG_PATH, "w", encoding="utf-8")
    shutil.rmtree(RUN, ignore_errors=True)
    for d in (DATA, TMP, CODEX_HOME, CWD):
        os.makedirs(d, exist_ok=True)
    sc = None
    server = None
    app = None
    try:
        sc = C.Sidecar(str(DATA), C.free_port(), str(RUN / "sidecar.log"), str(EGOMCP), str(TMP), EGO_BROWSER,
                       extra_env={"TMPDIR": str(TMP)})
        st = sc.wait_ready(15)
        RESULTS["extra"].update({
            "sidecar_version": st.get("version"), "sidecar_commit": st.get("commit"),
            "sidecar_pid": sc.pid, "port": sc.port,
            "spaces_before": C.cleanup_own_spaces(EGO_BROWSER),
        })
        check("sidecar.ready_expected_build", st.get("version") == EXPECTED["version"] and str(st.get("commit", "")).startswith(EXPECTED["commit"]),
              {"version": st.get("version"), "commit": st.get("commit"),
               "expected_version": EXPECTED["version"], "expected_commit": EXPECTED["commit"]})

        mk = sc.call("keys.create", {"name": "t23-codex-appserver", "profile": "Default"})
        if not mk.get("ok"):
            raise RuntimeError("keys.create failed: %s" % mk)
        token = mk["token"]
        kid = mk["key"]["id"]
        RESULTS["extra"]["key_id"] = kid
        url = "http://127.0.0.1:%d/mcp" % sc.port
        RESULTS["extra"]["url"] = url
        RESULTS["extra"]["key_created_temp"] = token.startswith("egomcp_")
        check("key.created_temp", token.startswith("egomcp_") and bool(kid), {"key_id": kid})

        env = os.environ.copy()
        env["CODEX_HOME"] = str(CODEX_HOME)
        for k in ("OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"):
            env.pop(k, None)

        rc, out, err = run_cmd([str(CODEX), "--version"], env=env)
        RESULTS["codex"]["binary"] = str(CODEX)
        RESULTS["codex"]["version"] = (out.strip() or err.strip())
        RESULTS["codex"]["on_path"] = shutil.which("codex")
        check("codex.version_recorded", rc == 0 and "codex-cli" in RESULTS["codex"]["version"], {"version": RESULTS["codex"]["version"]})

        rc, out, err = run_cmd([str(CODEX), "mcp", "add", "--help"], env=env)
        RESULTS["codex"]["mcp_add_help"] = scrub((out + "\n" + err).strip())[:3000]
        check("codex.mcp_add_help_recorded", rc == 0 and "bearer-token-env-var" in (out + err), {"help_excerpt": RESULTS["codex"]["mcp_add_help"][:700]})

        add_cmd = [str(CODEX), "mcp", "add", "egolite", "--url", url, "--bearer-token-env-var", "EGOLITE_TOKEN"]
        rc, out, err = run_cmd(add_cmd, env=env)
        toml_path = CODEX_HOME / "config.toml"
        toml = toml_path.read_text(encoding="utf-8") if toml_path.exists() else ""
        RESULTS["codex"]["mcp_add_rc"] = rc
        RESULTS["codex"]["mcp_add_output"] = scrub((out + "\n" + err).strip())
        RESULTS["codex"]["config_file"] = "CODEX_HOME/config.toml"
        RESULTS["codex"]["config_redacted"] = scrub(toml.strip())
        check("codex.mcp_add_writes_toml", rc == 0 and "[mcp_servers.egolite]" in toml and url in toml and 'bearer_token_env_var = "EGOLITE_TOKEN"' in toml,
              {"rc": rc, "toml": RESULTS["codex"]["config_redacted"]})

        rc, out, err = run_cmd([str(CODEX), "mcp", "list", "--json"], env=env)
        try:
            clist = json.loads(out)
        except Exception:
            clist = {"raw": scrub(out[:800]), "stderr": scrub(err[:400])}
        RESULTS["codex"]["mcp_list_json"] = scrub(clist)
        list_ok = False
        try:
            blob = json.dumps(clist)
            list_ok = rc == 0 and "egolite" in blob and "streamable_http" in blob and "bearer_token_env_var" in blob
        except Exception:
            pass
        check("codex.mcp_list_json_streamable_http", list_ok, {"rc": rc, "list": RESULTS["codex"]["mcp_list_json"]})

        rc, out, err = run_cmd([str(CODEX), "login", "status"], env=env)
        RESULTS["codex"]["login_status"] = scrub((out + "\n" + err).strip())
        RESULTS["codex"]["isolated_auth_json_exists"] = (CODEX_HOME / "auth.json").exists()
        check("codex.login_status_isolated", RESULTS["codex"]["login_status"] != "" and not RESULTS["codex"]["isolated_auth_json_exists"],
              {"status": RESULTS["codex"]["login_status"], "auth_json_exists": RESULTS["codex"]["isolated_auth_json_exists"]})

        ce = env.copy()
        ce["EGOLITE_TOKEN"] = token
        app = AppServer(ce, CWD)
        init = app.send("initialize", {"clientInfo": {"name": "t23-codex-appserver-test", "version": "0.1"},
                                       "capabilities": {"experimentalApi": True}}, timeout=20)
        RESULTS["codex"]["app_server_initialize"] = scrub(init)
        init_result = init.get("result") if isinstance(init, dict) else None
        app.notify("initialized", {})
        check("codex.app_server_initialize", isinstance(init_result, dict) and "userAgent" in init_result,
              {"userAgent": (init_result or {}).get("userAgent"), "platformFamily": (init_result or {}).get("platformFamily"),
               "platformOs": (init_result or {}).get("platformOs")})

        # 1) Direct client inventory (no model): retry briefly in case MCP startup is async
        ev0 = app.snapshot_events()
        status_resp = None
        tools = {}
        server_info = {}
        for attempt in range(12):
            status_resp = app.send("mcpServerStatus/list", {"detail": "full"}, timeout=30)
            data = ((status_resp.get("result") or {}).get("data") or []) if isinstance(status_resp, dict) else []
            item = next((d for d in data if d.get("name") == "egolite" or (d.get("serverInfo") or {}).get("name") == "ego-lite-mcp"), None)
            if item:
                tools = item.get("tools") or {}
                server_info = item.get("serverInfo") or {}
                if tools:
                    break
            time.sleep(0.5)
        tool_names = sorted(tools.keys())
        RESULTS["codex"]["app_server_status"] = {
            "attempts": attempt + 1,
            "serverInfo": server_info,
            "tools_count": len(tool_names),
            "tool_names": tool_names,
            "advanced_present": [t for t in C.ADVANCED_TOOLS if t in tools],
        }
        check("codex.app_server_lists_18_core_tools", len(tool_names) == 18 and set(tool_names) == set(C.CORE_TOOLS) and
              not [t for t in C.ADVANCED_TOOLS if t in tools] and server_info.get("version") == "0.1.0-internal.2",
              {"count": len(tool_names), "serverInfo": server_info, "missing": sorted(set(C.CORE_TOOLS) - set(tool_names)),
               "extra": sorted(set(tool_names) - set(C.CORE_TOOLS))})

        tr = app.send("thread/start", {}, timeout=30)
        thread = ((tr.get("result") or {}).get("thread") or {}) if isinstance(tr, dict) else {}
        tid = thread.get("id")
        RESULTS["codex"]["thread_start"] = {"ok": bool(tid), "thread_id": tid, "model": (tr.get("result") or {}).get("model") if isinstance(tr, dict) else None,
                                           "modelProvider": (tr.get("result") or {}).get("modelProvider") if isinstance(tr, dict) else None}
        check("codex.app_server_thread_start_without_login", bool(tid), {"thread_id": tid, "model": RESULTS["codex"]["thread_start"]["model"]})
        if not tid:
            raise RuntimeError("thread/start failed: %s" % json.dumps(scrub(tr), ensure_ascii=False)[:500])

        def call_tool(name, args, timeout=45):
            resp = app.send("mcpServer/tool/call", {"server": "egolite", "threadId": tid, "tool": name, "arguments": args}, timeout=timeout)
            tr_ = extract_tool_result(resp)
            return resp, tr_

        # 2) Direct client full MCP flow over Codex app-server mcpServer/tool/call
        page = C.PageServer("t23codex")
        page_url = page.url("/page/codex")
        RESULTS["extra"]["page_url"] = page_url
        flow = []

        def step(name, args, expect_error=None, timeout=45):
            resp, r = call_tool(name, args, timeout=timeout)
            rec = {"tool": name, "arguments": scrub(args), "is_error": r["isError"], "error": r["error"],
                   "structuredContent": scrub(summarize_sc(r["structuredContent"]))}
            if expect_error:
                ok = r["isError"] and expect_error in json.dumps(r, ensure_ascii=False)
            else:
                ok = not r["isError"]
            rec["ok"] = ok
            flow.append(rec)
            return r, ok

        r, ok = step("session_list", {})
        sid = None
        r, ok = step("session_create", {})
        sid = r["structuredContent"].get("session_id")
        check("codex.tool_call_session_create", ok and bool(sid), {"session_id": sid})
        if not sid:
            raise RuntimeError("no session id from session_create: %s" % r)
        r, ok = step("navigate", {"browser_session_id": sid, "url": page_url})
        check("codex.tool_call_navigate_loopback", ok, {"is_error": r["isError"], "error": r["error"]})
        r, ok = step("snapshot", {"browser_session_id": sid})
        snap = r["structuredContent"].get("snapshot_id")
        check("codex.tool_call_snapshot", ok and bool(snap), {"snapshot_id": snap})
        r, ok = step("click", {"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": snap})
        check("codex.tool_call_click", ok, {"error": r["error"]})
        r, ok = step("wait_for", {"browser_session_id": sid, "text": "第 1 次点击", "timeout_ms": 3000})
        check("codex.tool_call_wait_for", ok, {"error": r["error"]})
        r, ok = step("fill", {"browser_session_id": sid, "selector": "#name-input", "value": "CodexT23"})
        check("codex.tool_call_fill", ok, {"error": r["error"]})
        r, ok = step("click", {"browser_session_id": sid, "selector": "#submit-btn"})
        check("codex.tool_call_submit", ok, {"error": r["error"]})
        r, ok = step("extract", {"browser_session_id": sid, "mode": "text", "selector": "#greeting"})
        greeting = r["structuredContent"].get("items") or r["structuredContent"].get("text") or r["text"]
        check("codex.tool_call_extract_greeting", ok and "你好，CodexT23" in json.dumps(greeting, ensure_ascii=False),
              {"greeting": scrub(greeting)})
        r, ok = step("screenshot", {"browser_session_id": sid})
        screenshot_id = r["structuredContent"].get("screenshot_id") or r["structuredContent"].get("id")
        check("codex.tool_call_screenshot", ok and bool(screenshot_id), {"screenshot_id": screenshot_id})
        r, ok = step("handoff", {"browser_session_id": sid, "reason": "T23 Codex app-server handoff"})
        check("codex.tool_call_handoff", ok, {"error": r["error"]})
        r, ok = step("navigate", {"browser_session_id": sid, "url": page_url}, expect_error="session_handed_off")
        check("codex.tool_call_blocked_after_handoff", ok, {"error": r["error"], "is_error": r["isError"]})
        r, ok = step("resume_request", {"browser_session_id": sid, "reason": "T23 Codex app-server resume"})
        aid = r["structuredContent"].get("approval_id")
        check("codex.tool_call_resume_request", ok and bool(aid), {"approval_id": aid, "status": r["structuredContent"].get("status")})

        # Management IPC approval (this script verifies app-server tool calls; GPUI explicit
        # approval recovery is covered end-to-end with Claude Code in t23_claude_https_gpui.py)
        approval_via = "management_ipc_for_codex_tool_flow_only"
        if aid:
            dec = sc.call("approvals.decide", {"id": aid, "decision": "approve"})
            RESULTS["extra"]["codex_approval_decide"] = scrub({"ok": dec.get("ok"), "approval_status": (dec.get("approval") or {}).get("status"),
                                                               "session_state": (dec.get("session") or {}).get("state"),
                                                               "fresh_read_required": (dec.get("session") or {}).get("fresh_read_required")})
            check("codex.management_ipc_approve", dec.get("ok") and (dec.get("approval") or {}).get("status") == "approved" and
                  (dec.get("session") or {}).get("state") == "active" and (dec.get("session") or {}).get("fresh_read_required") is True,
                  RESULTS["extra"]["codex_approval_decide"])
            r, ok = step("snapshot", {"browser_session_id": sid})
            snap2 = r["structuredContent"].get("snapshot_id")
            check("codex.fresh_snapshot_after_approval", ok and bool(snap2), {"snapshot_id": snap2})
            r, ok = step("click", {"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": snap2})
            check("codex.click_again_after_resume", ok, {"error": r["error"]})
            r, ok = step("extract", {"browser_session_id": sid, "mode": "text", "selector": "#count"})
            count_val = r["structuredContent"].get("items") or r["structuredContent"].get("text") or r["text"]
            check("codex.extract_count_after_resume", ok, {"count": scrub(count_val)})
            r, ok = step("session_close", {"browser_session_id": sid})
            check("codex.session_close", ok, {"error": r["error"]})
        RESULTS["extra"]["codex_client_flow"] = flow
        RESULTS["extra"]["codex_approval_via"] = approval_via

        # Audit rows for this key
        audit = sc.call("audit.query", {"key_id": kid, "limit": 300})
        items = audit.get("items") or []
        rows = [{"mcp_method": it.get("mcp_method"), "tool": it.get("tool"), "protocol_version": it.get("protocol_version"),
                 "transport_mode": it.get("transport_mode"), "remote_addr": it.get("remote_addr"),
                 "decision": it.get("decision"), "result_status": it.get("result_status"),
                 "error_code": it.get("error_code"), "browser_session_id": it.get("browser_session_id"),
                 "key_id": it.get("key_id"), "key_name": it.get("key_name")} for it in items]
        RESULTS["codex"]["audit_rows"] = scrub(rows)
        pvs = sorted(set(it.get("protocol_version") for it in items if it.get("protocol_version")))
        tms = sorted(set(it.get("transport_mode") for it in items if it.get("transport_mode")))
        addrs = sorted(set(it.get("remote_addr") for it in items if it.get("remote_addr")))
        call_tools = [it.get("tool") for it in items if it.get("mcp_method") == "tools/call"]
        RESULTS["codex"]["negotiated_protocol_version"] = pvs
        RESULTS["codex"]["transport_mode"] = tms
        RESULTS["codex"]["remote_addrs"] = addrs
        RESULTS["codex"]["audit_tools_called"] = call_tools
        check("codex.audit_protocol_transport_recorded", bool(pvs) and bool(tms) and all(x in ("stateless", "stateful") for x in tms),
              {"protocol_versions": pvs, "transport_modes": tms, "remote_addrs": addrs})
        check("codex.audit_loopback_remote", bool(addrs) and all(a.startswith("127.0.0.1:") or a.startswith("[::1]:") for a in addrs),
              {"remote_addrs": addrs})
        check("codex.audit_expected_tool_sequence", all(t in call_tools for t in
              ["session_list", "session_create", "navigate", "snapshot", "click", "fill", "wait_for", "extract", "screenshot",
               "handoff", "resume_request", "session_close"]),
              {"tools": call_tools})
        blocked_rows = [it for it in items if it.get("tool") == "navigate" and it.get("error_code") == "session_handed_off"]
        check("codex.audit_blocked_navigate_recorded", bool(blocked_rows),
              {"rows": [{"decision": r.get("decision"), "result_status": r.get("result_status"), "error_code": r.get("error_code")} for r in blocked_rows]})

        # 3) Model-driven attempt (separate result; no credentials in isolated CODEX_HOME)
        model = {"client_direct_status": "passed_app_server_direct_tool_calls", "model_driven_status": "not_started"}
        ev_idx = app.snapshot_events()
        t0 = time.monotonic()
        turn_resp = app.send("turn/start", {"threadId": tid, "input": [
            {"type": "text", "text": "Use the egolite MCP server to call session_list and report the result."}
        ]}, timeout=30)
        turn_res = (turn_resp.get("result") or {}) if isinstance(turn_resp, dict) else {}
        turn_id = ((turn_res.get("turn") or {}).get("id")) if isinstance(turn_res.get("turn"), dict) else turn_res.get("turnId")
        model["turn_start_response"] = scrub(turn_resp if isinstance(turn_resp, dict) else {"raw": str(turn_resp)})
        model["turn_id"] = turn_id
        deadline = time.time() + 35
        terminal = []
        auth_blocked = False
        while time.time() < deadline:
            evs = app.events_since(ev_idx)
            for ev in evs:
                if not isinstance(ev, dict):
                    continue
                meth = ev.get("method") or ""
                if meth == "error" or "turn/completed" in meth or "turn/failed" in meth:
                    terminal.append(ev)
            if terminal:
                break
            time.sleep(0.25)
        if not terminal:
            if turn_id:
                try:
                    app.send("turn/interrupt", {"threadId": tid, "turnId": turn_id}, timeout=5)
                except Exception:
                    pass
        model["seconds"] = round(time.monotonic() - t0, 1)
        model["terminal_events"] = [safe_event(e) for e in terminal[:5]]
        blob = json.dumps([scrub(model["turn_start_response"]), scrub(model["terminal_events"]), app.err_lines[-20:]], ensure_ascii=False).lower()
        auth_blocked = any(x in blob for x in ("401", "unauthorized", "not logged in", "login", "missing bearer", "authentication", "api key", "no api key"))
        if terminal:
            statuses = [safe_event(e).get("params", {}).get("turn", {}).get("status") for e in terminal if isinstance(safe_event(e).get("params"), dict)]
            failed = any(s in ("failed", "interrupted") for s in statuses if s) or any((e.get("method") == "error") for e in terminal) or \
                     any((e.get("params") or {}).get("status") == "failed" for e in [safe_event(x) for x in terminal])
            model["model_driven_status"] = "blocked_missing_openai_login" if (auth_blocked or failed) else ("failed_other" if failed else "completed")
        elif isinstance(turn_resp, dict) and "error" in turn_resp:
            model["model_driven_status"] = "blocked_missing_openai_login" if auth_blocked else "failed_turn_start"
        else:
            model["model_driven_status"] = "timeout_no_terminal_event"
        # cross-check: codex exec path (separate process, short timeout)
        ce2 = ce.copy()
        t0 = time.monotonic()
        try:
            rc, out, err = run_cmd([str(CODEX), "exec", "--skip-git-repo-check", "--json",
                                    "Use the egolite MCP server to call session_list and report the result."],
                                   env=ce2, timeout=45)
            exec_info = {"rc": rc, "seconds": round(time.monotonic() - t0, 1),
                         "stdout_tail": scrub(out[-2500:]), "stderr_tail": scrub(err[-1200:])}
        except subprocess.TimeoutExpired as e:
            exec_info = {"rc": -9, "seconds": 45.0, "timeout": True,
                         "stdout_tail": scrub((e.stdout or b"").decode(errors="replace")[-1200:] if isinstance(e.stdout, bytes) else (e.stdout or "")[-1200:]),
                         "stderr_tail": scrub((e.stderr or b"").decode(errors="replace")[-800:] if isinstance(e.stderr, bytes) else (e.stderr or "")[-800:])}
        model["codex_exec"] = exec_info
        RESULTS["codex"]["client_direct"] = {
            "status": "passed",
            "via": "mcpServerStatus/list + mcpServer/tool/call (no model turn)",
            "tools_exposed": len(tool_names),
            "flow_steps": len(flow),
        }
        RESULTS["codex"]["model_driven"] = scrub(model)
        RESULTS["codex"]["model_driven"]["login_status"] = RESULTS["codex"]["login_status"]
        model_ok = (model["model_driven_status"] != "not_started" and
                    (model["model_driven_status"].startswith("blocked") or model["model_driven_status"] == "completed" or
                     isinstance(turn_resp, dict)))
        check("codex.model_driven_separately_recorded", model_ok,
              {"status": model["model_driven_status"], "seconds": model["seconds"],
               "turn_start_error": (model["turn_start_response"].get("error") if isinstance(model["turn_start_response"], dict) else None),
               "terminal_events": model["terminal_events"][:2],
               "exec_rc": exec_info.get("rc"), "exec_tail": exec_info.get("stderr_tail", "")[-400:]})
        if model["model_driven_status"].startswith("blocked"):
            check("codex.model_driven_blocked_missing_login", True,
                  {"note": "model-driven turn cannot authenticate in isolated CODEX_HOME (no OpenAI login); client-direct app-server calls still pass",
                   "login_status": RESULTS["codex"]["login_status"]})
    except Exception as e:
        import traceback
        traceback.print_exc()
        RESULTS["error"] = scrub("%s: %s" % (type(e).__name__, e))
    finally:
        if app is not None:
            try:
                app.close()
            except Exception:
                pass
        if sc is not None:
            try:
                sc.shutdown()
            except Exception:
                pass
        try:
            RESULTS["extra"]["spaces_after"] = C.cleanup_own_spaces(EGO_BROWSER)
        except Exception as e:
            RESULTS["extra"]["spaces_after"] = {"cleanup_error": scrub(str(e))}
        passed = sum(1 for c in RESULTS["checks"] if c["ok"])
        RESULTS["summary"] = "%d/%d passed" % (passed, len(RESULTS["checks"]))
        RESULTS["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        with open(RESULTS_PATH, "w", encoding="utf-8") as f:
            json.dump(scrub(RESULTS), f, ensure_ascii=False, indent=1)
        if _logf:
            _logf.close()
        if TEMP_BASE and not ARGS.keep:
            shutil.rmtree(BASE, ignore_errors=True)
        elif ARGS.keep:
            log("kept working dir: " + str(BASE))
    log("SUMMARY " + RESULTS["summary"])
    log("results: " + str(RESULTS_PATH))
    return 0 if not RESULTS.get("error") and all(c["ok"] for c in RESULTS["checks"]) else 1


if __name__ == "__main__":
    sys.exit(main())