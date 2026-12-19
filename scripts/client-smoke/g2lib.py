import json, os, re, queue, shutil, socket, subprocess, tempfile, threading, time, urllib.request, urllib.error, http.server, socketserver

# Portable defaults; callers (e.g. claude_https_gpui.py) may override BASE and
# HARNESS_BIN on the module before constructing Harness().
ROOT = os.environ.get("EGOMCP_WORKDIR", os.getcwd())
REPO = os.environ.get("EGOMCP_REPO", ROOT)
LOGS = os.environ.get("EGOMCP_LOGS", ROOT)
BASE = os.environ.get("G2_BASE", os.path.join(tempfile.gettempdir(), "g2-harness"))
TOOLS = os.environ.get("G2_TOOLS", os.path.dirname(os.path.abspath(__file__)))
OCR_SERVER = os.environ.get("G2_OCR_SERVER", os.path.join(TOOLS, "ocr_server"))
HARNESS_BIN = os.environ.get("G2_HARNESS_BIN", os.environ.get("HARNESS_BIN", ""))

def norm(s):
    if s is None: return ""
    return (str(s).replace("：", ":").replace("，", ",").replace("．", ".").replace("•", " ")
            .replace("（", "(").replace("）", ")").replace(" \t", " "))

def sanitize_text(s):
    if not isinstance(s, str): return s
    s = re.sub(r"egomcp_[A-Za-z0-9_-]{12,}", "egomcp_<redacted>", s)
    home = os.path.expanduser("~")
    if home and home not in ("~", "/"):
        s = s.replace(home, "<home>")
    s = re.sub(r"/(" + "Users|home" + r")/[A-Za-z0-9._-]+", r"/\1/<redacted>", s)
    s = re.sub(r"(?i)([A-Za-z]:[\\/]Users[\\/])[^\\/\s]+", r"\1<redacted>", s)
    s = re.sub(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b", "<email>", s)
    host = socket.gethostname()
    if host:
        s = s.replace(host, "<host>")
        short = host.split(".")[0]
        if len(short) >= 4:
            s = s.replace(short, "<host>")
    if ROOT:
        s = s.replace(ROOT, "<workdir>")
    return s

def sanitize_obj(o):
    if isinstance(o, str): return sanitize_text(o)
    if isinstance(o, list): return [sanitize_obj(x) for x in o]
    if isinstance(o, dict): return {k: sanitize_obj(v) for k, v in o.items()}
    return o

def compact(s):
    return re.sub(r"[\s:,.。·•()（）\[\]【】「」《》\"'`|/\\_-]", "", norm(s)).replace("墻", "墙").lower()

class _OCRProc:
    def __init__(self, warm_path):
        self.p = subprocess.Popen([OCR_SERVER, warm_path], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, text=True, bufsize=1)
        while True:
            line = self.p.stdout.readline()
            if not line: raise RuntimeError("ocr server died")
            if line.strip() == "__READY__": break

    def ocr(self, path):
        self.p.stdin.write(path + "\n"); self.p.stdin.flush()
        items = []
        while True:
            line = self.p.stdout.readline()
            if not line: raise RuntimeError("ocr server died mid-request")
            line = line.rstrip("\n")
            if line == "__OCR_END__": break
            parts = line.split("\t")
            if len(parts) < 7: continue
            x, y, w, h, cx, cy = map(float, parts[:6])
            text = parts[6]
            items.append({"x": x, "y": y, "w": w, "h": h, "cx": cx, "cy": cy, "text": text})
        return items

    def close(self):
        try:
            self.p.stdin.write("__QUIT__\n"); self.p.stdin.flush()
            self.p.wait(timeout=2)
        except Exception:
            try: self.p.kill()
            except Exception: pass

_ocr_proc = None
def ocr(path, warm_path=None):
    global _ocr_proc
    if _ocr_proc is None:
        wp = warm_path or (BASE + "/main/shots/01-overview.png")
        _ocr_proc = _OCRProc(wp)
    return _ocr_proc.ocr(path)

def shutdown_ocr():
    global _ocr_proc
    if _ocr_proc is not None:
        _ocr_proc.close(); _ocr_proc = None

class Harness:
    def __init__(self, name="main"):
        self.name = name
        self.dir = BASE + "/" + name
        self.data_dir = self.dir + "/data"
        self.tmp_dir = self.dir + "/tmp/"
        self.shots = self.dir + "/shots"
        os.makedirs(self.data_dir, exist_ok=True); os.makedirs(self.tmp_dir, exist_ok=True); os.makedirs(self.shots, exist_ok=True)
        self.stderr_path = self.dir + "/harness.stderr.log"
        self.transcript_path = self.dir + "/harness.transcript.jsonl"
        self.transcript = open(self.transcript_path, "a", encoding="utf-8")
        env = os.environ.copy()
        env.update({
            "EGOMCP_BIN": BASE + "/neutral-bin/egomcp",
            "EGOMCP_EGO_BROWSER_PATH": BASE + "/neutral-bin/ego-browser",
            "EGOMCP_DATA_DIR": self.data_dir,
            "TMPDIR": self.tmp_dir,
        })
        env.pop("EGOMCP_LISTEN_ADDR", None)
        self.errf = open(self.stderr_path, "ab")
        self.p = subprocess.Popen([HARNESS_BIN], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=self.errf, env=env, text=True, bufsize=1)
        self.q = queue.Queue()
        self.rid = 0
        self.closed = False
        threading.Thread(target=self._reader, daemon=True).start()
        self._wait_ready()

    def _reader(self):
        for line in self.p.stdout:
            line = line.strip()
            if not line: continue
            try: obj = json.loads(line)
            except Exception: continue
            self.q.put(obj)

    def _wait_ready(self, timeout=15):
        t0 = time.time()
        while time.time() - t0 < timeout:
            st = self.state()
            if st and st.get("initial_loaded") and st.get("overview", {}).get("status") and st.get("settings", {}).get("loaded"):
                return st
            time.sleep(0.1)
        self.p.kill()
        raise RuntimeError("harness not ready; stderr=" + open(self.stderr_path, errors="replace").read()[-500:])

    def cmd(self, line, timeout=15):
        self.rid += 1
        myid = self.rid
        self.p.stdin.write(line + "\n"); self.p.stdin.flush()
        end = time.time() + timeout
        while time.time() < end:
            try:
                obj = self.q.get(timeout=max(0.01, end - time.time()))
            except queue.Empty:
                break
            if obj.get("id") == myid:
                rec = {"t": time.time(), "cmd": sanitize_text(line), "resp": sanitize_obj(obj)}
                self.transcript.write(json.dumps(rec, ensure_ascii=False) + "\n"); self.transcript.flush()
                if not obj.get("ok"):
                    raise RuntimeError(f"harness cmd failed: {line}: {obj}")
                return obj.get("result")
        raise RuntimeError(f"harness cmd timeout: {line[:200]}")

    def state(self):
        return self.cmd("state")

    def click(self, x, y):
        return self.cmd(f"click {x:.1f} {y:.1f}")

    def move(self, x, y):
        return self.cmd(f"move {x:.1f} {y:.1f}")

    def scroll(self, x, y, dy):
        return self.cmd(f"scroll {x} {y} {dy}")

    def type(self, text):
        return self.cmd("type " + text)

    def key(self, k):
        return self.cmd("key " + k)

    def tick(self, ms):
        return self.cmd(f"tick {ms}")

    def pump(self, real_ms=300, advance_ms=0):
        return self.cmd(f"pump {int(real_ms)} {int(advance_ms)}", timeout=max(10, real_ms/1000 + 10))

    def shot(self, name):
        path = name if os.path.isabs(name) else os.path.join(self.shots, name)
        return self.cmd("shot " + path)

    def shot_ocr(self, name, warm_path=None):
        path = name if os.path.isabs(name) else os.path.join(self.shots, name)
        r = self.shot(path)
        items = ocr(path, warm_path=warm_path)
        return path, items

    def sidecar(self, method, params=None):
        return self.cmd("sidecar " + json.dumps({"method": method, "params": params or {}}, ensure_ascii=False))

    def quit(self):
        if self.closed: return
        self.closed = True
        try:
            r = self.cmd("quit", timeout=10)
        except Exception:
            r = None
        try:
            self.p.wait(timeout=8)
        except Exception:
            try: self.p.kill()
            except Exception: pass
        try: self.transcript.close()
        except Exception: pass
        try: self.errf.close()
        except Exception: pass
        return r

def find(items, needle, match="compact"):
    nc = compact(needle) if match == "compact" else norm(needle).strip().lower()
    out = []
    for it in items:
        t = compact(it["text"]) if match == "compact" else norm(it["text"]).lower()
        if nc in t:
            out.append(it)
    return out

def find_exact(items, needle):
    nc = compact(needle)
    return [it for it in items if compact(it["text"]) == nc]

def fmt_items(items, limit=80):
    return "\n".join(f"{it['x']:.0f},{it['y']:.0f} {it['w']:.0f}x{it['h']:.0f} c=({it['cx']:.0f},{it['cy']:.0f}) {it['text']}" for it in items[:limit])

def click_ocr(h, needle, shot=None, pick=0, match="compact", exclude=None):
    path, items = h.shot_ocr(shot or "_tmp_ocr.png")
    hits = find(items, needle, match=match)
    if exclude:
        ex = [compact(x) if match == "compact" else norm(x).lower() for x in exclude]
        hits = [it for it in hits if not any(e in (compact(it["text"]) if match == "compact" else norm(it["text"]).lower()) for e in ex)]
    if not hits:
        raise RuntimeError(f"click_ocr not found: {needle!r}\n" + fmt_items(items))
    it = hits[min(pick, len(hits)-1)]
    res = h.click(it["cx"], it["cy"])
    return it, res, items

def scroll_until_ocr(h, needle, max_scroll=8, step=-300, x=590, y=500, shot="_tmp_scroll.png"):
    items = []
    for i in range(max_scroll + 1):
        path, items = h.shot_ocr(shot)
        hits = find(items, needle)
        if hits:
            return hits[0], items
        h.scroll(x, y, step)
        h.pump(60, 0)
    return None, items

def scroll_top(h, reps=8, step=450, x=590, y=500):
    for _ in range(reps):
        h.scroll(x, y, step)
    h.pump(60, 0)

def scroll_down(h, dy, x=590, y=500):
    h.scroll(x, y, dy)
    h.pump(60, 0)

class Loopback:
    def __init__(self, body=None):
        self.port = None
        html = body or """<!doctype html><html><head><meta charset="utf-8"><title>G2 Loopback</title></head>
<body><h1 id="title">G2 HISTORY PAGE</h1><input id="input" value=""><button id="start-btn">Start</button></body></html>"""
        data = html.encode()
        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(200); self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(data))); self.end_headers(); self.wfile.write(data)
            def log_message(self, *a): pass
        class S(socketserver.ThreadingTCPServer):
            allow_reuse_address = True
        self.srv = S(("127.0.0.1", 0), H)
        self.port = self.srv.server_address[1]
        self.t = threading.Thread(target=self.srv.serve_forever, daemon=True); self.t.start()

    def url(self):
        return f"http://127.0.0.1:{self.port}/g2.html"

    def stop(self):
        try: self.srv.shutdown(); self.srv.server_close()
        except Exception: pass

class MCPClient:
    def __init__(self, url, token):
        self.url = url; self.token = token; self.next_id = 0
    def _parse(self, body, ctype):
        if not body.strip(): return {}
        if "text/event-stream" in (ctype or ""):
            for line in body.decode().splitlines():
                if line.startswith("data:"):
                    p = line[5:].strip()
                    if p: return json.loads(p)
            raise RuntimeError("no SSE data")
        return json.loads(body)
    def post(self, body, headers=None):
        h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream", "Authorization": "Bearer " + self.token}
        if headers: h.update(headers)
        req = urllib.request.Request(self.url, data=json.dumps(body).encode(), headers=h, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                return resp.status, dict(resp.headers), self._parse(resp.read(), resp.headers.get("Content-Type", ""))
        except urllib.error.HTTPError as e:
            raw = e.read()
            try: parsed = json.loads(raw)
            except Exception: parsed = {"raw": raw.decode(errors="replace")}
            return e.code, dict(e.headers), parsed
    def rpc(self, method, params=None, tool=None, version="2026-07-28"):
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
            if tool is not None: headers["Mcp-Name"] = tool
        status, _, parsed = self.post(body, headers)
        if status != 200:
            raise RuntimeError(f"{method}: HTTP {status}: {parsed}")
        return parsed
    def tool(self, name, arguments):
        parsed = self.rpc("tools/call", {"name": name, "arguments": arguments}, tool=name)
        res = parsed.get("result") or {}
        sc = res.get("structuredContent") or {}
        is_err = bool(res.get("isError"))
        err = None
        if is_err:
            err = sc.get("error_code") or (res.get("content") or [{}])[0].get("text")
        return {"raw": res, "isError": is_err, "sc": sc, "error": err}

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def _ego_browser_bin():
    return (os.environ.get("EGOMCP_EGO_BROWSER_PATH") or os.environ.get("EGO_BROWSER_BIN")
            or shutil.which("ego-browser") or os.path.expanduser("~/.local/bin/ego-browser"))

def run_ego_js(js, timeout=30):
    p = subprocess.run([_ego_browser_bin(), "nodejs"], input=js, text=True, capture_output=True, timeout=timeout)
    return p.returncode, p.stdout, p.stderr

def list_egomcp_spaces():
    js = """
const spaces = await listTaskSpaces();
const mine = spaces.filter((s) => s.name && s.name.startsWith("egomcp-sess_"));
console.log(JSON.stringify({count: spaces.length, mine: mine.map((s) => ({name: s.name, state: s.state, ownership: s.ownership}))}));
"""
    rc, out, err = run_ego_js(js)
    for line in reversed((out + "\n" + err).splitlines()):
        line = line.strip()
        if line.startswith("{") and "mine" in line:
            try: return json.loads(line)
            except Exception: pass
    return {"rc": rc, "out": out[-500:], "err": err[-500:]}

def cleanup_egomcp_spaces():
    info = list_egomcp_spaces()
    names = [m["name"] for m in info.get("mine", [])]
    if names:
        js = "const names = " + json.dumps(names) + ";\n"
        js += """
const spaces = await listTaskSpaces();
for (const s of spaces) {
  if (!s.name || !s.name.startsWith("egomcp-sess_")) continue;
  try {
    let task = await useTaskSpace(s.name);
    await task.finish({ keep: [] });
    console.log("finished " + s.name);
  } catch (e) {
    try {
      let task = await takeOverTaskSpace(s.name);
      await task.finish({ keep: [] });
      console.log("tookover+finished " + s.name);
    } catch (e2) { console.log("cleanup error " + s.name + ": " + e2); }
  }
}
"""
        rc, out, err = run_ego_js(js)
        info["cleanup_rc"] = rc; info["cleanup_out"] = out[-800:]; info["cleanup_err"] = err[-500:]
    return info