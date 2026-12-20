#!/usr/bin/env python3
"""Task 20 (75b0a04 Intel package): Claude Code over loopback HTTPS reverse proxy +
GPUI offscreen explicit approval recovery.

Real components:
  - installed 0.1.0-internal.2 (75b0a04) x86_64 EgoLiteMCP.app embedded egomcp sidecar
  - real ego-browser 0.6.5.30 (only own egomcp-sess_* Spaces + loopback pages)
  - real Claude Code CLI in isolated CLAUDE_CONFIG_DIR, no ANTHROPIC_API_KEY override
  - OpenSSL throwaway test CA + loopback TLS reverse proxy (https://localhost:<port>/mcp)
  - offscreen GPUI acceptance harness (real desktop UI) for explicit amber approval button click

Flow: Part 1 Claude Code via HTTPS: session_create -> navigate -> snapshot -> click ->
wait_for -> fill -> submit click -> extract -> screenshot -> handoff -> blocked navigate
-> resume_request. Then GPUI History approval modal (620px centered), explicit "授权并继续" click (not IPC),
verify state/audit session.resumed actor=local_user. Then Part 2 Claude Code via HTTPS:
fresh snapshot -> click -> extract -> session_close. Also quick negative auth/proxy checks.
"""
import argparse
import json
import os
import re
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.error
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
import common as C


def parse_args():
    ap = argparse.ArgumentParser(
        description="Claude Code over loopback HTTPS reverse proxy + GPUI offscreen explicit approval retest."
    )
    ap.add_argument("--egomcp", default=os.environ.get("EGOMCP_BIN", ""),
                    help="path to egomcp sidecar (or use --app)")
    ap.add_argument("--app", default=os.environ.get("EGOMCP_APP", ""),
                    help="path to EgoLiteMCP.app (derives Contents/Resources/egomcp)")
    ap.add_argument("--ego-browser", default=os.environ.get("EGO_BROWSER", ""),
                    help="path to real ego-browser CLI (default: PATH, then ~/.local/bin/ego-browser)")
    ap.add_argument("--claude-bin", default=os.environ.get("CLAUDE_BIN", ""),
                    help="path to Claude Code CLI (default: PATH, then ~/.local/bin/claude)")
    ap.add_argument("--harness-bin", default=os.environ.get("CLIENT_SMOKE_HARNESS_BIN", os.environ.get("HARNESS_BIN", "")),
                    help="path to the offscreen GPUI acceptance harness binary")
    ap.add_argument("--gui-tools", default=os.environ.get("CLIENT_SMOKE_GUI_TOOLS", os.environ.get("GUI_HARNESS_TOOLS", "")),
                    help="directory containing g2lib.py for the offscreen GPUI harness")
    ap.add_argument("--out", default=os.environ.get("CLIENT_SMOKE_OUT", str(REPO_ROOT / "build" / "client-smoke")),
                    help="output directory for results/logs/screenshots (default: <repo>/build/client-smoke)")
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
    tempfile.mkdtemp(prefix="egomcp-client-smoke-claude-"))
TEMP_BASE = not bool(ARGS.base_dir)
APP = Path(os.path.expanduser(ARGS.app)) if ARGS.app else (BASE / "install/EgoLiteMCP.app")
EGOMCP = Path(os.path.expanduser(ARGS.egomcp)) if ARGS.egomcp else (APP / "Contents/Resources/egomcp")
EGO_BROWSER = first_executable(ARGS.ego_browser, shutil.which("ego-browser"), "~/.local/bin/ego-browser")
CLAUDE_BIN = first_executable(ARGS.claude_bin, shutil.which("claude"), "~/.local/bin/claude")
EXPECTED = {"version": ARGS.expect_version, "commit": ARGS.expect_commit, "arch": ARGS.expect_arch}
HARNESS_BIN = Path(os.path.expanduser(ARGS.harness_bin)) if ARGS.harness_bin else None
if ARGS.gui_tools:
    GUI_TOOLS = Path(os.path.expanduser(ARGS.gui_tools))
elif (HERE / "g2lib.py").is_file():
    # Portable copy bundled with scripts/client-smoke.
    GUI_TOOLS = HERE
else:
    GUI_TOOLS = None
g2lib = None
if GUI_TOOLS is not None and (GUI_TOOLS / "g2lib.py").is_file():
    sys.path.insert(0, str(GUI_TOOLS))
    try:
        import g2lib  # type: ignore
    except Exception:
        g2lib = None
import gui_vision

RUN = BASE / "claude-gpui"
GUI_BASE = BASE / "claude-gpui-harness"
TLS_DIR = RUN / "tls"
CFG_DIR = RUN / "claude-config"
CWD = RUN / "cwd"
SHOTS = OUT / "screenshots"
RESULTS_PATH = OUT / "results" / "claude_https_gpui_results.json"
AUDIT_PATH = OUT / "results" / "audit_claude.json"
LOG_PATH = OUT / "logs" / "claude_https_gpui.log"
TTL = 45
ACCENT = 0x2563eb
# Scheme-1 approval primary button colors (light / dark tokens).
APPROVAL_PRIMARY_LIGHT = 0xb45309
APPROVAL_PRIMARY_DARK = 0xd88a2d

RESULTS = {
    "suite": "t23_claude_https_gpui",
    "target_package": EXPECTED,
    "checks": [],
    "claude": {},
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
CURL = shutil.which("curl") or "/usr/bin/curl"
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
    p = subprocess.run(argv, env=env, cwd=str(cwd or CWD), text=True, capture_output=True, timeout=timeout)
    return p.returncode, p.stdout, p.stderr


def h_ipc(h, method, params=None):
    r = h.sidecar(method, params or {})
    if not isinstance(r, dict):
        raise RuntimeError("harness sidecar IPC error: " + str(r)[:300])
    if r.get("ipc_ok") is False:
        raise RuntimeError("harness sidecar IPC failed: " + json.dumps(scrub(r), ensure_ascii=False)[:400])
    return r.get("result") or {}


def wait_state(h, pred, timeout=6.0, interval=0.04):
    t0 = time.monotonic()
    last = None
    while time.monotonic() - t0 < timeout:
        st = h.state()
        last = st
        try:
            if pred(st):
                return True, (time.monotonic() - t0) * 1000.0, st
        except Exception:
            pass
        h.pump(60, 0)
        time.sleep(interval)
    return False, (time.monotonic() - t0) * 1000.0, last


def sess(st, sid):
    return next((s for s in st.get("sessions", {}).get("sessions", []) if s.get("id") == sid), None)


def appr(st, aid):
    for a in st.get("sessions", {}).get("approvals", []):
        if a.get("id") == aid:
            return a
    for a in st.get("sessions", {}).get("pending", []):
        if a.get("id") == aid:
            return a
    return None


def pending_ids(st):
    return [a.get("id") for a in st.get("sessions", {}).get("pending", [])]


def scroll_top(h):
    for _ in range(5):
        h.scroll(740, 420, 2000)
    h.pump(120, 0)


def scroll_down_page(h):
    h.scroll(740, 420, -320)
    h.pump(120, 0)


def open_history(h):
    # Prefer the driver's workspace navigation command; fall back to clicking
    # the 208px sidebar nav item (活动历史与会话).
    try:
        h.cmd("nav history")
        h.pump(150, 0)
    except Exception:
        h.click(104, 300)
        h.pump(150, 0)
    ok, ms, st = wait_state(h, lambda s: s.get("workspace") == "History", 2.0)
    return ok, st


def locate(h, rgb, name, **kw):
    png = str(GUI_BASE / "scan" / (name + ".png"))
    bmp = str(GUI_BASE / "scan" / (name + ".bmp"))
    return gui_vision.locate(h, png, bmp, rgb, **kw)


def approval_primary_colors(state):
    mode = ((state or {}).get("theme") or {}).get("mode", "light")
    if mode == "dark":
        return [APPROVAL_PRIMARY_DARK, APPROVAL_PRIMARY_LIGHT]
    return [APPROVAL_PRIMARY_LIGHT, APPROVAL_PRIMARY_DARK]


def find_approval_button(h, state, name, predicate):
    """Scan the 640x400 downscaled 2x screenshot for a solid approval-primary
    button component matching `predicate` (coords in downscaled pixels).
    Returns (logical_xy, comp, all_components) or (None, None, comps)."""
    png = str(GUI_BASE / "scan" / (name + ".png"))
    bmp = str(GUI_BASE / "scan" / (name + ".bmp"))
    h.shot(png)
    gui_vision.png_to_bmp(png, bmp)
    b = gui_vision.Bmp(bmp)
    all_comps = []
    for color in approval_primary_colors(state):
        comps = b.components(color, tol=14, min_run=12, min_height=5)
        all_comps.extend(comps)
        for c in sorted(comps, key=lambda x: (x["y0"], x["x0"])):
            if predicate(c):
                lx = (c["x0"] + c["x1"]) / 2.0 * 2.0
                ly = (c["y0"] + c["y1"]) / 2.0 * 2.0
                return (lx, ly), c, all_comps
    return None, None, all_comps


def open_pending_dialog(h, aid):
    ok, st = open_history(h)
    if not ok:
        raise RuntimeError("History workspace not active")
    scroll_top(h)
    trace = []
    for step in range(14):
        st = h.state()
        xy, c, comps = find_approval_button(
            h, st, "open_%d" % step,
            lambda c: 22 <= c["w"] <= 180 and 7 <= c["h"] <= 44,
        )
        trace.append({"step": step, "xy": xy, "comp": c, "count": len(comps)})
        if xy:
            h.click(xy[0], xy[1])
            h.pump(140, 0)
            ok, ms, st = wait_state(h, lambda s: (s["sessions"].get("dialog") or {}).get("approval_id") == aid, 2.5)
            if ok:
                return True, st, trace
        scroll_down_page(h)
    return False, h.state(), trace


def click_dialog_approve(h, state):
    """Click the modal's "授权并继续" button (approval_primary light/dark)."""
    xy, c, comps = find_approval_button(
        h, state, "dlg_approve",
        lambda c: c["x0"] >= 330 and c["y0"] >= 200 and 22 <= c["w"] <= 160 and 8 <= c["h"] <= 40,
    )
    if not xy:
        # Wider fallback: rightmost approval-primary component in the lower half.
        cands = [c for c in comps if c["x0"] >= 250 and c["y0"] >= 150 and c["w"] <= 200 and c["h"] <= 48]
        if cands:
            c = sorted(cands, key=lambda x: (x["x1"], x["y0"]))[-1]
            xy = ((c["x0"] + c["x1"]) / 2.0 * 2.0, (c["y0"] + c["y1"]) / 2.0 * 2.0)
    info = {"xy": xy, "comp": c, "comps": comps[:8]}
    if not xy:
        raise RuntimeError("approval modal approve button not found: %s" % info)
    h.click(xy[0], xy[1])
    h.pump(100, 0)
    return info


def preinit_ttl(data_dir, tmp_dir, ttl):
    os.makedirs(data_dir, exist_ok=True)
    os.makedirs(tmp_dir, exist_ok=True)
    port = C.free_port()
    sc = C.Sidecar(str(data_dir), port, str(GUI_BASE / "preinit.log"), str(EGOMCP), str(tmp_dir), EGO_BROWSER)
    try:
        sc.wait_ready(10)
        r = sc.call("settings.update", {"handoff_approval_ttl_seconds": ttl})
        if not r.get("ok"):
            raise RuntimeError("preinit settings.update failed: %s" % r)
        return ((r.get("settings") or {}).get("handoff_approval_ttl_seconds"))
    finally:
        sc.shutdown()


def parse_claude_stream(text):
    init_tools = []
    mcp_servers = []
    tool_uses = []
    tool_results = []
    texts = []
    result_text = ""
    errors = []
    for line in text.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            obj = json.loads(line)
        except Exception:
            continue
        typ = obj.get("type")
        if typ == "system" and obj.get("subtype") == "init":
            mcp_servers = obj.get("mcp_servers") or []
            init_tools = obj.get("tools") or []
        elif typ == "assistant":
            for blk in ((obj.get("message") or {}).get("content") or []):
                if blk.get("type") == "tool_use":
                    tool_uses.append({"name": blk.get("name"), "input": blk.get("input")})
                elif blk.get("type") == "text":
                    texts.append(blk.get("text") or "")
        elif typ == "user":
            for blk in ((obj.get("message") or {}).get("content") or []):
                if blk.get("type") == "tool_result":
                    c = blk.get("content")
                    snippet = ""
                    if isinstance(c, str):
                        snippet = c
                    elif isinstance(c, list):
                        snippet = " ".join(x.get("text", "") for x in c if isinstance(x, dict))
                    tool_results.append({"tool_use_id": blk.get("tool_use_id"), "is_error": blk.get("is_error"), "text": snippet[:2500]})
        elif typ == "result":
            result_text = obj.get("result") or result_text
            if obj.get("is_error"):
                errors.append(obj.get("subtype") or "result_is_error")
        elif typ == "error":
            errors.append(obj.get("error") or obj.get("message") or "error")
    return {"mcp_servers": mcp_servers, "init_tools": init_tools, "tool_uses": tool_uses,
            "tool_results": tool_results, "assistant_text": "\n".join(texts),
            "result_text": result_text, "errors": errors}


def extract_result_json(text):
    if not text:
        return None
    for c in reversed(re.findall(r"\{.*?\}", text, flags=re.S)):
        try:
            v = json.loads(c)
            if isinstance(v, dict):
                return v
        except Exception:
            pass
    m = re.search(r"\{.*\}", text, flags=re.S)
    if m:
        try:
            v = json.loads(m.group(0))
            if isinstance(v, dict):
                return v
        except Exception:
            pass
    return None


def run_claude(prompt, cfgdir, cwd, mcp_config_path, log_path, ca_crt, timeout=300):
    env = os.environ.copy()
    env["CLAUDE_CONFIG_DIR"] = str(cfgdir)
    env["NODE_EXTRA_CA_CERTS"] = str(ca_crt)
    env.pop("ANTHROPIC_API_KEY", None)
    # Ensure the CA trust test is due to NODE_EXTRA_CA_CERTS on this proxy setup.
    env.pop("SSL_CERT_FILE", None)
    allowed = ",".join("mcp__egolite__" + t for t in C.CORE_TOOLS)
    argv = [CLAUDE_BIN, "-p", prompt, "--output-format", "stream-json", "--verbose",
            "--mcp-config", str(mcp_config_path), "--strict-mcp-config",
            "--allowedTools", allowed]
    t0 = time.monotonic()
    rc, out, err = run_cmd(argv, env=env, cwd=cwd, timeout=timeout)
    dt = round(time.monotonic() - t0, 1)
    Path(log_path).write_text(scrub(out) + ("\n--- STDERR ---\n" + scrub(err) if err else ""), encoding="utf-8")
    return rc, out, err, dt


def curl_https(ca_crt, args):
    p = subprocess.run([CURL, "-sS", "--max-time", "20", "--cacert", str(ca_crt)] + args,
                       text=True, capture_output=True)
    return p.returncode, p.stdout, p.stderr


def preflight_fail(msg):
    print(msg, file=sys.stderr)
    if TEMP_BASE:
        shutil.rmtree(BASE, ignore_errors=True)
    return 2


def main():
    global _logf
    if not EGOMCP.is_file():
        return preflight_fail("claude_https_gpui: missing egomcp sidecar: %s (pass --egomcp or --app)" % EGOMCP)
    if CLAUDE_BIN is None:
        return preflight_fail("claude_https_gpui: Claude Code CLI not found (pass --claude-bin or set CLAUDE_BIN)")
    if EGO_BROWSER is None:
        return preflight_fail("claude_https_gpui: real ego-browser CLI not found (pass --ego-browser or set EGO_BROWSER)")
    if g2lib is None or HARNESS_BIN is None or not HARNESS_BIN.is_file():
        return preflight_fail(
            "claude_https_gpui: the offscreen GPUI acceptance harness is required for explicit approval recovery.\n"
            "  Pass --harness-bin (or CLIENT_SMOKE_HARNESS_BIN) pointing to the acceptance binary and\n"
            "  --gui-tools (or CLIENT_SMOKE_GUI_TOOLS) pointing to the directory with g2lib.py;\n"
            "  see scripts/client-smoke/README.md."
        )
    for d in (OUT / "results", OUT / "logs", SHOTS, RUN, TLS_DIR, CFG_DIR, CWD):
        os.makedirs(d, exist_ok=True)
    _logf = open(LOG_PATH, "w", encoding="utf-8")
    shutil.rmtree(RUN, ignore_errors=True)
    shutil.rmtree(GUI_BASE, ignore_errors=True)
    for d in (RUN, TLS_DIR, CFG_DIR, CWD,
              GUI_BASE / "main/data", GUI_BASE / "main/tmp", GUI_BASE / "main/shots", GUI_BASE / "scan", GUI_BASE / "neutral-bin"):
        os.makedirs(d, exist_ok=True)
    # remove only our named screenshots
    for pat in ("t23-gui-01-overview.png", "t23-gui-02-approval-pending.png", "t23-gui-03-approval-dialog.png", "t23-gui-04-approved.png"):
        try:
            (SHOTS / pat).unlink()
        except FileNotFoundError:
            pass
    nb = GUI_BASE / "neutral-bin"
    os.symlink(str(EGOMCP), str(nb / "egomcp"))
    os.symlink(str(EGO_BROWSER), str(nb / "ego-browser"))
    g2lib.BASE = str(GUI_BASE)
    g2lib.HARNESS_BIN = str(HARNESS_BIN)

    h = None
    proxy = None
    failed = False
    try:
        # Isolate real user Claude config
        real_cfg = Path(os.path.expanduser("~/.claude.json"))
        before_hash = C.sha256_file(str(real_cfg)) if real_cfg.exists() else None
        RESULTS["extra"]["real_user_claude_config_exists"] = before_hash is not None

        RESULTS["extra"]["spaces_before"] = C.cleanup_own_spaces(EGO_BROWSER)
        RESULTS["extra"]["ttl_seconds"] = preinit_ttl(GUI_BASE / "main/data", GUI_BASE / "main/tmp", TTL)

        h = g2lib.Harness("main")
        st = h.state()
        h.shot(str(SHOTS / "t23-gui-01-overview.png"))
        ov = st.get("overview", {})
        status = ov.get("status") or {}
        RESULTS["extra"]["harness"] = {
            "version": status.get("version"), "commit": status.get("commit"), "pid": status.get("pid"),
            "ego_browser_path": status.get("ego_browser_path"), "doctor": ov.get("doctor_summary"),
            "ttl": RESULTS["extra"]["ttl_seconds"],
        }
        check("gui.env.ready_expected_build", bool(st.get("initial_loaded") and st.get("sidecar_running") and
              status.get("version") == EXPECTED["version"] and str(status.get("commit", "")).startswith(EXPECTED["commit"])),
              dict(RESULTS["extra"]["harness"], expected_version=EXPECTED["version"], expected_commit=EXPECTED["commit"]))
        conn_url = st.get("connection_url") or ""
        m = re.search(r":(\d+)/mcp", conn_url)
        if not m:
            raise RuntimeError("cannot parse sidecar port from connection_url: %r" % conn_url)
        sidecar_port = int(m.group(1))
        RESULTS["extra"]["sidecar_url"] = conn_url

        # TLS test CA + loopback reverse proxy to harness-managed sidecar
        ca_crt, srv_crt, srv_key = C.generate_tls(str(TLS_DIR))
        v = subprocess.run([C.OPENSSL, "verify", "-CAfile", ca_crt, srv_crt], text=True, capture_output=True)
        san = subprocess.run([C.OPENSSL, "x509", "-in", srv_crt, "-noout", "-ext", "subjectAltName"], text=True, capture_output=True)
        proxy = C.TLSReverseProxy(sidecar_port, ca_crt, srv_crt, srv_key)
        https_url = proxy.url
        RESULTS["extra"]["https_url"] = https_url
        RESULTS["extra"]["proxy_port"] = proxy.port
        check("proxy.tls_cert_chain_san", v.returncode == 0 and "DNS:localhost" in san.stdout and "DNS:mcp.localhost" in san.stdout,
              {"verify": v.stdout.strip() or v.stderr.strip(), "san": san.stdout.strip().splitlines()[-1] if san.stdout.strip() else ""})

        su = h_ipc(h, "settings.update", {
            "handoff_approval_ttl_seconds": TTL,
            "network_mode": "reverse_proxy",
            "external_url": https_url,
            "allowed_hosts": ["localhost", "mcp.localhost"],
            "allowed_origins": ["https://localhost", "https://mcp.localhost",
                                "https://localhost:%d" % proxy.port, "https://mcp.localhost:%d" % proxy.port],
        })
        settings = su.get("settings") or {}
        RESULTS["extra"]["settings"] = {k: settings.get(k) for k in
                                        ("network_mode", "external_url", "allowed_hosts", "allowed_origins", "handoff_approval_ttl_seconds")}
        check("proxy.settings_applied", settings.get("network_mode") == "reverse_proxy" and
              settings.get("external_url") == https_url and
              "localhost" in (settings.get("allowed_hosts") or []) and
              ("https://localhost:%d" % proxy.port) in (settings.get("allowed_origins") or []) and
              settings.get("handoff_approval_ttl_seconds") == TTL,
              RESULTS["extra"]["settings"])

        # Temporary key via harness IPC
        r = h.sidecar("keys.create", {"name": "t23-claude-https-gpui", "profile": "Default"})
        if not isinstance(r, dict) or not r.get("ipc_ok"):
            raise RuntimeError("keys.create failed: %s" % scrub(r))
        token = r["result"]["token"]
        kid = r["result"]["key"]["id"]
        RESULTS["extra"]["key_id"] = kid
        check("key.created_temp", token.startswith("egomcp_") and bool(kid), {"key_id": kid})

        # Claude version/help/config
        base_env = os.environ.copy()
        base_env["CLAUDE_CONFIG_DIR"] = str(CFG_DIR)
        base_env.pop("ANTHROPIC_API_KEY", None)
        rc, out, err = run_cmd([CLAUDE_BIN, "--version"], env=base_env)
        RESULTS["claude"]["version"] = (out.strip() or err.strip())
        check("claude.version_recorded", rc == 0 and "Claude Code" in RESULTS["claude"]["version"],
              {"version": RESULTS["claude"]["version"]})
        rc, out, err = run_cmd([CLAUDE_BIN, "mcp", "add", "--help"], env=base_env)
        help_txt = scrub((out + "\n" + err).strip())
        RESULTS["claude"]["mcp_add_help"] = help_txt[:5000]
        check("claude.mcp_add_help_recorded", rc == 0 and "--transport" in help_txt and "--header" in help_txt,
              {"help_excerpt": help_txt[:800]})

        add_cmd = [CLAUDE_BIN, "mcp", "add", "--scope", "user", "--transport", "http", "egolite", https_url,
                   "--header", "Authorization: Bearer " + token]
        rc, out, err = run_cmd(add_cmd, env=base_env)
        RESULTS["claude"]["mcp_add_rc"] = rc
        RESULTS["claude"]["mcp_add_output"] = scrub((out + "\n" + err).strip())
        cfg_path = CFG_DIR / ".claude.json"
        cfg = json.loads(cfg_path.read_text(encoding="utf-8")) if cfg_path.exists() else {}
        srv = (cfg.get("mcpServers") or {}).get("egolite") or {}
        auth = ((srv.get("headers") or {}).get("Authorization") or "")
        RESULTS["claude"]["mcp_config_file"] = "CLAUDE_CONFIG_DIR/.claude.json"
        RESULTS["claude"]["mcp_config_redacted"] = {"egolite": {"type": srv.get("type"), "url": srv.get("url"),
                                                                "headers": {"Authorization": "Bearer <redacted>" if auth.startswith("Bearer ") else ("[REDACTED]" if auth else "")}}}
        check("claude.mcp_add_https_isolated_config", rc == 0 and srv.get("type") == "http" and
              srv.get("url") == https_url and auth == "Bearer " + token,
              {"rc": rc, "config": RESULTS["claude"]["mcp_config_redacted"]})
        after_add_hash = C.sha256_file(str(real_cfg)) if real_cfg.exists() else None
        check("claude.real_user_config_untouched_after_add", before_hash == after_add_hash,
              {"real_config_exists": before_hash is not None, "unchanged": before_hash == after_add_hash})

        # CA trust check: without env fails; NODE_EXTRA_CA_CERTS succeeds
        no_ca_env = base_env.copy()
        no_ca_env.pop("NODE_EXTRA_CA_CERTS", None)
        no_ca_env.pop("SSL_CERT_FILE", None)
        rc0, out0, err0 = run_cmd([CLAUDE_BIN, "mcp", "list"], env=no_ca_env, timeout=60)
        no_ca_out = scrub((out0 + "\n" + err0).strip())
        RESULTS["claude"]["mcp_list_without_ca"] = no_ca_out
        no_ca_failed = ("Failed to connect" in no_ca_out and
                        any(x in no_ca_out for x in ("UNABLE_TO_VERIFY_LEAF_SIGNATURE", "SELF_SIGNED_CERT", "DEPTH_ZERO_SELF_SIGNED_CERT", "certificate")))
        check("claude.https_without_ca_rejected", no_ca_failed, {"rc": rc0, "output": no_ca_out[:600]})

        ca_env = base_env.copy()
        ca_env["NODE_EXTRA_CA_CERTS"] = str(ca_crt)
        ca_env.pop("SSL_CERT_FILE", None)
        rc1, out1, err1 = run_cmd([CLAUDE_BIN, "mcp", "list"], env=ca_env, timeout=60)
        list_out = scrub((out1 + "\n" + err1).strip())
        RESULTS["claude"]["mcp_list_with_node_extra_ca_certs"] = list_out
        connected = rc1 == 0 and "egolite" in list_out and ("Connected" in list_out or "✔" in list_out)
        RESULTS["claude"]["ca_trust_method"] = "NODE_EXTRA_CA_CERTS=<tls>/ca.crt"
        check("claude.https_with_node_extra_ca_certs_connected", connected,
              {"rc": rc1, "output": list_out[:600], "trust_method": RESULTS["claude"]["ca_trust_method"]})
        rc2, out2, err2 = run_cmd([CLAUDE_BIN, "mcp", "get", "egolite"], env=ca_env, timeout=60)
        get_out = scrub((out2 + "\n" + err2).strip())
        RESULTS["claude"]["mcp_get"] = get_out
        check("claude.mcp_get_reports_https_http", rc2 == 0 and "egolite" in get_out and https_url in get_out,
              {"rc": rc2, "output": get_out[:600]})

        mcp_cfg_path = CFG_DIR / "mcp-config.json"
        mcp_cfg_path.write_text(json.dumps({"mcpServers": {"egolite": srv}}, ensure_ascii=False, indent=1), encoding="utf-8")
        os.chmod(mcp_cfg_path, 0o600)

        # Claude Code Part 1 via HTTPS reverse proxy
        page = C.PageServer("t23claude")
        page_url = page.url("/page/claude")
        RESULTS["extra"]["page_url"] = page_url
        prompt1 = (
            "You are validating a local MCP server through Claude Code. Use the egolite MCP tools (mcp__egolite__*) and actually call them; do not just describe. "
            "Follow these steps in order with no questions:\n"
            "1) Call mcp__egolite__session_create with arguments {}. Remember the returned session_id as SID.\n"
            "2) Call mcp__egolite__navigate with arguments {\"browser_session_id\": SID, \"url\": \"" + page_url + "\"}.\n"
            "3) Call mcp__egolite__snapshot with arguments {\"browser_session_id\": SID}. Remember the returned snapshot_id as SNAP.\n"
            "4) Call mcp__egolite__click with arguments {\"browser_session_id\": SID, \"selector\": \"#start-btn\", \"snapshot_id\": SNAP}.\n"
            "5) Call mcp__egolite__wait_for with arguments {\"browser_session_id\": SID, \"text\": \"第 1 次点击\", \"timeout_ms\": 3000}.\n"
            "6) Call mcp__egolite__fill with arguments {\"browser_session_id\": SID, \"selector\": \"#name-input\", \"value\": \"ClaudeT23\"}.\n"
            "7) Call mcp__egolite__click with arguments {\"browser_session_id\": SID, \"selector\": \"#submit-btn\"}.\n"
            "8) Call mcp__egolite__extract with arguments {\"browser_session_id\": SID, \"mode\": \"text\", \"selector\": \"#greeting\"}.\n"
            "9) Call mcp__egolite__screenshot with arguments {\"browser_session_id\": SID}.\n"
            "10) Call mcp__egolite__handoff with arguments {\"browser_session_id\": SID, \"reason\": \"T23 Claude HTTPS GPUI handoff\"}.\n"
            "11) Call mcp__egolite__navigate again with arguments {\"browser_session_id\": SID, \"url\": \"" + page_url + "\"}; it should be rejected with session_handed_off. Record the error.\n"
            "12) Call mcp__egolite__resume_request with arguments {\"browser_session_id\": SID, \"reason\": \"T23 Claude HTTPS GPUI resume\"}. Remember the returned approval_id as APPROVAL.\n"
            "Do NOT call session_close. After step 12, stop calling tools and reply with only a JSON object "
            "{\"session_id\": SID, \"approval_id\": APPROVAL, \"greeting\": \"<extract text>\", \"handoff_navigate_error\": \"<error code>\"}."
        )
        log1 = RUN / "claude-call1.raw.stream.jsonl"
        rc_c1, out_c1, err_c1, dt1 = run_claude(prompt1, CFG_DIR, CWD, mcp_cfg_path, log1, ca_crt, timeout=300)
        p1 = parse_claude_stream(out_c1)
        mcp_tool_names = sorted(t for t in p1["init_tools"] if t.startswith("mcp__egolite__"))
        expected_mcp = set("mcp__egolite__" + t for t in C.CORE_TOOLS)
        RESULTS["claude"]["call1"] = {
            "rc": rc_c1, "seconds": dt1, "mcp_servers": p1["mcp_servers"],
            "mcp_tools_count": len(mcp_tool_names), "mcp_tool_names": mcp_tool_names,
            "advanced_present": sorted(t for t in mcp_tool_names if t.split("__")[-1] in C.ADVANCED_TOOLS),
            "tool_uses": [{"name": u["name"], "input": scrub(u["input"])} for u in p1["tool_uses"]],
            "tool_results": [{"is_error": r.get("is_error"), "text": scrub(r.get("text"))} for r in p1["tool_results"]],
            "assistant_tail": scrub(p1["assistant_text"][-1500:]),
            "result": scrub(p1["result_text"][-2000:]), "errors": scrub(p1["errors"]),
            "stderr_tail": scrub(err_c1[-1000:]),
        }
        check("claude.https_call1_init_18_core_tools_no_advanced",
              rc_c1 == 0 and len(mcp_tool_names) == 18 and set(mcp_tool_names) == expected_mcp and
              not (set(mcp_tool_names) & set("mcp__egolite__" + t for t in C.ADVANCED_TOOLS)),
              {"rc": rc_c1, "seconds": dt1, "count": len(mcp_tool_names), "servers": p1["mcp_servers"],
               "errors": p1["errors"], "advanced": RESULTS["claude"]["call1"]["advanced_present"]})
        called_names = [u["name"] for u in p1["tool_uses"]]
        RESULTS["claude"]["call1_called_tools"] = called_names

        def audit_rows(h, params):
            res = h_ipc(h, "audit.query", params)
            return res.get("items") or []

        items1 = audit_rows(h, {"key_id": kid, "limit": 300})
        call_rows = [it for it in items1 if it.get("mcp_method") == "tools/call"]
        sid = None
        for it in sorted(call_rows, key=lambda x: x.get("ts", 0)):
            if it.get("tool") == "session_create" and it.get("browser_session_id"):
                sid = it.get("browser_session_id")
        if not sid:
            for it in items1:
                if it.get("browser_session_id"):
                    sid = it.get("browser_session_id")
                    break
        aps = h_ipc(h, "approvals.list", {}).get("approvals") or []
        appr_obj = None
        for a in sorted(aps, key=lambda x: x.get("created_at", ""), reverse=True):
            if a.get("session_id") == sid and a.get("status") in ("awaiting_user_approval", "approved"):
                appr_obj = a
                break
        aid = appr_obj.get("id") if appr_obj else None
        model_json = extract_result_json(p1["result_text"]) or {}
        RESULTS["claude"]["derived"] = {"session_id": sid, "approval_id": aid,
                                        "approval_status": (appr_obj or {}).get("status"),
                                        "approval_meta": scrub(appr_obj),
                                        "model_json": scrub(model_json)}
        used = set(called_names)
        expected1 = {"mcp__egolite__session_create", "mcp__egolite__navigate", "mcp__egolite__snapshot",
                     "mcp__egolite__click", "mcp__egolite__wait_for", "mcp__egolite__fill",
                     "mcp__egolite__extract", "mcp__egolite__screenshot", "mcp__egolite__handoff",
                     "mcp__egolite__resume_request"}
        check("claude.https_call1_expected_tools_called",
              rc_c1 == 0 and expected1.issubset(used) and bool(sid) and bool(aid),
              {"rc": rc_c1, "missing": sorted(expected1 - used), "extra": sorted(used - expected1),
               "session_id": sid, "approval_id": aid, "approval_status": (appr_obj or {}).get("status")})
        handoff_row = next((it for it in call_rows if it.get("tool") == "handoff"), None)
        extract_row = next((it for it in call_rows if it.get("tool") == "extract"), None)
        blocked_nav = [it for it in call_rows if it.get("tool") == "navigate" and it.get("error_code") == "session_handed_off"]
        check("claude.https_call1_handoff_blocked_navigate_extract",
              bool(handoff_row and handoff_row.get("result_status") == "success") and
              bool(extract_row and extract_row.get("result_status") == "success") and bool(blocked_nav),
              {"handoff": {k: (handoff_row or {}).get(k) for k in ["result_status", "error_code", "decision"]},
               "extract_status": (extract_row or {}).get("result_status"),
               "blocked_navigate_rows": len(blocked_nav)})
        greeting_ok = "你好，ClaudeT23" in json.dumps(p1["result_text"], ensure_ascii=False) or \
                      any("你好，ClaudeT23" in (r.get("text") or "") for r in p1["tool_results"])
        check("claude.https_call1_extract_greeting", greeting_ok, {"result_tail": scrub(p1["result_text"][-500:])})
        cpv = sorted(set(it.get("protocol_version") for it in items1 if it.get("protocol_version")))
        ctm = sorted(set(it.get("transport_mode") for it in items1 if it.get("transport_mode")))
        caddr = sorted(set(it.get("remote_addr") for it in items1 if it.get("remote_addr")))
        list_rows = [it for it in items1 if it.get("mcp_method") == "tools/list"]
        RESULTS["claude"]["negotiated_protocol_version"] = cpv
        RESULTS["claude"]["transport_mode"] = ctm
        RESULTS["claude"]["remote_addrs"] = caddr
        RESULTS["claude"]["tools_list_audit_rows"] = len(list_rows)
        RESULTS["claude"]["audit_rows"] = scrub(items1)
        check("claude.audit_https_tools_list_and_protocol_transport",
              bool(list_rows) and bool(cpv) and bool(ctm) and all(x in ("stateless", "stateful") for x in ctm),
              {"protocol_versions": cpv, "transport_modes": ctm, "remote_addrs": caddr,
               "tools_list_rows": len(list_rows),
               "sample": [{"mcp_method": it.get("mcp_method"), "tool": it.get("tool"),
                           "protocol_version": it.get("protocol_version"), "transport_mode": it.get("transport_mode"),
                           "remote_addr": it.get("remote_addr"), "result_status": it.get("result_status")} for it in items1[:4]]})
        check("claude.audit_https_remote_loopback",
              bool(caddr) and all(a.startswith("127.0.0.1:") or a.startswith("[::1]:") for a in caddr),
              {"remote_addrs": caddr})

        # GPUI explicit approval: pending -> History modal -> amber "授权并继续" button
        ok, ms, st = wait_state(h, lambda s: aid in pending_ids(s) and sess(s, sid) is not None and
                                sess(s, sid).get("state") == "waiting_user", timeout=8.0)
        RESULTS["claude"]["gui_pending"] = {
            "ok": ok, "ui_sync_ms": round(ms, 1), "state": (sess(st, sid) or {}).get("state"),
            "pending": pending_ids(st), "approval": scrub(appr(st, aid)),
        }
        check("gui.approval_pending_visible_not_auto_approved",
              ok and bool(aid) and (appr(st, aid) or {}).get("status") == "awaiting_user_approval" and
              (sess(st, sid) or {}).get("state") == "waiting_user", RESULTS["claude"]["gui_pending"])
        open_history(h)
        h.shot(str(SHOTS / "t23-gui-02-approval-pending.png"))
        ok_dlg, st, trace = open_pending_dialog(h, aid)
        dlg = st["sessions"].get("dialog") or {}
        RESULTS["claude"]["gui_dialog"] = {"ok": ok_dlg, "dialog": scrub(dlg), "steps": scrub(trace),
                                           "theme": scrub(st.get("theme"))}
        check("gui.approval_dialog_open_explicit",
              ok_dlg and dlg.get("approval_id") == aid and dlg.get("expired") is False and
              dlg.get("can_submit") is True and
              0 < dlg.get("remaining_seconds", 0) <= TTL, RESULTS["claude"]["gui_dialog"])
        h.shot(str(SHOTS / "t23-gui-03-approval-dialog.png"))
        info = click_dialog_approve(h, st)
        ok_apr, ms_apr, st = wait_state(h, lambda s: (s["sessions"].get("dialog") is None and
                                      (appr(s, aid) or {}).get("status") == "approved" and
                                      (sess(s, sid) or {}).get("state") == "active" and
                                      (sess(s, sid) or {}).get("fresh_read_required") is True), timeout=6.0)
        sa = sess(st, sid) or {}
        ap_after = appr(st, aid) or {}
        RESULTS["claude"]["gui_approve_result"] = {
            "ok": ok_apr, "ui_ms": round(ms_apr, 1), "click": scrub(info),
            "approval_status": ap_after.get("status"), "approval_decided_at": ap_after.get("decided_at"),
            "session_state": sa.get("state"), "ownership": sa.get("ownership"),
            "fresh_read_required": sa.get("fresh_read_required"),
            "last_result": scrub(st["sessions"].get("last_result")),
            "last_error": scrub(st.get("last_error")),
        }
        check("gui.explicit_approve_click_recovers_session",
              ok_apr and ap_after.get("status") == "approved" and sa.get("state") == "active" and
              sa.get("fresh_read_required") is True and bool(ap_after.get("decided_at")),
              RESULTS["claude"]["gui_approve_result"])
        h.shot(str(SHOTS / "t23-gui-04-approved.png"))
        resumed_rows = audit_rows(h, {"key_id": kid, "tool": "session.resumed", "limit": 20})
        if not resumed_rows:
            resumed_rows = [it for it in audit_rows(h, {"session_id": sid, "limit": 100}) if it.get("tool") == "session.resumed"]
        RESULTS["claude"]["resumed_audit_rows"] = scrub(resumed_rows)
        resumed_ok = any(it.get("decision") == "allow" and (aid in (it.get("params_redacted") or "")) and
                         ("local_user" in (it.get("params_redacted") or "")) for it in resumed_rows)
        check("gui.audit_session_resumed_local_user_approval_id", resumed_ok,
              {"rows": [{"tool": it.get("tool"), "decision": it.get("decision"),
                         "result_status": it.get("result_status"), "params_redacted": scrub(it.get("params_redacted"))}
                        for it in resumed_rows[:3]]})

        # Claude Code Part 2 via HTTPS: fresh snapshot -> click -> extract -> session_close
        prompt2 = (
            "Continue the egolite MCP validation. The user explicitly approved resume for session " + str(sid) + " through the desktop UI. "
            "Use mcp__egolite__* tools, call them for real:\n"
            "1) Call mcp__egolite__snapshot with arguments {\"browser_session_id\": \"" + str(sid) + "\"}. Remember snapshot_id as SNAP2.\n"
            "2) Call mcp__egolite__click with arguments {\"browser_session_id\": \"" + str(sid) + "\", \"selector\": \"#start-btn\", \"snapshot_id\": SNAP2}.\n"
            "3) Call mcp__egolite__extract with arguments {\"browser_session_id\": \"" + str(sid) + "\", \"mode\": \"text\", \"selector\": \"#count\"}.\n"
            "4) Call mcp__egolite__session_close with arguments {\"browser_session_id\": \"" + str(sid) + "\"}.\n"
            "Then stop calling tools and reply with only a JSON object {\"session_id\": \"" + str(sid) + "\", \"snapshot_id\": SNAP2, \"count\": \"<extract text>\", \"closed\": true}."
        )
        log2 = RUN / "claude-call2.raw.stream.jsonl"
        rc_c2, out_c2, err_c2, dt2 = run_claude(prompt2, CFG_DIR, CWD, mcp_cfg_path, log2, ca_crt, timeout=240)
        p2 = parse_claude_stream(out_c2)
        RESULTS["claude"]["call2"] = {
            "rc": rc_c2, "seconds": dt2,
            "tool_uses": [{"name": u["name"], "input": scrub(u["input"])} for u in p2["tool_uses"]],
            "tool_results": [{"is_error": r.get("is_error"), "text": scrub(r.get("text"))} for r in p2["tool_results"]],
            "result": scrub(p2["result_text"][-2000:]), "errors": scrub(p2["errors"]),
            "stderr_tail": scrub(err_c2[-1000:]),
        }
        used2 = [u["name"] for u in p2["tool_uses"]]
        items2 = audit_rows(h, {"key_id": kid, "limit": 300})
        rows2 = [it for it in items2 if it.get("mcp_method") == "tools/call" and it.get("browser_session_id") == sid]
        close_row = next((it for it in rows2 if it.get("tool") == "session_close" and it.get("result_status") == "success"), None)
        post_rows = [it for it in rows2 if it.get("tool") in ("snapshot", "click", "extract")]
        check("claude.https_call2_fresh_snapshot_click_extract_close",
              rc_c2 == 0 and "mcp__egolite__snapshot" in used2 and "mcp__egolite__click" in used2 and
              "mcp__egolite__extract" in used2 and "mcp__egolite__session_close" in used2 and
              bool(close_row) and all(r.get("result_status") != "error" for r in post_rows if r.get("tool") in ("snapshot", "click")),
              {"rc": rc_c2, "seconds": dt2, "used": used2,
               "post_rows": [{"tool": r.get("tool"), "result_status": r.get("result_status"),
                              "error_code": r.get("error_code"), "decision": r.get("decision")} for r in rows2[-8:]],
               "close_success": bool(close_row)})
        # Part2 rows also must have gone through HTTPS loopback proxy
        caddr2 = sorted(set(it.get("remote_addr") for it in items2 if it.get("remote_addr")))
        check("claude.audit_call2_all_loopback_https",
              bool(caddr2) and all(a.startswith("127.0.0.1:") or a.startswith("[::1]:") for a in caddr2),
              {"remote_addrs": caddr2})

        # Negative auth/proxy checks over the same loopback HTTPS proxy
        ssl_ctx = ssl.create_default_context(cafile=ca_crt)
        wrong = C.MCPClient(https_url, "invalid_wrong_token_for_test", ssl_ctx=ssl_ctx)
        sw, _, pw = wrong.rpc_status("tools/list", {"_meta": {}}, version="2026-07-28")
        check("negative.https_wrong_key_401", sw == 401 and ((pw.get("error") or {}).get("code") == "invalid_api_key"),
              {"status": sw, "error": pw.get("error")})
        dk = h_ipc(h, "keys.create", {"name": "t23-claude-disabled", "profile": "Default"})
        d_tok = dk.get("token")
        d_id = (dk.get("key") or {}).get("id")
        upd = h_ipc(h, "keys.update", {"id": d_id, "disabled": True})
        dis = C.MCPClient(https_url, d_tok, ssl_ctx=ssl_ctx)
        sd, _, pd = dis.rpc_status("tools/list", {"_meta": {}}, version="2026-07-28")
        check("negative.https_disabled_key_403", sd == 403 and ((pd.get("error") or {}).get("code") == "key_disabled"),
              {"status": sd, "error": pd.get("error"), "disabled": (upd.get("key") or {}).get("disabled")})
        req_body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/list",
                               "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                                                    "io.modelcontextprotocol/clientCapabilities": {}}}})
        base_curl = ["-w", "\n%{http_code}", "-X", "POST", https_url,
                     "-H", "Content-Type: application/json", "-H", "Accept: application/json",
                     "-H", "MCP-Protocol-Version: 2026-07-28", "-H", "Mcp-Method: tools/list",
                     "-H", "Authorization: Bearer " + token, "--data", req_body]
        rc_h, out_h, _ = curl_https(ca_crt, ["-H", "Host: evil.example"] + base_curl)
        rc_o, out_o, _ = curl_https(ca_crt, ["-H", "Origin: https://evil.example"] + base_curl)
        rc_g, out_g, _ = curl_https(ca_crt, ["-H", "Origin: https://localhost:%d" % proxy.port] + base_curl)
        host_code = out_h.strip().splitlines()[-1] if out_h.strip() else ""
        org_code = out_o.strip().splitlines()[-1] if out_o.strip() else ""
        check("proxy.https_host_and_origin_rejected",
              rc_h == 0 and host_code == "403" and "host_not_allowed" in out_h and
              rc_o == 0 and org_code == "403" and "origin_not_allowed" in out_o,
              {"bad_host_http": host_code, "bad_host_body": out_h[:200],
               "bad_origin_http": org_code, "bad_origin_body": out_o[:200]})
        check("proxy.https_allowed_origin_200", rc_g == 0 and out_g.strip().endswith("200"),
              {"tail": out_g.strip().splitlines()[-1] if out_g.strip() else "", "rc": rc_g})

        # Paused service over HTTPS
        paused = False
        try:
            pr = h_ipc(h, "system.pause", {"paused": True})
            paused = True
            s_p, _, p_p = wrong.__class__(https_url, token, ssl_ctx=ssl_ctx).rpc_status("tools/list", {"_meta": {}}, version="2026-07-28")
            unp = h_ipc(h, "system.pause", {"paused": False})
            paused = False
            s_u, _, _ = C.MCPClient(https_url, token, ssl_ctx=ssl_ctx).rpc_status("tools/list", {"_meta": {}}, version="2026-07-28")
            check("paused.service_paused_403_and_resume_200",
                  s_p == 403 and ((p_p.get("error") or {}).get("code") == "service_paused") and s_u == 200,
                  {"paused_status": s_p, "paused_error": p_p.get("error"), "resume_status": s_u,
                   "pause_result_keys": list(pr.keys())})
        finally:
            if paused:
                try:
                    h_ipc(h, "system.pause", {"paused": False})
                except Exception:
                    pass

        # Final audit snapshot for deliverables
        time.sleep(0.2)
        final_items = audit_rows(h, {"key_id": kid, "limit": 300})
        mcp_items = [it for it in final_items if it.get("mcp_method") in ("tools/list", "tools/call")]
        hashes = sorted(set(it.get("tool") for it in mcp_items if it.get("mcp_method") == "tools/call"))
        RESULTS["claude"]["final_audit_tool_sequence"] = hashes
        RESULTS["claude"]["final_audit_rows"] = scrub(final_items)
        RESULTS["claude"]["final_protocol_versions"] = sorted(set(it.get("protocol_version") for it in mcp_items if it.get("protocol_version")))
        RESULTS["claude"]["final_transport_modes"] = sorted(set(it.get("transport_mode") for it in mcp_items if it.get("transport_mode") in ("stateless", "stateful")))
        RESULTS["claude"]["final_remote_addrs"] = sorted(set(it.get("remote_addr") for it in mcp_items if it.get("remote_addr")))
        audit_doc = {
            "suite": "t23_claude_https_gpui",
            "key_id": kid,
            "key_name": "t23-claude-https-gpui",
            "session_id": sid,
            "approval_id": aid,
            "rows": RESULTS["claude"]["final_audit_rows"],
            "session_resumed_rows": RESULTS["claude"]["resumed_audit_rows"],
        }
        AUDIT_PATH.write_text(json.dumps(scrub(audit_doc), ensure_ascii=False, indent=1), encoding="utf-8")
        check("claude.final_audit_has_close_and_proxy_addrs",
              any(it.get("tool") == "session_close" and it.get("result_status") == "success" for it in final_items) and
              bool(RESULTS["claude"]["final_remote_addrs"]) and
              all(a.startswith("127.0.0.1:") or a.startswith("[::1]:") for a in RESULTS["claude"]["final_remote_addrs"]) and
              RESULTS["claude"]["final_protocol_versions"] == ["2026-07-28"] and RESULTS["claude"]["final_transport_modes"] == ["stateless"],
              {"tools": hashes, "protocol_versions": RESULTS["claude"]["final_protocol_versions"],
               "transport_modes": RESULTS["claude"]["final_transport_modes"],
               "remote_addrs": RESULTS["claude"]["final_remote_addrs"]})

        after_hash = C.sha256_file(str(real_cfg)) if real_cfg.exists() else None
        check("claude.real_user_config_untouched_after_flow", before_hash == after_hash,
              {"real_config_exists": before_hash is not None, "unchanged": before_hash == after_hash})

        # Cleanup own Spaces while harness still alive, then stop harness/sidecar and test stopped service
        spaces_after = C.cleanup_own_spaces(EGO_BROWSER)
        RESULTS["extra"]["spaces_after"] = spaces_after
        check("spaces.unchanged_cleaned",
              spaces_after.get("own_count") == 0 and
              spaces_after.get("user_count") == RESULTS["extra"]["spaces_before"].get("user_count"),
              {"before": RESULTS["extra"]["spaces_before"], "after": spaces_after})
        h.quit()
        h = None
        stopped_direct = False
        detail_stop = {}
        try:
            direct = C.MCPClient("http://127.0.0.1:%d/mcp" % sidecar_port, token)
            direct.rpc_status("tools/list", {"_meta": {}}, version="2026-07-28")
            detail_stop["direct"] = "unexpected_success"
        except Exception as e:
            stopped_direct = True
            detail_stop["direct_error"] = scrub("%s: %s" % (type(e).__name__, e))
        try:
            via_proxy = C.MCPClient(https_url, token, ssl_ctx=ssl_ctx).rpc_status("tools/list", {"_meta": {}}, version="2026-07-28")
            detail_stop["proxy_status"] = via_proxy[0]
            stopped_proxy = via_proxy[0] == 502
        except Exception as e:
            detail_stop["proxy_error"] = scrub("%s: %s" % (type(e).__name__, e))
            stopped_proxy = True
        check("negative.service_stopped_errors", stopped_direct and stopped_proxy, detail_stop)
        RESULTS["extra"]["spaces_after_final"] = C.cleanup_own_spaces(EGO_BROWSER)
    except Exception as e:
        failed = True
        import traceback
        traceback.print_exc()
        RESULTS["error"] = scrub("%s: %s" % (type(e).__name__, e))
    finally:
        if proxy is not None:
            try:
                proxy.stop()
            except Exception:
                pass
        if h is not None:
            try:
                h.quit()
            except Exception:
                pass
        try:
            RESULTS["extra"]["spaces_cleanup_final"] = C.cleanup_own_spaces(EGO_BROWSER)
        except Exception as e:
            RESULTS["extra"]["spaces_cleanup_final"] = {"cleanup_error": scrub(str(e))}
        passed = sum(1 for c in RESULTS["checks"] if c["ok"])
        RESULTS["summary"] = "%d/%d passed" % (passed, len(RESULTS["checks"]))
        RESULTS["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        RESULTS_PATH.write_text(json.dumps(scrub(RESULTS), ensure_ascii=False, indent=1), encoding="utf-8")
        if _logf:
            _logf.close()
        if TEMP_BASE and not ARGS.keep:
            shutil.rmtree(BASE, ignore_errors=True)
        elif ARGS.keep:
            log("kept working dir: " + str(BASE))
    log("SUMMARY " + RESULTS["summary"])
    log("results: " + str(RESULTS_PATH))
    return 0 if (not failed and not RESULTS.get("error") and all(c["ok"] for c in RESULTS["checks"])) else 1


if __name__ == "__main__":
    sys.exit(main())