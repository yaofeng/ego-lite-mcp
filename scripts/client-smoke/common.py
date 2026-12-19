#!/usr/bin/env python3
"""Shared helpers for Task 20 / 0.1.0-internal.2 (75b0a04) client verification.

Self-contained so the delivered scripts do not depend on earlier rounds.
All state lives in a caller-provided temporary base directory; only temporary
keys, loopback pages and self-created egomcp-sess_* Spaces are used.
"""
import base64
import concurrent.futures
import hashlib
import http.client
import json
import os
import re
import shutil
import socket
import ssl
import subprocess
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

OPENSSL = shutil.which("openssl") or "/usr/bin/openssl"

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


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def run_ego_js(ego_browser, js, timeout=30):
    p = subprocess.run([ego_browser, "nodejs"], input=js, text=True,
                       capture_output=True, timeout=timeout)
    return p.returncode, p.stdout, p.stderr


def list_egomcp_spaces(ego_browser):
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
    return {"error": "list spaces failed", "rc": rc, "err_tail": err[-300:]}


def cleanup_own_spaces(ego_browser):
    info = list_egomcp_spaces(ego_browser)
    if info.get("own_count", 0) == 0:
        return info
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
    return list_egomcp_spaces(ego_browser)


class Sidecar:
    def __init__(self, data_dir, port, log_path, egomcp, tmp_dir, ego_browser,
                 extra_env=None):
        os.makedirs(data_dir, exist_ok=True)
        os.makedirs(tmp_dir, exist_ok=True)
        self.egomcp = egomcp
        self.tmp_dir = tmp_dir
        self.logf = open(log_path, "ab")
        path_dirs = []
        ego_dir = os.path.dirname(os.path.abspath(ego_browser))
        if ego_dir:
            path_dirs.append(ego_dir)
        for d in os.environ.get("PATH", "").split(os.pathsep):
            if d and d not in path_dirs:
                path_dirs.append(d)
        for d in ("/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"):
            if d not in path_dirs:
                path_dirs.append(d)
        env = {
            "HOME": os.environ.get("HOME", ""),
            "PATH": os.pathsep.join(path_dirs),
            "TMPDIR": tmp_dir,
            "EGOMCP_DATA_DIR": data_dir,
            "EGOMCP_LISTEN_ADDR": "127.0.0.1:%d" % port,
            "EGOMCP_EGO_BROWSER_PATH": ego_browser,
        }
        if os.environ.get("SYSTEMROOT"):
            env["SYSTEMROOT"] = os.environ["SYSTEMROOT"]
        if extra_env:
            env.update(extra_env)
        self.proc = subprocess.Popen([egomcp], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=self.logf, env=env, text=True, bufsize=1)
        self._id = 0
        self._pending = {}
        self._lock = threading.Lock()
        self.events = []
        self._closed = False
        self._reader = threading.Thread(target=self._read, daemon=True)
        self._reader.start()
        self.pid = self.proc.pid
        self.port = port
        self.url = "http://127.0.0.1:%d/mcp" % port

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
            self.proc.stdin.write(json.dumps(frame, ensure_ascii=False) + "\n")
            self.proc.stdin.flush()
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

    def wait_ready(self, timeout=10):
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
    def __init__(self, url, token, ssl_ctx=None, timeout=40):
        self.url = url
        self.token = token
        self.next_id = 0
        self.timeout = timeout
        self.ssl_ctx = ssl_ctx

    def _parse(self, body, ctype):
        if not body.strip():
            return {}
        if "text/event-stream" in (ctype or ""):
            for line in body.decode(errors="replace").splitlines():
                if line.startswith("data:"):
                    p = line[5:].strip()
                    if p:
                        return json.loads(p)
            raise RuntimeError("no SSE data frame")
        return json.loads(body)

    def post(self, body, headers=None, method="POST"):
        h = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "Authorization": "Bearer " + self.token,
        }
        if headers:
            h.update(headers)
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.url, data=data, headers=h, method=method)
        try:
            kw = {"timeout": self.timeout}
            if self.ssl_ctx is not None and self.url.startswith("https://"):
                kw["context"] = self.ssl_ctx
            with urllib.request.urlopen(req, **kw) as resp:
                return resp.status, dict(resp.headers), self._parse(resp.read(), resp.headers.get("Content-Type", ""))
        except urllib.error.HTTPError as e:
            raw = e.read()
            try:
                parsed = json.loads(raw)
            except Exception:
                parsed = {"raw": raw.decode(errors="replace")}
            return e.code, dict(e.headers), parsed

    def rpc_status(self, method, params=None, tool=None, version="2026-07-28", session_id=None):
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
        return self.post(body, headers)

    def tool(self, name, arguments, version="2026-07-28"):
        status, headers, parsed = self.rpc_status("tools/call", {"name": name, "arguments": arguments},
                                                  tool=name, version=version)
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
        return {"status": status, "raw": res, "parsed": parsed, "isError": is_err, "sc": sc, "error": err}

    def tools_list(self, version="2026-07-28"):
        status, headers, parsed = self.rpc_status("tools/list", {"_meta": {}}, version=version)
        tools = ((parsed.get("result") or {}).get("tools") or [])
        return status, [t.get("name") for t in tools], parsed


class PageServer:
    """Loopback test server with unique markers, click/fill form; no external network."""

    def __init__(self, nonce="t23"):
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
                u = self.path.split("?", 1)[0]
                if u.startswith("/page/"):
                    self._page(u[len("/page/"):])
                    return
                self._send(404, "not found", "text/plain")

            def _page(self, name):
                marker = "EGOT23-%s-%s-%s" % (outer.nonce, name, hashlib.sha256(name.encode()).hexdigest()[:8])
                outer.markers[name] = marker
                html = """<!doctype html><html><head><meta charset="utf-8"><title>EgoTest %(name)s</title></head>
<body><h1 id="marker">%(marker)s</h1>
<p id="intro">Unique marker for %(name)s: %(marker)s</p>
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
</script></body></html>""" % {"name": name, "marker": marker}
                self._send(200, html)

        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.srv.daemon_threads = True
        self.port = self.srv.server_address[1]
        self.thread = threading.Thread(target=self.srv.serve_forever, daemon=True)
        self.thread.start()

    def url(self, path):
        return "http://127.0.0.1:%d%s" % (self.port, path)

    def stop(self):
        try:
            self.srv.shutdown()
            self.srv.server_close()
        except Exception:
            pass


def generate_tls(tls_dir):
    """Create a throwaway test CA and localhost server cert using openssl."""
    os.makedirs(tls_dir, exist_ok=True)
    openssl = OPENSSL
    ca_key = os.path.join(tls_dir, "ca.key")
    ca_crt = os.path.join(tls_dir, "ca.crt")
    srv_key = os.path.join(tls_dir, "server.key")
    csr = os.path.join(tls_dir, "server.csr")
    srv_crt = os.path.join(tls_dir, "server.crt")
    ext = os.path.join(tls_dir, "server.ext")

    def run(args):
        r = subprocess.run([openssl] + args, text=True, capture_output=True)
        if r.returncode != 0:
            raise RuntimeError("openssl failed: " + r.stderr[-500:])
        return r

    run(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", ca_key,
         "-out", ca_crt, "-days", "2", "-subj", "/CN=EgoLite T23 Test CA",
         "-addext", "basicConstraints=critical,CA:TRUE",
         "-addext", "keyUsage=critical,keyCertSign,cRLSign"])
    run(["req", "-newkey", "rsa:2048", "-nodes", "-keyout", srv_key,
         "-out", csr, "-subj", "/CN=localhost"])
    with open(ext, "w", encoding="utf-8") as f:
        f.write("basicConstraints=CA:FALSE\n"
                "keyUsage=digitalSignature,keyEncipherment\n"
                "extendedKeyUsage=serverAuth\n"
                "subjectAltName=DNS:localhost,DNS:mcp.localhost,IP:127.0.0.1\n")
    run(["x509", "-req", "-in", csr, "-CA", ca_crt, "-CAkey", ca_key,
         "-CAcreateserial", "-out", srv_crt, "-days", "2", "-extfile", ext])
    return ca_crt, srv_crt, srv_key


class ProxyHandler(BaseHTTPRequestHandler):
    """Loopback reverse proxy from TLS front-end to a plain HTTP MCP backend."""
    protocol_version = "HTTP/1.1"
    backend_port = None
    backend_host = "127.0.0.1"

    def log_message(self, *a):
        pass

    def _body(self):
        n = int(self.headers.get("Content-Length") or "0")
        return self.rfile.read(n) if n else b""

    def _fwd(self, method):
        body = self._body() if method in ("POST", "PUT", "PATCH") else None
        headers = {}
        for k, v in self.headers.items():
            if k.lower() in ("connection", "content-length", "transfer-encoding", "accept-encoding"):
                continue
            headers[k] = v
        conn = http.client.HTTPConnection(self.backend_host, self.backend_port, timeout=180)
        try:
            conn.request(method, self.path, body=body, headers=headers)
            resp = conn.getresponse()
            self.send_response(resp.status)
            clen = resp.getheader("Content-Length")
            for k, v in resp.getheaders():
                if k.lower() in ("transfer-encoding", "connection", "content-length"):
                    continue
                self.send_header(k, v)
            self.send_header("X-Accel-Buffering", "no")
            if clen is not None:
                self.send_header("Content-Length", clen)
            else:
                self.send_header("Connection", "close")
                self.close_connection = True
            self.end_headers()
            if clen is not None:
                rem = int(clen)
                while rem > 0:
                    d = resp.read(min(65536, rem))
                    if not d:
                        break
                    self.wfile.write(d)
                    self.wfile.flush()
                    rem -= len(d)
            else:
                while True:
                    d = resp.read1(4096) if hasattr(resp, "read1") else resp.read(4096)
                    if not d:
                        break
                    self.wfile.write(d)
                    self.wfile.flush()
        except Exception:
            try:
                self.send_response(502)
                self.send_header("Content-Length", "0")
                self.end_headers()
            except Exception:
                pass
        finally:
            conn.close()

    def do_POST(self):
        self._fwd("POST")

    def do_GET(self):
        self._fwd("GET")

    def do_DELETE(self):
        self._fwd("DELETE")


class TLSReverseProxy:
    def __init__(self, backend_port, ca_crt, srv_crt, srv_key):
        handler = type("BoundProxyHandler", (ProxyHandler,), {"backend_port": backend_port})
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.server.daemon_threads = True
        self.port = self.server.server_address[1]
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(srv_crt, srv_key)
        self.server.socket = ctx.wrap_socket(self.server.socket, server_side=True)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    @property
    def url(self):
        return "https://localhost:%d/mcp" % self.port

    def stop(self):
        try:
            self.server.shutdown()
            self.server.server_close()
        except Exception:
            pass


def sanitize_obj(obj, replacements=None):
    """Best-effort redaction for logs/results delivered to the issue."""
    if isinstance(obj, str):
        s = obj
        if replacements:
            for k in sorted(replacements, key=len, reverse=True):
                if k:
                    s = s.replace(k, replacements[k])
        s = re.sub(r"egomcp_[A-Za-z0-9_-]{10,}", "egomcp_<redacted>", s)
        s = re.sub(r"/Users/[^/\s\"']+", "<home>", s)
        s = re.sub(r"/home/[^/\s\"']+", "<home>", s)
        s = re.sub(r"(?i)[A-Za-z]:\\Users\\[^\\\s\"']+", "<home>", s)
        s = re.sub(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}", "<email>", s)
        s = re.sub(r"\b[A-Za-z0-9-]+\.local\b", "<host.local>", s)
        try:
            hn = socket.gethostname()
            if hn and len(hn) > 3:
                s = s.replace(hn, "<host>")
        except Exception:
            pass
        return s
    if isinstance(obj, list):
        return [sanitize_obj(x, replacements) for x in obj]
    if isinstance(obj, dict):
        out = {}
        for k, v in obj.items():
            lk = str(k).lower()
            if lk in ("authorization", "token", "api_key", "servername", "installationid") and v:
                out[k] = "[REDACTED]"
            else:
                out[k] = sanitize_obj(v, replacements)
        return out
    return obj