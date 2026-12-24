#!/usr/bin/env python3
"""Task 7/8 desktop theme acceptance: paired light/dark fixture screenshots,
runtime theme switching, draft/focus/countdown retention and remote-cancel
dialog handling.

It drives the offscreen GPUI `acceptance` binary built from the same checkout:

    cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance

Usage (on macOS, Intel Mac Task 8):
  python3 scripts/ui-theme-acceptance.py \
    --driver desktop/target/debug/acceptance \
    --out build/ui-theme-acceptance

Optional real-sidecar runtime phase (no fixture):
  python3 scripts/ui-theme-acceptance.py --driver ... \
    --egomcp /path/to/EgoLiteMCP.app/Contents/Resources/egomcp \
    --ego-browser "$(command -v ego-browser)"

It also runs a 1280x800 / 1100x720 x light/dark stress matrix
(`--stress-fixture`, default `desktop/testdata/ui_fixture_stress.json`) with
long Chinese titles/URLs and button visibility/click regressions (needs macOS
`sips`/PIL for pixel checks; skipped otherwise). The same matrix scrolls the
History workspace into the session list, opens details and refreshes them.
The script never touches user Spaces or user config: fixture runs use isolated
temporary data dirs; the optional runtime phase requires explicit paths and
only checks theme switching (it does not create sessions/keys).
"""
import argparse
import base64
import hashlib
import json
import os
import queue
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from pathlib import Path

SCREENS = ["overview", "keys", "settings", "history", "session-detail", "approval-dialog"]

THEME = {
    "light": {
        "bg": 0xf4f6f9, "surface": 0xffffff, "surface_alt": 0xf8fafc, "sidebar": 0xf9fafb,
        "border": 0xe6eaf0, "text": 0x1d2939, "accent": 0x2563eb, "accent_soft": 0xedf2ff,
        "warning": 0xb45309, "warning_soft": 0xfff5e6, "approval_bg": 0xfffbf4,
        "approval_primary": 0xb45309, "success": 0x067a56, "danger": 0xc43232,
        "primary": 0x2563eb, "info_soft": 0xedf4ff, "dialog_close_bg": 0xf4f6f8,
        "overlay_rgb": 0x121c2d, "overlay_alpha": 0.42,
    },
    "dark": {
        "bg": 0x0b1220, "surface": 0x111b2d, "surface_alt": 0x16243a, "sidebar": 0x0e1727,
        "border": 0x243349, "text": 0xe8eff8, "accent": 0x60a5fa, "accent_soft": 0x172e4e,
        "warning": 0xf8bd62, "warning_soft": 0x352a1b, "approval_bg": 0x2d251b,
        "approval_primary": 0xd88a2d, "success": 0x3ddc97, "danger": 0xff8585,
        "primary": 0x2563eb, "info_soft": 0x172e4e, "dialog_close_bg": 0x1b2a42,
        "overlay_rgb": 0x000000, "overlay_alpha": 0.58,
    },
}

SCREEN_WORKSPACE = {
    "overview": "Overview", "keys": "Keys", "settings": "Settings",
    "history": "History", "session-detail": "History", "approval-dialog": "History",
}


def rgb_tuple(v):
    return ((v >> 16) & 255, (v >> 8) & 255, v & 255)


def wcag_contrast(fg, bg):
    """WCAG 2.1 relative-luminance contrast ratio for two 0xRRGGBB colors."""
    def linear(channel):
        c = channel / 255.0
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    def luminance(value):
        r, g, b = rgb_tuple(value)
        return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)

    a, b = luminance(fg), luminance(bg)
    hi, lo = max(a, b), min(a, b)
    return (hi + 0.05) / (lo + 0.05)


def close_rgb(a, b, tol=5):
    return abs(a[0] - b[0]) <= tol and abs(a[1] - b[1]) <= tol and abs(a[2] - b[2]) <= tol


def blend(src, overlay_rgb, alpha):
    ov = rgb_tuple(overlay_rgb)
    return tuple(round(src[i] * (1.0 - alpha) + ov[i] * alpha) for i in range(3))


def is_overview_scroll_child(k):
    """Overview panel rows/cards live inside internal scroll areas, so they
    may sit vertically outside the viewport while remaining horizontally
    inside the panel."""
    return k.startswith((
        "overview-session-row-",
        "overview-recent-row-",
        "overview-recent-title-",
        "overview-recent-time-",
        "overview-recent-status-",
        "overview-recent-duration-",
        "overview-approval-card-",
        "overview-client-row-",
    ))


class Driver:
    def __init__(self, binary, fixture=None, screen=None, env_extra=None, log_path=None, width=1280, height=800):
        env = os.environ.copy()
        env.setdefault("TMPDIR", tempfile.gettempdir())
        if env_extra:
            env.update(env_extra)
        args = [str(binary)]
        args += ["--width", str(width), "--height", str(height)]
        if fixture:
            args += ["--fixture", str(fixture)]
            if screen:
                args += ["--screen", screen]
        self.log = open(log_path, "ab") if log_path else subprocess.DEVNULL
        self.proc = subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log,
            env=env, text=True, bufsize=1,
        )
        self.q = queue.Queue()
        self.rid = 0
        self.closed = False
        threading.Thread(target=self._reader, daemon=True).start()

    def _reader(self):
        for line in self.proc.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                self.q.put(json.loads(line))
            except Exception:
                pass

    def cmd(self, line, timeout=30):
        self.rid += 1
        my_id = self.rid
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()
        end = time.time() + timeout
        while time.time() < end:
            try:
                msg = self.q.get(timeout=max(0.01, end - time.time()))
            except queue.Empty:
                break
            if msg.get("id") == my_id:
                if not msg.get("ok"):
                    raise RuntimeError("driver cmd failed: %r -> %r" % (line[:120], msg))
                return msg.get("result")
        raise RuntimeError("driver cmd timeout: %r" % line[:120])

    def state(self):
        return self.cmd("state")

    def theme(self, pref):
        return self.cmd("theme " + pref)

    def simulate(self, appearance):
        return self.cmd("simulate-appearance " + appearance)

    def tick(self, ms):
        return self.cmd("tick %d" % ms)

    def shot(self, path):
        return self.cmd("shot " + str(path), timeout=60)

    def nav(self, workspace):
        return self.cmd("nav " + workspace)

    def open_approval(self, aid):
        return self.cmd("open-approval " + aid)

    def push_event(self, event, seq, data):
        payload = {"type": "push_event", "event": event, "seq": seq, "data": data}
        return self.cmd("message " + json.dumps(payload, ensure_ascii=False))

    def type_text(self, text):
        return self.cmd("type " + text)

    def click(self, x, y):
        return self.cmd("click %.1f %.1f" % (x, y))

    def mousedown(self, x, y, click_count=1, modifiers=()):
        parts = ["mousedown", "%.2f" % x, "%.2f" % y, str(click_count)] + list(modifiers)
        return self.cmd(" ".join(parts))

    def dragmove(self, x, y, modifiers=()):
        parts = ["dragmove", "%.2f" % x, "%.2f" % y] + list(modifiers)
        return self.cmd(" ".join(parts))

    def mouseup(self, x, y, modifiers=()):
        parts = ["mouseup", "%.2f" % x, "%.2f" % y] + list(modifiers)
        return self.cmd(" ".join(parts))

    def simulate_window_active(self, active):
        return self.cmd("simulate-window-active " + ("active" if active else "inactive"))

    def scroll(self, x, y, dy):
        return self.cmd("scroll %.1f %.1f %.1f" % (x, y, dy))

    def layout(self):
        return self.cmd("layout")

    def draghit(self, x, y, click_count=1):
        return self.cmd("draghit %.1f %.1f %d" % (x, y, click_count))

    def respond(self, seq, value=None, error=None):
        payload = {"seq": seq}
        if error is not None:
            payload["error"] = error
        else:
            payload["value"] = value
        return self.cmd("respond " + json.dumps(payload, ensure_ascii=False))

    def respond_error(self, seq, code, message="", field=None):
        error = {"code": code, "message": message}
        if field is not None:
            error["field"] = field
        payload = {"seq": seq, "error": error}
        return self.cmd("respond " + json.dumps(payload, ensure_ascii=False))

    def poll(self):
        return self.cmd("poll")

    def push_event_refresh(self, event, seq, data):
        payload = {"type": "push_event_refresh", "event": event, "seq": seq, "data": data}
        return self.cmd("message " + json.dumps(payload, ensure_ascii=False))

    def quit(self):
        if self.closed:
            return
        self.closed = True
        try:
            self.cmd("quit", timeout=10)
        except Exception:
            pass
        try:
            self.proc.wait(timeout=6)
        except Exception:
            try:
                self.proc.kill()
            except Exception:
                pass
        if hasattr(self.log, "close"):
            self.log.close()


class BMP:
    """Minimal BMP reader used for pixel checks (converted with macOS sips)."""

    def __init__(self, path):
        self.d = open(path, "rb").read()
        self.off = struct.unpack_from("<I", self.d, 10)[0]
        self.w, self.h = struct.unpack_from("<ii", self.d, 18)
        self.bpp = struct.unpack_from("<H", self.d, 28)[0]
        self.top_down = self.h < 0
        self.h = abs(self.h)
        self.row = ((self.w * self.bpp + 31) // 32) * 4
        self.bytespp = self.bpp // 8

    def rgb_at(self, x, y):
        if x < 0 or y < 0 or x >= self.w or y >= self.h:
            return None
        yy = y if self.top_down else (self.h - 1 - y)
        o = self.off + yy * self.row + x * self.bytespp
        b, g, r = self.d[o], self.d[o + 1], self.d[o + 2]
        return (r, g, b)

    def components(self, rgb, tol=16, min_run=8, min_height=4):
        """Solid-colour connected runs (rows merged when gap <= 8)."""
        t = rgb_tuple(rgb)
        rows = []
        step = 1
        for y in range(0, self.h, step):
            yy = y if self.top_down else (self.h - 1 - y)
            base = self.off + yy * self.row
            run = 0
            start = 0
            for x in range(self.w):
                o = base + x * self.bytespp
                if abs(self.d[o + 2] - t[0]) <= tol and abs(self.d[o + 1] - t[1]) <= tol and abs(self.d[o] - t[2]) <= tol:
                    if run == 0:
                        start = x
                    run += 1
                else:
                    if run >= min_run:
                        rows.append((y, start, run))
                    run = 0
            if run >= min_run:
                rows.append((y, start, run))
        comps = []
        cur = None
        for y, xs, rl in rows:
            if cur is not None and y - cur["y1"] <= 8:
                cur["y1"] = y
                cur["x0"] = min(cur["x0"], xs)
                cur["x1"] = max(cur["x1"], xs + rl)
            else:
                if cur is not None:
                    comps.append(cur)
                cur = {"y0": y, "y1": y, "x0": xs, "x1": xs + rl}
        if cur is not None:
            comps.append(cur)
        out = []
        for c in comps:
            if c["y1"] - c["y0"] + 1 >= min_height:
                c["w"] = c["x1"] - c["x0"]
                c["h"] = c["y1"] - c["y0"] + 1
                out.append(c)
        return out

    def count_in_region(self, rgb, x0, y0, x1, y1, tol=10):
        t = rgb_tuple(rgb)
        hit = 0
        x0, y0 = max(0, int(x0)), max(0, int(y0))
        x1, y1 = min(self.w, int(x1)), min(self.h, int(y1))
        for y in range(y0, y1):
            for x in range(x0, x1):
                c = self.rgb_at(x, y)
                if c is not None and close_rgb(c, t, tol):
                    hit += 1
        return hit


def load_scaled_bmp(path, logical_w, logical_h, target_w=640):
    """Downscale a screenshot to target_w (aspect preserved) and return BMP +
    logical/pixel scale factors. Returns None when sips is unavailable."""
    if not shutil.which("sips"):
        return None
    target_h = max(1, round(target_w * logical_h / logical_w))
    tmpdir = tempfile.mkdtemp(prefix="uitheme-small-")
    bmp_path = os.path.join(tmpdir, "small.bmp")
    try:
        r = subprocess.run(
            ["sips", "-z", str(target_h), str(target_w), "-s", "format", "bmp", str(path), "--out", bmp_path],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if r.returncode != 0 or not os.path.exists(bmp_path):
            return None
        bmp = BMP(bmp_path)
        return {
            "bmp": bmp,
            "scale_x": logical_w / float(bmp.w),
            "scale_y": logical_h / float(bmp.h),
        }
    finally:
        shutil.rmtree(tmpdir, ignore_errors=True)


def logical_components(sc, rgb, tol=16, min_run=6, min_height=4):
    comps = sc["bmp"].components(rgb, tol=tol, min_run=min_run, min_height=min_height)
    out = []
    for c in comps:
        out.append({
            "x0": c["x0"] * sc["scale_x"], "x1": c["x1"] * sc["scale_x"],
            "y0": c["y0"] * sc["scale_y"], "y1": c["y1"] * sc["scale_y"],
            "w": (c["x1"] - c["x0"]) * sc["scale_x"],
            "h": (c["y1"] - c["y0"] + 1) * sc["scale_y"],
        })
    return out


def load_image(path):
    """Return object with width/height/rgb_at; uses sips BMP on macOS, PIL if
    available, otherwise PNG-header dimensions only (pixel checks skipped)."""
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError("not a PNG: %s" % path)
    w, h = struct.unpack(">II", data[16:24])
    tmpdir = tempfile.mkdtemp(prefix="uitheme-bmp-")
    bmp_path = os.path.join(tmpdir, "shot.bmp")
    try:
        if shutil.which("sips"):
            r = subprocess.run(["sips", "-s", "format", "bmp", str(path), "--out", bmp_path],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if r.returncode == 0 and os.path.exists(bmp_path):
                b = BMP(bmp_path)
                return {"width": w, "height": h, "img": b, "pixel": b.rgb_at}
        try:
            from PIL import Image  # type: ignore
            im = Image.open(path).convert("RGB")
            return {"width": w, "height": h, "img": im, "pixel": lambda x, y: im.getpixel((x, y)) if 0 <= x < w and 0 <= y < h else None}
        except Exception:
            return {"width": w, "height": h, "img": None, "pixel": None}
    finally:
        shutil.rmtree(tmpdir, ignore_errors=True)


def sample_has_color(image, target, tol=6, step=12, min_ratio=0.0):
    pix = image["pixel"]
    if pix is None:
        return None
    w, h = image["width"], image["height"]
    t = rgb_tuple(target)
    hit = 0
    total = 0
    for y in range(step // 2, h, step):
        for x in range(step // 2, w, step):
            total += 1
            c = pix(x, y)
            if c is not None and close_rgb(c, t, tol):
                hit += 1
    ratio = hit / max(1, total)
    return ratio >= min_ratio, ratio


def strip_state(state, drop_theme=True):
    s = json.loads(json.dumps(state))
    for k in ("clipboard", "window_open", "fixture_mode", "fixture_clock_unix"):
        s.pop(k, None)
    if drop_theme:
        s.pop("theme", None)
    return s


def json_diff(a, b, path=""):
    out = []
    if type(a) != type(b):
        return [f"{path}: type {type(a).__name__} != {type(b).__name__}"]
    if isinstance(a, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a:
                out.append(f"{path}.{k}: missing in left")
            elif k not in b:
                out.append(f"{path}.{k}: missing in right")
            else:
                out.extend(json_diff(a[k], b[k], f"{path}.{k}"))
    elif isinstance(a, list):
        if len(a) != len(b):
            out.append(f"{path}: len {len(a)} != {len(b)}")
        for i, (x, y) in enumerate(zip(a, b)):
            out.extend(json_diff(x, y, f"{path}[{i}]"))
    elif a != b:
        out.append(f"{path}: {a!r} != {b!r}")
    return out


class Runner:
    def __init__(self, args):
        self.args = args
        self.out = Path(args.out).resolve()
        self.out.mkdir(parents=True, exist_ok=True)
        self.work = Path(tempfile.mkdtemp(prefix="egomcp-ui-theme-"))
        self.checks = []
        self.artifacts = {}

    def check(self, name, ok, detail=None):
        ok = bool(ok)
        self.checks.append({"name": name, "ok": ok, "detail": detail})
        print(("PASS  " if ok else "FAIL  ") + name +
              ((" " + json.dumps(detail, ensure_ascii=False)) if detail is not None else ""), flush=True)
        return ok

    def skip(self, name, reason):
        self.checks.append({"name": name, "ok": True, "skipped": True, "detail": {"reason": reason}})
        print("SKIP  %s (%s)" % (name, reason), flush=True)

    def fresh_env(self, tag, reuse_dir=None):
        base = Path(reuse_dir) if reuse_dir else (self.work / tag)
        data = base / "data"
        tmp = base / "tmp"
        data.mkdir(parents=True, exist_ok=True)
        tmp.mkdir(parents=True, exist_ok=True)
        return {
            "EGOMCP_DATA_DIR": str(data),
            "TMPDIR": str(tmp),
            "EGOMCP_DESKTOP_LOCK": str(base / "desktop.lock"),
        }

    def start_fixture(self, fixture, screen, tag, reuse_dir=None, width=1280, height=800):
        env = self.fresh_env(tag, reuse_dir=reuse_dir)
        log = self.out / "logs" / (tag + ".stderr.log")
        log.parent.mkdir(parents=True, exist_ok=True)
        return Driver(self.args.driver, fixture=str(fixture), screen=screen, env_extra=env,
                      log_path=str(log), width=width, height=height), env

    @staticmethod
    def control_bounds_in_layout(layout, control, width, height):
        bounds = (layout.get("control_bounds") or {}).get(control)
        visible = bool(bounds and bounds["x0"] >= 208 and bounds["x1"] <= width - 6
                       and bounds["y0"] >= 66 and bounds["y1"] <= height - 6
                       and bounds["w"] > 0 and bounds["h"] > 0)
        return bounds, visible

    @staticmethod
    def card_bounds_state(layout, control, width, height, margin=6.0):
        """Return (bounds, fully_visible, safe_margin_ok) for a full card."""
        bounds = (layout.get("control_bounds") or {}).get(control)
        if not bounds or bounds.get("w", 0) <= 0 or bounds.get("h", 0) <= 0:
            return bounds, False, False
        sc = layout.get("scroll") or {}
        left = sc.get("left", 208.0)
        right = left + sc.get("width", width - left)
        top = sc.get("top", 66.0)
        bottom = sc.get("bottom", float(height))
        fully_visible = (bounds["x0"] >= left - 0.5 and bounds["x1"] <= right + 0.5
                         and bounds["y0"] >= top - 0.5 and bounds["y1"] <= bottom + 0.5)
        safe = (bounds["x0"] >= left + margin - 0.5
                and bounds["x1"] <= right - margin + 0.5
                and bounds["y0"] >= top + margin - 0.5
                and bounds["y1"] <= bottom - margin + 0.5)
        return bounds, fully_visible, safe

    def visible_control(self, d, control, width, height, check_name):
        """Assert a recorded control is fully inside the visible content area."""
        layout = d.layout()
        bounds, visible = self.control_bounds_in_layout(layout, control, width, height)
        self.check(check_name + ".actual_bounds_visible", visible,
                   {"control": control, "bounds": bounds, "scroll": layout.get("scroll")})
        return (bounds if visible else None), layout

    def click_control(self, d, control, width, height, check_name):
        """Click the center of GPUI's reported painted control bounds."""
        bounds, layout = self.visible_control(d, control, width, height, check_name)
        if bounds is None:
            return None, None
        result = d.click((bounds["x0"] + bounds["x1"]) / 2.0,
                         (bounds["y0"] + bounds["y1"]) / 2.0)
        return result, bounds

    def click_header_control(self, d, control, width, height, check_name):
        layout = d.layout()
        bounds = (layout.get("control_bounds") or {}).get(control)
        visible = bool(bounds and bounds["x0"] >= 208 and bounds["x1"] <= width - 6
                       and bounds["y0"] >= 2 and bounds["y1"] <= 64
                       and bounds["w"] > 0 and bounds["h"] > 0)
        self.check(check_name + ".actual_bounds_visible", visible,
                   {"control": control, "bounds": bounds})
        if not visible:
            return None, bounds
        result = d.click((bounds["x0"] + bounds["x1"]) / 2.0,
                         (bounds["y0"] + bounds["y1"]) / 2.0)
        return result, bounds

    def click_sidebar_control(self, d, control, width, height, check_name):
        layout = d.layout()
        bounds = (layout.get("control_bounds") or {}).get(control)
        visible = bool(bounds and bounds["x0"] >= 8 and bounds["x1"] <= 200
                       and bounds["y0"] >= 0 and bounds["y1"] <= height - 6
                       and bounds["w"] > 0 and bounds["h"] > 0)
        self.check(check_name + ".actual_bounds_visible", visible,
                   {"control": control, "bounds": bounds})
        if not visible:
            return None, bounds
        result = d.click((bounds["x0"] + bounds["x1"]) / 2.0,
                         (bounds["y0"] + bounds["y1"]) / 2.0)
        return result, bounds

    def scroll_workspace_to_control(self, d, control, width=1280, height=800):
        """Scroll the workspace scroll container until a recorded control is
        fully inside the visible content viewport; returns its bounds."""
        for _ in range(36):
            lay = d.layout()
            b = (lay.get("control_bounds") or {}).get(control)
            if b and b["w"] > 0 and b["h"] > 0:
                if b["y0"] >= 66.0 - 0.5 and b["y1"] <= height - 6.0 + 0.5:
                    return b
                d.scroll(width - 80, height - 80,
                         -200 if b["y1"] > height - 6.0 else 200)
            else:
                d.scroll(width - 80, height - 80, -200)
        return (d.layout().get("control_bounds") or {}).get(control)

    def scroll_into_list_view(self, d, control, scroll_key="audit_scroll", pad=6.0):
        """Scroll the list container by the exact delta needed to bring a
        recorded control fully inside its visible viewport (for clipped rows)."""
        for _ in range(3):
            lay = d.layout()
            b = (lay.get("control_bounds") or {}).get(control)
            sc = lay.get(scroll_key) or {}
            if not b or not sc:
                return b
            top = sc.get("top", 0.0)
            bottom = sc.get("bottom", 0.0)
            x = (sc.get("left", 208.0) + sc.get("width", 400.0) / 2.0)
            y = (top + bottom) / 2.0
            if b["y1"] > bottom - pad:
                d.scroll(x, y, -(b["y1"] - (bottom - pad)))
            elif b["y0"] < top + pad:
                d.scroll(x, y, top + pad - b["y0"])
            else:
                return b
        return (d.layout().get("control_bounds") or {}).get(control)

    def assert_request(self, name, request, method, kind, params, origin="User"):
        expected = {"method": method, "kind": kind, "origin": origin, "params": params}
        actual = {k: (request or {}).get(k) for k in expected}
        self.check(name, bool(request) and actual == expected,
                   {"actual": request, "expected": expected})
        return bool(request) and actual == expected

    @staticmethod
    def requests_after(state, seq):
        requests = (state.get("model_meta") or {}).get("requests") or []
        return [request for request in requests if request.get("seq", 0) > seq]

    def check_theme_pixels(self, name, path, mode, width=1280):
        image = load_image(path)
        pixel = image["pixel"]
        token = THEME[mode]
        sidebar = pixel(20, 800) if pixel else None
        background = pixel((width - 100) * 2, 20) if pixel else None
        self.check(name, sidebar is not None and close_rgb(sidebar, rgb_tuple(token["sidebar"]), 8)
                   and background is not None and close_rgb(background, rgb_tuple(token["bg"]), 8),
                   {"sidebar": sidebar, "background": background, "path": str(path)})
        return image

    def run_screenshots(self, fixture):
        expected_dims = None
        pairs = {}
        for screen in SCREENS:
            tag = "shot-" + screen
            d, env = self.start_fixture(fixture, screen, tag)
            try:
                st0 = d.state()
                self.check(f"fixture.{screen}.model", st0.get("workspace") == SCREEN_WORKSPACE[screen]
                           and st0.get("fixture_mode") is True,
                           {"workspace": st0.get("workspace")})
                bi = st0.get("build_info") or {}
                self.check(f"fixture.{screen}.build_info_and_ui_version",
                           bool(bi.get("version")) and bi.get("version") != "unknown"
                           and st0.get("ui_version") == bi.get("version"),
                           {"build_info": bi, "ui_version": st0.get("ui_version")})
                if getattr(self.args, "expect_build_version", ""):
                    self.check(f"fixture.{screen}.expected_build_version",
                               bi.get("version") == self.args.expect_build_version,
                               {"version": bi.get("version"),
                                "expected": self.args.expect_build_version})
                if screen == "approval-dialog":
                    dlg = (st0.get("sessions") or {}).get("dialog") or {}
                    self.check("fixture.approval_dialog.open", dlg.get("approval_id") == "appr_q4_resume"
                               and dlg.get("remaining_seconds") == 98 and dlg.get("can_submit") is True,
                               {"dialog": dlg})
                d.theme("light")
                st_l = d.state()
                self.check(f"shot.{screen}.light_mode", (st_l.get("theme") or {}).get("mode") == "light",
                           st_l.get("theme"))
                p_l = self.out / "screenshots" / (screen + "-light.png")
                p_l.parent.mkdir(parents=True, exist_ok=True)
                r_l = d.shot(str(p_l))
                d.theme("dark")
                st_d = d.state()
                self.check(f"shot.{screen}.dark_mode", (st_d.get("theme") or {}).get("mode") == "dark",
                           st_d.get("theme"))
                p_d = self.out / "screenshots" / (screen + "-dark.png")
                r_d = d.shot(str(p_d))
                diff = json_diff(strip_state(st_l), strip_state(st_d))
                self.check(f"shot.{screen}.paired_state_identical_except_theme", not diff,
                           {"diff": diff[:8]})
                dims_l = r_l.get("dims")
                dims_d = r_d.get("dims")
                self.check(f"shot.{screen}.dims_2560x1600", dims_l == [2560, 1600] and dims_d == [2560, 1600],
                           {"light": dims_l, "dark": dims_d})
                self.check(f"shot.{screen}.files_non_empty",
                           p_l.exists() and p_l.stat().st_size > 20000
                           and p_d.exists() and p_d.stat().st_size > 20000,
                           {"light_bytes": p_l.stat().st_size if p_l.exists() else 0,
                            "dark_bytes": p_d.stat().st_size if p_d.exists() else 0})
                pairs[screen] = {"light": st_l, "dark": st_d}
                im_l = load_image(p_l)
                im_d = load_image(p_d)
                if im_l["pixel"] is None or im_d["pixel"] is None:
                    self.skip(f"shot.{screen}.pixels", "no sips/PIL image decoder available")
                else:
                    for mode, im in (("light", im_l), ("dark", im_d)):
                        tok = THEME[mode]
                        pix = im["pixel"]
                        # Safe sample points (physical pixels = logical * 2).
                        sidebar_pt = pix(20, 800)
                        header_pt = pix(2000, 20)
                        if screen == "approval-dialog":
                            exp_side = blend(rgb_tuple(tok["sidebar"]), tok["overlay_rgb"], tok["overlay_alpha"])
                            exp_bg = blend(rgb_tuple(tok["bg"]), tok["overlay_rgb"], tok["overlay_alpha"])
                        else:
                            exp_side = rgb_tuple(tok["sidebar"])
                            exp_bg = rgb_tuple(tok["bg"])
                        self.check(f"shot.{screen}.{mode}.sidebar_and_bg_colors",
                                   sidebar_pt is not None and close_rgb(sidebar_pt, exp_side, 8)
                                   and header_pt is not None and close_rgb(header_pt, exp_bg, 8),
                                   {"sidebar": sidebar_pt, "expected_sidebar": exp_side,
                                    "header": header_pt, "expected_bg": exp_bg})
                        surf = sample_has_color(im, tok["surface"], tol=6, min_ratio=0.01)
                        self.check(f"shot.{screen}.{mode}.surface_present", bool(surf and surf[0]),
                                   {"ratio": round(surf[1], 3) if surf else None})
                        if screen == "approval-dialog":
                            btn = sample_has_color(im, tok["approval_primary"], tol=8, step=6, min_ratio=0.0005)
                            self.check(f"shot.{screen}.{mode}.approval_primary_present", bool(btn and btn[0]),
                                       {"ratio": round(btn[1], 4) if btn else None})
                        if mode == "dark":
                            white = sample_has_color(im, 0xffffff, tol=2, step=8, min_ratio=0.0)
                            ratio = white[1] if white else None
                            self.check(f"shot.{screen}.dark.no_large_white_legacy_area",
                                       ratio is not None and ratio < 0.005, {"white_ratio": round(ratio, 4) if ratio is not None else None})
                    # Light/dark screenshots must differ.
                    diff_px = 0
                    tot = 0
                    for y in range(40, 1500, 200):
                        for x in range(40, 2500, 200):
                            tot += 1
                            a = im_l["pixel"](x, y)
                            b = im_d["pixel"](x, y)
                            if a is not None and b is not None and not close_rgb(a, b, 6):
                                diff_px += 1
                    self.check(f"shot.{screen}.light_dark_differ", diff_px > tot // 3,
                               {"changed_samples": diff_px, "total": tot})
            finally:
                d.quit()
        self.artifacts["screenshots"] = sorted(str(p.name) for p in (self.out / "screenshots").glob("*.png"))
        self.artifacts["states"] = {k: {"light": strip_state(v["light"]), "dark": strip_state(v["dark"])}
                                    for k, v in pairs.items()}

    def run_stress_matrix(self, fixture_path):
        """Task 8 feedback regressions: 1280x800 and 1100x720 x light/dark with
        long Chinese titles, long URLs and button visibility/click checks."""
        fixture = json.loads(Path(fixture_path).read_text(encoding="utf-8"))
        long_url = fixture["settings"]["url"]
        long_title = fixture["sessions"]["sessions"][0]["title"]
        screens = ["overview", "keys", "settings", "session-detail", "approval-dialog"]
        sizes = [(1280, 800), (1100, 720)]
        decoded_any = False
        for W, H in sizes:
            for screen in screens:
                tag = "stress-%dx%d-%s" % (W, H, screen)
                d, _ = self.start_fixture(fixture_path, screen, tag, width=W, height=H)
                shots = {}
                try:
                    states = {}
                    for mode in ("light", "dark"):
                        d.theme(mode)
                        st = d.state()
                        self.check("stress.%dx%d.%s.%s.workspace" % (W, H, screen, mode),
                                   st.get("workspace") == SCREEN_WORKSPACE[screen],
                                   {"workspace": st.get("workspace")})
                        if screen == "overview":
                            self.check("stress.%dx%d.%s.%s.connection_url_is_full" % (W, H, screen, mode),
                                       st.get("connection_url") == long_url,
                                       {"connection_url": st.get("connection_url")})
                        if screen == "session-detail":
                            self.check("stress.%dx%d.%s.%s.title_is_full_in_model" % (W, H, screen, mode),
                                       (st.get("sessions") or {}).get("detail_title") == long_title,
                                       {"detail_title": (st.get("sessions") or {}).get("detail_title")})
                        p = self.out / "screenshots" / "stress" / ("%dx%d-%s-%s.png" % (W, H, screen, mode))
                        p.parent.mkdir(parents=True, exist_ok=True)
                        r = d.shot(str(p))
                        self.check("stress.%dx%d.%s.%s.dims" % (W, H, screen, mode),
                                   r.get("dims") == [W * 2, H * 2], {"dims": r.get("dims")})
                        shots[mode] = str(p)
                        states[mode] = st
                    diff = json_diff(strip_state(states["light"]), strip_state(states["dark"]))
                    self.check("stress.%dx%d.%s.paired_state_identical_except_theme" % (W, H, screen),
                               not diff, {"diff": diff[:8]})
                    self.artifacts.setdefault("stress_screenshots", []).extend(
                        os.path.basename(x) for x in shots.values())
                    ims = {m: load_image(p) for m, p in shots.items()}
                    scaled = {m: load_scaled_bmp(p, W, H) for m, p in shots.items()}
                    if ims["light"]["pixel"] is None or scaled["light"] is None:
                        self.skip("stress.%dx%d.%s.pixels_and_clicks" % (W, H, screen),
                                  "sips/PIL image decoder unavailable")
                        continue
                    decoded_any = True
                    for mode in ("light", "dark"):
                        tok = THEME[mode]
                        im = ims[mode]
                        pix = im["pixel"]
                        side_pt = pix(20, min(800, (H - 100) * 2))
                        header_pt = pix((W - 100) * 2, 20)
                        if screen == "approval-dialog":
                            exp_side = blend(rgb_tuple(tok["sidebar"]), tok["overlay_rgb"], tok["overlay_alpha"])
                            exp_bg = blend(rgb_tuple(tok["bg"]), tok["overlay_rgb"], tok["overlay_alpha"])
                        else:
                            exp_side = rgb_tuple(tok["sidebar"])
                            exp_bg = rgb_tuple(tok["bg"])
                        self.check("stress.%dx%d.%s.%s.colors" % (W, H, screen, mode),
                                   side_pt is not None and close_rgb(side_pt, exp_side, 8)
                                   and header_pt is not None and close_rgb(header_pt, exp_bg, 8),
                                   {"sidebar": side_pt, "expected_sidebar": exp_side,
                                    "header": header_pt, "expected_bg": exp_bg})
                        if mode == "dark":
                            white = sample_has_color(im, 0xffffff, tol=2, step=8, min_ratio=0.0)
                            self.check("stress.%dx%d.%s.dark.no_large_white" % (W, H, screen),
                                       white is not None and white[1] < 0.005,
                                       {"white_ratio": round(white[1], 4) if white else None})
                    # Light/dark differ.
                    diff_px = 0
                    tot = 0
                    for y in range(20, H * 2 - 20, 160):
                        for x in range(20, W * 2 - 20, 160):
                            tot += 1
                            a = ims["light"]["pixel"](x, y)
                            b = ims["dark"]["pixel"](x, y)
                            if a is not None and b is not None and not close_rgb(a, b, 6):
                                diff_px += 1
                    self.check("stress.%dx%d.%s.light_dark_differ" % (W, H, screen),
                               diff_px > tot // 3, {"changed": diff_px, "total": tot})
                finally:
                    d.quit()

                # Button visibility + click regressions run on a fresh driver
                # per (size, screen, mode) so side effects never disturb the
                # paired-state comparison above.
                if not decoded_any and not shots:
                    continue
                if not shutil.which("sips"):
                    continue
                for mode in ("light", "dark"):
                    operations = ["revoke", "save"] if screen == "keys" else [None]
                    for operation in operations:
                        action_tag = mode if operation is None else mode + "-" + operation
                        dm, _ = self.start_fixture(fixture_path, screen, tag + "-" + action_tag,
                                                   width=W, height=H)
                        try:
                            dm.theme(mode)
                            st0 = dm.state()
                            sc = load_scaled_bmp(shots[mode], W, H)
                            if sc is None:
                                self.check("stress.%dx%d.%s.%s.screenshot_decoder" % (W, H, screen, mode),
                                           False, {"path": shots[mode]})
                                continue
                            self.run_stress_clicks(dm, st0, screen, mode, W, H, sc,
                                                   fixture, operation)
                        finally:
                            dm.quit()

            self.run_appearance_redraw(fixture_path, W, H)
            for mode in ("light", "dark"):
                self.run_shell_chrome_regression(fixture_path, W, H, mode)
            if not shutil.which("sips"):
                self.skip("history_navigation.%dx%d.requires_macos_driver" % (W, H),
                          "macOS offscreen driver and sips are required")
                continue
            for mode in ("light", "dark"):
                self.run_history_navigation(fixture_path, W, H, mode)
                self.run_clean_detail_return(fixture_path, W, H, mode)

    def run_stress_clicks(self, d, st0, screen, mode, W, H, sc, fixture, operation=None):
        tok = THEME[mode]
        seq = st0["model_meta"]["next_request_seq"]
        if screen == "overview":
            prefix = "stress.%dx%d.overview.%s" % (W, H, mode)
            result, _ = self.click_control(d, "ov-pause", W, H, prefix + ".pause")
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            self.assert_request(prefix + ".pause_button_visible_and_clickable", request,
                                "system.pause", "Pause", {"paused": True})
            self.check(prefix + ".pause_request_matches_control", result is not None and bool(request),
                       {"click_result": result, "request": request})
            if request:
                status = json.loads(json.dumps(fixture["status"]))
                status["paused"] = True
                d.respond(request["seq"], status)
                applied = d.state()
                expected_msg = "服务已全局暂停：新调用将被拒绝，在途调用已取消"
                self.check(prefix + ".pause_result_applied",
                           ((applied.get("overview") or {}).get("status") or {}).get("paused") is True
                           and (applied.get("overview") or {}).get("last_result") == expected_msg
                           and applied.get("last_action") == expected_msg
                           and applied.get("last_error") is None,
                           {"status": (applied.get("overview") or {}).get("status"),
                            "last_result": (applied.get("overview") or {}).get("last_result"),
                            "last_action": applied.get("last_action"),
                            "last_error": applied.get("last_error")})
                seq1 = applied["model_meta"]["next_request_seq"]
                result2, _ = self.click_control(d, "ov-pause", W, H, prefix + ".resume")
                st2 = d.state()
                requests2 = self.requests_after(st2, seq1)
                request2 = requests2[0] if len(requests2) == 1 else {}
                self.assert_request(prefix + ".resume_button_clickable", request2,
                                    "system.pause", "Pause", {"paused": False})
                if request2:
                    status2 = json.loads(json.dumps(fixture["status"]))
                    status2["paused"] = False
                    d.respond(request2["seq"], status2)
                    applied2 = d.state()
                    self.check(prefix + ".resume_result_applied",
                               ((applied2.get("overview") or {}).get("status") or {}).get("paused") is False
                               and (applied2.get("overview") or {}).get("last_result") == "服务已恢复运行"
                               and applied2.get("last_action") == "服务已恢复运行"
                               and applied2.get("last_error") is None,
                               {"status": (applied2.get("overview") or {}).get("status"),
                                "last_result": (applied2.get("overview") or {}).get("last_result"),
                                "last_action": applied2.get("last_action"),
                                "last_error": applied2.get("last_error")})
        elif screen == "keys" and operation == "revoke":
            prefix = "stress.%dx%d.keys.%s" % (W, H, mode)
            danger = [c for c in logical_components(sc, tok["danger"], tol=18)
                      if c["w"] >= 40 and c["h"] >= 14 and c["x0"] >= 208
                      and c["x1"] <= W - 6 and c["y0"] >= 70 and c["y1"] <= H - 6]
            self.check(prefix + ".revoke_button_visible", bool(danger),
                       {"components": danger[:3]})
            selected_id = st0["keys"]["selected_id"]
            selected = next(k for k in st0["keys"]["keys"] if k["id"] == selected_id)
            result, _ = self.click_control(d, "key-revoke", W, H, prefix + ".revoke")
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            self.assert_request(prefix + ".revoke_button_clickable", request,
                                "keys.revoke", "KeyRevoke", {"id": selected_id})
            if request:
                key = json.loads(json.dumps(selected))
                key["revoked"] = True
                key["updated_at"] = "2026-12-19T12:00:00Z"
                d.respond(request["seq"], {"key": key})
                applied = d.state()
                actual = next((k for k in applied["keys"]["keys"] if k["id"] == selected_id), {})
                self.check(prefix + ".revoke_result_applied",
                           actual.get("revoked") is True
                           and actual.get("status_label") == "已撤销"
                           and applied["keys"].get("error") is None
                           and applied["keys"].get("last_result")
                           == "已撤销 Key：%s（%s）" % (selected["name"], selected_id),
                           {"key": actual, "last_result": applied["keys"].get("last_result"),
                            "keys_error": applied["keys"].get("error")})
        elif screen == "keys" and operation == "save":
            prefix = "stress.%dx%d.keys.%s" % (W, H, mode)
            self.check(prefix + ".save_case_is_isolated",
                       st0["keys"].get("error") is None
                       and st0["keys"].get("last_result") is None
                       and st0.get("last_action") is None
                       and st0.get("last_error") is None
                       and st0["model_meta"]["next_request_seq"] == 0
                       and not st0["model_meta"].get("requests"),
                       {"keys_error": st0["keys"].get("error"),
                        "keys_last_result": st0["keys"].get("last_result"),
                        "last_action": st0.get("last_action"),
                        "requests": st0["model_meta"].get("requests")})
            prim = [c for c in logical_components(sc, tok["primary"], tol=18)
                    if c["w"] >= 40 and c["h"] >= 14 and c["x0"] >= 208
                    and c["x1"] <= W - 6 and c["y0"] >= 80 and c["y1"] <= H - 6]
            self.check(prefix + ".save_button_visible", bool(prim),
                       {"components": prim[:4]})
            selected_id = st0["keys"]["selected_id"]
            selected = next(k for k in st0["keys"]["keys"] if k["id"] == selected_id)
            expected_profile = fixture["drafts"]["key_edit_profile"].strip()
            expected_domains = [part.strip() for part in
                                fixture["drafts"]["key_edit_domains"].split(",") if part.strip()]
            expected_ack = bool(fixture["drafts"].get("key_edit_advanced_ack"))
            expected_params = {
                "id": selected_id, "profile": expected_profile,
                "advanced": selected["advanced"], "allowed_domains": expected_domains,
                "advanced_ack": expected_ack,
            }
            result, _ = self.click_control(d, "key-save-edit", W, H, prefix + ".save")
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            self.assert_request(prefix + ".save_button_clickable", request,
                                "keys.update", "KeyUpdate", expected_params)
            if request:
                key = json.loads(json.dumps(selected))
                key["profile"] = expected_profile
                key["allowed_domains"] = list(expected_domains)
                key["advanced"] = selected["advanced"]
                key["updated_at"] = "2026-12-19T12:00:01Z"
                d.respond(request["seq"], {"key": key})
                applied = d.state()
                actual = next((k for k in applied["keys"]["keys"] if k["id"] == selected_id), {})
                self.check(prefix + ".save_result_applied",
                           actual.get("allowed_domains") == expected_domains
                           and actual.get("profile") == expected_profile
                           and applied["keys"].get("error") is None
                           and applied["keys"].get("last_result")
                           == "已更新 Key：%s（%s）" % (selected["name"], selected_id)
                           and (applied["keys"].get("edit") or {}).get("key_id") == selected_id,
                           {"allowed_domains": actual.get("allowed_domains"),
                            "profile": actual.get("profile"),
                            "last_result": applied["keys"].get("last_result"),
                            "keys_error": applied["keys"].get("error")})
        elif screen == "settings":
            prefix = "stress.%dx%d.settings.%s" % (W, H, mode)
            url = fixture["settings"]["url"]
            result, _ = self.click_control(d, "settings-copy-url", W, H, prefix + ".copy")
            st = d.state()
            expected_notice = "已复制接入 URL：" + url
            self.check(prefix + ".copy_button_copies_full_url",
                       result is not None and st.get("clipboard_notice") == expected_notice
                       and st["model_meta"]["next_request_seq"] == seq,
                       {"clipboard_notice": st.get("clipboard_notice"),
                        "expected_notice": expected_notice,
                        "seq_before": seq, "seq_after": st["model_meta"]["next_request_seq"]})
        elif screen == "session-detail":
            prefix = "stress.%dx%d.session-detail.%s" % (W, H, mode)
            pill_px = sc["bmp"].count_in_region(
                tok["warning_soft"],
                int(208 / sc["scale_x"]), int(76 / sc["scale_y"]),
                int((W - 22) / sc["scale_x"]), int(176 / sc["scale_y"]), tol=8)
            self.check(prefix + ".status_pill_visible",
                       pill_px >= 20, {"warning_soft_pixels": pill_px})
            result, _ = self.click_control(d, "session-refresh", W, H, prefix + ".refresh")
            st = d.state()
            requests = self.requests_after(st, seq)
            selected_id = st0["sessions"]["selected_session_id"]
            self.check(prefix + ".refresh_button_visible_and_clickable",
                       result is not None and len(requests) == 2,
                       {"requests": requests})
            if len(requests) == 2:
                self.assert_request(prefix + ".refresh_detail_request", requests[0],
                                    "sessions.get", "SessionDetail", {"id": selected_id})
                self.assert_request(prefix + ".refresh_audit_request", requests[1],
                                    "audit.session", "SessionAudit",
                                    {"session_id": selected_id, "limit": 50}, origin="Background")
                session = next(s for s in fixture["sessions"]["sessions"] if s["id"] == selected_id)
                d.respond(requests[0]["seq"], {"session": session})
                d.respond(requests[1]["seq"], {"items": fixture["audit_page"]["items"],
                                                "total": fixture["audit_page"]["total"]})
                applied = d.state()
                self.check(prefix + ".refresh_results_applied",
                           applied["sessions"].get("detail_open") is True
                           and applied["sessions"].get("selected_session_id") == selected_id
                           and len(applied["sessions"].get("audit_rows") or []) == len(fixture["audit_page"]["items"])
                           and applied["sessions"].get("audit_total") == fixture["audit_page"]["total"]
                           and applied["sessions"].get("last_result") == "已加载会话详情"
                           and applied["sessions"].get("error") is None,
                           {"detail_open": applied["sessions"].get("detail_open"),
                            "audit_rows": len(applied["sessions"].get("audit_rows") or []),
                            "audit_total": applied["sessions"].get("audit_total"),
                            "last_result": applied["sessions"].get("last_result"),
                            "sessions_error": applied["sessions"].get("error")})
                self.check(prefix + ".refresh_has_no_global_banner",
                           applied.get("last_action") is None
                           and applied.get("last_error") is None
                           and applied.get("clipboard_notice") is None,
                           {"last_action": applied.get("last_action"),
                            "last_error": applied.get("last_error"),
                            "clipboard_notice": applied.get("clipboard_notice"),
                            "sessions_last_result": applied["sessions"].get("last_result")})
        elif screen == "approval-dialog":
            prefix = "stress.%dx%d.approval-dialog.%s" % (W, H, mode)
            approve = [c for c in logical_components(sc, tok["approval_primary"], tol=18)
                       if c["w"] >= 50 and c["h"] >= 16 and c["x0"] >= 208
                       and c["x1"] <= W - 6 and c["y0"] >= H / 3.0 and c["y1"] <= H - 6]
            self.check(prefix + ".approve_button_visible",
                       bool(approve), {"components": approve[:3]})
            result, _ = self.click_control(d, "approval-approve", W, H, prefix + ".approve")
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            target_id = (st0["sessions"].get("dialog") or {}).get("approval_id")
            self.assert_request(prefix + ".approve_button_clickable", request,
                                "approvals.decide", "ApprovalDecide",
                                {"id": target_id, "decision": "approve"})
            if request:
                approval_id = request["params"]["id"]
                approval = json.loads(json.dumps(next(a for a in st0["sessions"]["approvals"]
                                                    if a["id"] == approval_id)))
                approval["status"] = "approved"
                approval["decided_at"] = "2026-12-19T12:00:02Z"
                session = next(s for s in fixture["sessions"]["sessions"]
                               if s["id"] == approval["session_id"])
                session = json.loads(json.dumps(session))
                session["state"] = "active"
                session["ownership"] = "agent"
                session["fresh_read_required"] = True
                d.respond(request["seq"], {"approval": approval, "session": session})
                applied = d.state()
                applied_approval = next((a for a in applied["sessions"]["approvals"]
                                         if a["id"] == approval_id), {})
                applied_session = next((s for s in applied["sessions"]["sessions"]
                                        if s["id"] == session["id"]), {})
                self.check(prefix + ".approve_result_applied",
                           applied["sessions"].get("dialog") is None
                           and applied["sessions"].get("error") is None
                           and applied_approval.get("status") == "approved"
                           and applied_session.get("state") == "active"
                           and applied_session.get("fresh_read_required") is True
                           and applied["sessions"].get("last_result")
                           == "已授权恢复（approval %s），Agent 需重新 snapshot 后继续" % approval_id,
                           {"dialog": applied["sessions"].get("dialog"),
                            "approval": applied_approval,
                            "session_state": applied_session.get("state"),
                            "fresh_read_required": applied_session.get("fresh_read_required"),
                            "last_result": applied["sessions"].get("last_result"),
                            "sessions_error": applied["sessions"].get("error")})

    def run_history_navigation(self, fixture_path, W, H, mode):
        """History fixed-viewport layout (scheme B at >=760px): only the
        request-record list scrolls; sessions/approvals sit in the right-hand
        panel; open detail, exercise detail scroll/refresh, return to the
        preserved record-list offset and confirm the list scrolls again."""
        fixture = json.loads(Path(fixture_path).read_text(encoding="utf-8"))
        session = fixture["sessions"]["sessions"][0]
        sid = session["id"]
        control = "session-select-" + sid
        card_control = "session-row-" + sid
        audit_items = fixture["audit_page"]["items"]
        audit_total = fixture["audit_page"]["total"]
        prefix = "history_navigation.%dx%d.%s" % (W, H, mode)
        shots_dir = self.out / "screenshots" / "history"
        shots_dir.mkdir(parents=True, exist_ok=True)
        d, _ = self.start_fixture(fixture_path, "history", "history-nav-%dx%d-%s" % (W, H, mode),
                                  width=W, height=H)
        try:
            d.theme(mode)
            initial = d.state()
            self.check(prefix + ".starts_in_history",
                       initial.get("workspace") == "History"
                       and initial["sessions"].get("detail_open") is False,
                       {"workspace": initial.get("workspace"), "sessions": initial["sessions"]})
            self.check(prefix + ".no_global_banner_before_open",
                       initial.get("last_action") is None
                       and initial.get("last_error") is None
                       and initial.get("clipboard_notice") is None,
                       {"last_action": initial.get("last_action"),
                        "last_error": initial.get("last_error"),
                        "clipboard_notice": initial.get("clipboard_notice")})
            seq0 = initial["model_meta"]["next_request_seq"]
            layout0 = d.layout()
            a0 = layout0["audit_scroll"]
            self.check(prefix + ".list_starts_at_top_and_scrollable",
                       abs(a0["y"]) < 0.01 and a0["max_y"] > 0,
                       {"audit_scroll": a0})
            self.check(prefix + ".history_page_does_not_scroll",
                       abs(layout0["scroll"]["y"]) < 0.01,
                       {"scroll": layout0["scroll"]})
            # Scheme B: records panel on the left, sessions panel on the right.
            controls0 = layout0.get("control_bounds") or {}
            audit_bounds = controls0.get("audit-list")
            session_bounds = controls0.get(card_control)
            self.check(prefix + ".scheme_b_records_left_sessions_right",
                       bool(audit_bounds) and bool(session_bounds)
                       and session_bounds["x0"] >= W - 22.0 - 300.0 - 2.0
                       and audit_bounds["x1"] <= session_bounds["x0"] - 8.0 + 0.5,
                       {"audit_row": audit_bounds, "session_row": session_bounds})
            # Wheel over the records list scrolls only that list.
            before = a0
            d.scroll(a0.get("left", 230.0) + a0.get("width", 200.0) / 2.0,
                     (a0.get("top", 0.0) + a0.get("bottom", float(H))) / 2.0,
                     -min(320, before["max_y"]))
            after = d.layout()["audit_scroll"]
            self.check(prefix + ".wheel_scrolls_records_list",
                       after["y"] < 0 and after["y"] <= before["y"],
                       {"before": before, "after": after})
            pre_open_layout = d.layout()
            saved_y = pre_open_layout["audit_scroll"]["y"]
            pre_bounds, pre_visible = self.control_bounds_in_layout(
                pre_open_layout, card_control, W, H)
            pre_header, pre_header_visible = self.control_bounds_in_layout(
                pre_open_layout, control, W, H)
            self.check(prefix + ".card_visible_before_open",
                       pre_visible and pre_header_visible
                       and bool(pre_bounds) and bool(pre_header)
                       and pre_bounds["h"] >= pre_header["h"] + 6.0,
                       {"card_bounds": pre_bounds, "header_bounds": pre_header})
            list_shot = shots_dir / ("%dx%d-%s-list-scrolled.png" % (W, H, mode))
            d.shot(str(list_shot))
            self.artifacts.setdefault("history_navigation_screenshots", []).append(list_shot.name)
            result, _ = self.click_control(d, control, W, H, prefix + ".open_detail")
            opened = d.state()
            open_requests = self.requests_after(opened, seq0)
            self.check(prefix + ".session_detail_opened",
                       result is not None and opened["sessions"].get("detail_open") is True
                       and opened["sessions"].get("selected_session_id") == sid
                       and len(open_requests) == 2,
                       {"selected": opened["sessions"].get("selected_session_id"),
                        "requests": open_requests})
            if len(open_requests) == 2:
                self.assert_request(prefix + ".open_detail_request", open_requests[0],
                                    "sessions.get", "SessionDetail", {"id": sid})
                self.assert_request(prefix + ".open_audit_request", open_requests[1],
                                    "audit.session", "SessionAudit",
                                    {"session_id": sid, "limit": 50}, origin="Background")
                d.respond(open_requests[0]["seq"], {"session": session})
                d.respond(open_requests[1]["seq"], {"items": audit_items, "total": audit_total})
            opened_state = d.state()
            self.check(prefix + ".open_results_applied",
                       opened_state["sessions"].get("detail_open") is True
                       and opened_state["sessions"].get("selected_session_id") == sid
                       and len(opened_state["sessions"].get("audit_rows") or []) == len(audit_items)
                       and opened_state["sessions"].get("audit_total") == audit_total
                       and opened_state["sessions"].get("last_result") == "已加载会话详情"
                       and opened_state["sessions"].get("error") is None,
                       {"audit_rows": len(opened_state["sessions"].get("audit_rows") or []),
                        "audit_total": opened_state["sessions"].get("audit_total"),
                        "last_result": opened_state["sessions"].get("last_result"),
                        "sessions_error": opened_state["sessions"].get("error")})
            self.check(prefix + ".detail_load_has_no_global_banner",
                       opened_state.get("last_action") is None
                       and opened_state.get("last_error") is None
                       and opened_state.get("clipboard_notice") is None,
                       {"last_action": opened_state.get("last_action"),
                        "last_error": opened_state.get("last_error"),
                        "clipboard_notice": opened_state.get("clipboard_notice"),
                        "sessions_last_result": opened_state["sessions"].get("last_result")})
            layout_top = d.layout()
            self.check(prefix + ".detail_scroll_reset_to_top",
                       abs(layout_top["detail_scroll"]["y"]) < 0.01
                       and layout_top["detail_scroll"]["max_y"] > 0
                       and abs(layout_top["scroll"]["max_y"]) < 0.5,
                       {"saved_list_y": saved_y,
                        "detail_scroll": layout_top["detail_scroll"],
                        "page_scroll": layout_top["scroll"]})
            cb_detail = layout_top.get("control_bounds") or {}
            header_b = cb_detail.get("session-detail-header")
            action_b = cb_detail.get("session-action-bar")
            tabs_b = cb_detail.get("session-tabs")
            right_b = cb_detail.get("session-right-panel")
            info_b = cb_detail.get("session-info-card")
            preview_b = cb_detail.get("session-preview-card")
            self.check(prefix + ".detail_redesign_fixed_sections",
                       bool(header_b) and abs(header_b["h"] - 56.0) <= 2.0
                       and bool(action_b) and abs(action_b["h"] - 44.0) <= 2.0
                       and bool(tabs_b) and abs(tabs_b["h"] - 44.0) <= 2.0
                       and bool(right_b) and bool(info_b) and bool(preview_b)
                       and right_b["x1"] <= W - 6.0 + 0.5
                       and preview_b["y1"] <= H - 6.0 + 0.5,
                       {"header": header_b, "action_bar": action_b,
                        "tabs": tabs_b, "right": right_b,
                        "info": info_b, "preview": preview_b})
            top_shot = shots_dir / ("%dx%d-%s-detail-top.png" % (W, H, mode))
            d.shot(str(top_shot))
            self.artifacts.setdefault("history_navigation_screenshots", []).append(top_shot.name)
            self.visible_control(d, "session-back", W, H, prefix + ".back_visible_at_top")
            self.visible_control(d, "session-refresh", W, H, prefix + ".refresh_visible_at_top")
            seq_tab = opened_state["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-tab-audit", W, H, prefix + ".tab_audit")
            tab_state = d.state()
            self.check(prefix + ".body_tab_switch_usable",
                       result is not None and tab_state["sessions"].get("detail_tab") == "audit"
                       and tab_state["model_meta"]["next_request_seq"] == seq_tab,
                       {"detail_tab": tab_state["sessions"].get("detail_tab"),
                        "seq_before": seq_tab,
                        "seq_after": tab_state["model_meta"]["next_request_seq"]})
            seq_body = d.state()["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-cancel", W, H, prefix + ".body_action")
            body_state = d.state()
            body_requests = self.requests_after(body_state, seq_body)
            body_request = body_requests[0] if len(body_requests) == 1 else {}
            self.assert_request(prefix + ".body_cancel_request", body_request,
                                "sessions.cancel", "SessionCancel", {"id": sid})
            self.check(prefix + ".body_action_clicked", result is not None and bool(body_request),
                       {"click_result": result, "request": body_request})
            if body_request:
                d.respond(body_request["seq"], {"session_id": sid, "canceled": 2})
                applied_body = d.state()
                self.check(prefix + ".body_action_result_applied",
                           applied_body["sessions"].get("error") is None
                           and applied_body["sessions"].get("last_result")
                           == "已取消会话 %s 的在途调用（2 个）" % sid,
                           {"last_result": applied_body["sessions"].get("last_result"),
                            "sessions_error": applied_body["sessions"].get("error")})
            right_before = (d.layout().get("control_bounds") or {}).get("session-right-panel")
            page_scroll_before = d.layout()["scroll"]["max_y"]
            detail_moves = []
            for _ in range(4):
                before = d.layout()["detail_scroll"]
                if before["y"] <= -before["max_y"] + 0.5:
                    break
                d.scroll(before.get("left", 230.0) + before.get("width", 200.0) / 2.0,
                         (before.get("top", 0.0) + before.get("bottom", float(H))) / 2.0,
                         -min(240, before["max_y"] + before["y"]))
                after = d.layout()["detail_scroll"]
                detail_moves.append({"before": before, "after": after})
                if after["y"] >= before["y"]:
                    break
            self.check(prefix + ".detail_wheel_scrolls_body",
                       bool(detail_moves) and detail_moves[-1]["after"]["y"] < 0
                       and all(m["after"]["y"] <= m["before"]["y"] for m in detail_moves),
                       {"movements": detail_moves})
            scrolled_layout = d.layout()
            right_after = (scrolled_layout.get("control_bounds") or {}).get("session-right-panel")
            self.check(prefix + ".detail_scroll_keeps_page_and_right_fixed",
                       abs(scrolled_layout["scroll"]["y"]) < 0.01
                       and abs(scrolled_layout["scroll"]["max_y"] - page_scroll_before) < 0.5
                       and bool(right_after) and right_before == right_after,
                       {"page_scroll": scrolled_layout["scroll"],
                        "right_before": right_before, "right_after": right_after})
            body_shot = shots_dir / ("%dx%d-%s-detail-body.png" % (W, H, mode))
            d.shot(str(body_shot))
            self.artifacts.setdefault("history_navigation_screenshots", []).append(body_shot.name)
            for _ in range(16):
                layout = d.layout()
                ds = layout["detail_scroll"]
                if ds["y"] >= -0.01:
                    break
                d.scroll(ds.get("left", 230.0) + ds.get("width", 200.0) / 2.0,
                         (ds.get("top", 0.0) + ds.get("bottom", float(H))) / 2.0,
                         340)
            layout_back_top = d.layout()
            self.check(prefix + ".detail_scroll_back_to_top",
                       abs(layout_back_top["detail_scroll"]["y"]) < 0.01,
                       {"detail_scroll": layout_back_top["detail_scroll"]})
            seq1 = d.state()["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-refresh", W, H, prefix + ".refresh_detail")
            refreshed = d.state()
            refresh_requests = self.requests_after(refreshed, seq1)
            self.check(prefix + ".refresh_sent_two_requests",
                       result is not None and len(refresh_requests) == 2,
                       {"requests": refresh_requests})
            if len(refresh_requests) == 2:
                self.assert_request(prefix + ".refresh_detail_request", refresh_requests[0],
                                    "sessions.get", "SessionDetail", {"id": sid})
                self.assert_request(prefix + ".refresh_audit_request", refresh_requests[1],
                                    "audit.session", "SessionAudit",
                                    {"session_id": sid, "limit": 50}, origin="Background")
                d.respond(refresh_requests[0]["seq"], {"session": session})
                d.respond(refresh_requests[1]["seq"], {"items": audit_items,
                                                        "total": audit_total})
            applied = d.state()
            cancel_msg = "已取消会话 %s 的在途调用（2 个）" % sid
            self.check(prefix + ".refresh_keeps_detail_and_loads_audit",
                       applied["sessions"].get("detail_open") is True
                       and applied["sessions"].get("selected_session_id") == sid
                       and len(applied["sessions"].get("audit_rows") or []) == len(audit_items)
                       and applied["sessions"].get("audit_total") == audit_total
                       and applied["sessions"].get("last_result") == "已加载会话详情"
                       and applied["sessions"].get("error") is None,
                       {"detail_open": applied["sessions"].get("detail_open"),
                        "audit_rows": len(applied["sessions"].get("audit_rows") or []),
                        "audit_total": applied["sessions"].get("audit_total"),
                        "last_result": applied["sessions"].get("last_result"),
                        "sessions_error": applied["sessions"].get("error")})
            self.check(prefix + ".refresh_does_not_overwrite_global_feedback",
                       applied.get("last_action") == cancel_msg
                       and applied.get("last_error") is None
                       and applied["sessions"].get("last_result") == "已加载会话详情",
                       {"last_action": applied.get("last_action"),
                        "last_error": applied.get("last_error"),
                        "sessions_last_result": applied["sessions"].get("last_result")})
            path = shots_dir / ("%dx%d-%s-detail-refreshed.png" % (W, H, mode))
            shot = d.shot(str(path))
            self.check(prefix + ".screenshot_dims", shot.get("dims") == [W * 2, H * 2], shot)
            self.check_theme_pixels(prefix + ".theme_redrawn", path, mode, W)
            self.artifacts.setdefault("history_navigation_screenshots", []).append(path.name)
            seq_before_back = applied["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-back", W, H, prefix + ".back_to_list")
            returned = d.state()
            returned_layout = d.layout()
            self.check(prefix + ".back_returns_to_list_without_ipc",
                       result is not None and returned["sessions"].get("detail_open") is False
                       and returned["workspace"] == "History"
                       and returned["model_meta"]["next_request_seq"] == seq_before_back,
                       {"detail_open": returned["sessions"].get("detail_open"),
                        "workspace": returned["workspace"],
                        "seq_before": seq_before_back,
                        "seq_after": returned["model_meta"]["next_request_seq"]})
            ret_audit = returned_layout["audit_scroll"]
            self.check(prefix + ".return_restores_list_position",
                       abs(ret_audit["y"] - saved_y) <= 0.75
                       and ret_audit["max_y"] > 0,
                       {"saved_y": saved_y, "returned_audit_scroll": ret_audit})
            row_bounds, row_visible = self.control_bounds_in_layout(
                returned_layout, control, W, H)
            self.check(prefix + ".returned_row_visible",
                       row_visible and bool(row_bounds)
                       and row_bounds["x0"] >= 214.0 and row_bounds["x1"] <= W - 12.0
                       and row_bounds["y0"] >= 66.0 + 6.0 - 0.5
                       and row_bounds["y1"] <= H - 6.0 + 0.5,
                       {"control": control, "bounds": row_bounds})
            card_bounds, card_visible = self.control_bounds_in_layout(
                returned_layout, card_control, W, H)
            self.check(prefix + ".returned_card_visible",
                       card_visible and bool(card_bounds) and bool(row_bounds)
                       and card_bounds["h"] >= row_bounds["h"] + 6.0,
                       {"card_control": card_control, "card_bounds": card_bounds,
                        "header_bounds": row_bounds})
            returned_shot = shots_dir / ("%dx%d-%s-list-returned.png" % (W, H, mode))
            d.shot(str(returned_shot))
            self.artifacts.setdefault("history_navigation_screenshots", []).append(returned_shot.name)
            ret_sc = returned_layout["audit_scroll"]
            y_returned = ret_sc["y"]
            d.scroll(ret_sc.get("left", 230.0) + ret_sc.get("width", 200.0) / 2.0,
                     (ret_sc.get("top", 0.0) + ret_sc.get("bottom", float(H))) / 2.0,
                     180 if y_returned < -10 else -180)
            after_return = d.layout()["audit_scroll"]
            self.check(prefix + ".list_scrolls_again_after_return",
                       after_return["y"] != y_returned
                       and (after_return["y"] > y_returned if y_returned < -10
                            else after_return["y"] < y_returned),
                       {"before": y_returned, "after": after_return["y"],
                        "max_y": after_return["max_y"]})
        finally:
            d.quit()

    def run_clean_detail_return(self, fixture_path, W, H, mode):
        """Enter detail with no global banner present, verify detail load does
        not add a duplicate green banner, then return to the preserved
        record-list offset and keep the session row fully visible."""
        fixture = json.loads(Path(fixture_path).read_text(encoding="utf-8"))
        session = fixture["sessions"]["sessions"][0]
        sid = session["id"]
        control = "session-select-" + sid
        card_control = "session-row-" + sid
        audit_items = fixture["audit_page"]["items"]
        audit_total = fixture["audit_page"]["total"]
        prefix = "history_clean.%dx%d.%s" % (W, H, mode)
        shots_dir = self.out / "screenshots" / "history"
        shots_dir.mkdir(parents=True, exist_ok=True)
        d, _ = self.start_fixture(fixture_path, "history",
                                  "history-clean-%dx%d-%s" % (W, H, mode),
                                  width=W, height=H)
        try:
            d.theme(mode)
            initial = d.state()
            self.check(prefix + ".starts_without_global_banner",
                       initial.get("workspace") == "History"
                       and initial["sessions"].get("detail_open") is False
                       and initial.get("last_action") is None
                       and initial.get("last_error") is None
                       and initial.get("clipboard_notice") is None,
                       {"workspace": initial.get("workspace"),
                        "last_action": initial.get("last_action"),
                        "last_error": initial.get("last_error"),
                        "clipboard_notice": initial.get("clipboard_notice")})
            layout0 = d.layout()
            self.check(prefix + ".list_scrollable_at_top",
                       abs(layout0["audit_scroll"]["y"]) < 0.01
                       and layout0["audit_scroll"]["max_y"] > 0,
                       {"audit_scroll": layout0["audit_scroll"]})
            a0 = layout0["audit_scroll"]
            d.scroll(a0.get("left", 230.0) + a0.get("width", 200.0) / 2.0,
                     (a0.get("top", 0.0) + a0.get("bottom", float(H))) / 2.0,
                     -min(160, a0["max_y"]))
            pre_layout = d.layout()
            pre_scroll = pre_layout["audit_scroll"]
            pre_bounds, pre_visible = self.control_bounds_in_layout(pre_layout, card_control, W, H)
            pre_header, pre_header_visible = self.control_bounds_in_layout(pre_layout, control, W, H)
            self.check(prefix + ".row_visible_before_open",
                       pre_visible and pre_header_visible and bool(pre_bounds)
                       and bool(pre_header) and pre_bounds["h"] >= pre_header["h"] + 6.0,
                       {"card_bounds": pre_bounds, "header_bounds": pre_header,
                        "audit_scroll": pre_scroll})
            saved_y = pre_scroll["y"]
            seq0 = initial["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, control, W, H, prefix + ".open_detail")
            opened = d.state()
            open_requests = self.requests_after(opened, seq0)
            self.check(prefix + ".detail_opened",
                       result is not None and opened["sessions"].get("detail_open") is True
                       and opened["sessions"].get("selected_session_id") == sid
                       and len(open_requests) == 2,
                       {"selected": opened["sessions"].get("selected_session_id"),
                        "requests": open_requests})
            if len(open_requests) == 2:
                self.assert_request(prefix + ".open_detail_request", open_requests[0],
                                    "sessions.get", "SessionDetail", {"id": sid})
                self.assert_request(prefix + ".open_audit_request", open_requests[1],
                                    "audit.session", "SessionAudit",
                                    {"session_id": sid, "limit": 50}, origin="Background")
                d.respond(open_requests[0]["seq"], {"session": session})
                d.respond(open_requests[1]["seq"], {"items": audit_items, "total": audit_total})
            opened_state = d.state()
            layout_top = d.layout()
            self.check(prefix + ".detail_load_keeps_inline_result_only",
                       opened_state["sessions"].get("detail_open") is True
                       and opened_state["sessions"].get("last_result") == "已加载会话详情"
                       and opened_state.get("last_action") is None
                       and opened_state.get("last_error") is None
                       and opened_state.get("clipboard_notice") is None,
                       {"last_result": opened_state["sessions"].get("last_result"),
                        "last_action": opened_state.get("last_action"),
                        "last_error": opened_state.get("last_error"),
                        "clipboard_notice": opened_state.get("clipboard_notice")})
            self.check(prefix + ".detail_load_adds_no_global_banner",
                       abs(layout_top["scroll"]["y"]) < 0.01
                       and abs(layout_top["scroll"]["max_y"]) < 0.5
                       and abs(layout_top["detail_scroll"]["y"]) < 0.01
                       and layout_top["detail_scroll"]["max_y"] > 0,
                       {"page_scroll": layout_top["scroll"],
                        "detail_scroll": layout_top["detail_scroll"]})
            top_shot = shots_dir / ("%dx%d-%s-clean-detail-top.png" % (W, H, mode))
            d.shot(str(top_shot))
            self.artifacts.setdefault("history_navigation_screenshots", []).append(top_shot.name)
            seq_before_back = opened_state["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-back", W, H, prefix + ".back_to_list")
            returned = d.state()
            returned_layout = d.layout()
            ret_audit = returned_layout["audit_scroll"]
            self.check(prefix + ".back_returns_without_ipc_or_banner",
                       result is not None and returned["sessions"].get("detail_open") is False
                       and returned["workspace"] == "History"
                       and returned["model_meta"]["next_request_seq"] == seq_before_back
                       and returned.get("last_action") is None
                       and returned.get("last_error") is None
                       and returned.get("clipboard_notice") is None,
                       {"detail_open": returned["sessions"].get("detail_open"),
                        "workspace": returned["workspace"],
                        "seq_before": seq_before_back,
                        "seq_after": returned["model_meta"]["next_request_seq"],
                        "last_action": returned.get("last_action"),
                        "last_error": returned.get("last_error")})
            self.check(prefix + ".return_restores_exact_offset",
                       abs(ret_audit["y"] - saved_y) <= 0.75
                       and ret_audit["max_y"] > 0,
                       {"saved_y": saved_y, "returned_audit_scroll": ret_audit})
            row_bounds, row_visible = self.control_bounds_in_layout(returned_layout, control, W, H)
            self.check(prefix + ".returned_row_visible_safe_margin",
                       row_visible and bool(row_bounds)
                       and row_bounds["x0"] >= 214.0
                       and row_bounds["x1"] <= W - 12.0
                       and row_bounds["y0"] >= 66.0 + 6.0 - 0.5
                       and row_bounds["y1"] <= H - 6.0 + 0.5,
                       {"bounds": row_bounds})
            card_bounds, card_visible = self.control_bounds_in_layout(
                returned_layout, card_control, W, H)
            self.check(prefix + ".returned_card_visible_safe_margin",
                       card_visible and bool(card_bounds)
                       and bool(row_bounds) and card_bounds["h"] >= row_bounds["h"] + 6.0,
                       {"card_control": card_control, "card_bounds": card_bounds,
                        "header_bounds": row_bounds})
            returned_shot = shots_dir / ("%dx%d-%s-clean-list-returned.png" % (W, H, mode))
            d.shot(str(returned_shot))
            self.artifacts.setdefault("history_navigation_screenshots", []).append(returned_shot.name)
        finally:
            d.quit()

    def run_shell_chrome_regression(self, fixture_path, W, H, mode):
        """macOS scheme A: transparent titlebar hot zones, actual nav/header
        button clicks not swallowed by drag regions, and geometry at W x H."""
        fixture = json.loads(Path(fixture_path).read_text(encoding="utf-8"))
        url = fixture["settings"]["url"]
        prefix = "shell_chrome.%dx%d.%s" % (W, H, mode)
        d, _ = self.start_fixture(fixture_path, "overview",
                                  "shell-chrome-%dx%d-%s" % (W, H, mode),
                                  width=W, height=H)
        try:
            d.theme(mode)
            s0 = d.state()
            seq0 = s0["model_meta"]["next_request_seq"]
            layout = d.layout()
            controls = layout.get("control_bounds") or {}
            sb = controls.get("drag-sidebar")
            hd = controls.get("drag-header")
            self.check(prefix + ".drag_sidebar_bounds",
                       bool(sb) and sb["x0"] >= 76.0 and sb["x1"] <= 200.0
                       and sb["y0"] >= 2.0 and sb["y1"] <= 34.0
                       and sb["w"] >= 80.0 and sb["h"] >= 20.0,
                       {"bounds": sb})
            self.check(prefix + ".drag_header_bounds",
                       bool(hd) and hd["x0"] >= 240.0 and hd["x1"] <= W - 30.0
                       and hd["y0"] >= 4.0 and hd["y1"] <= 62.0
                       and hd["w"] >= 100.0 and hd["h"] >= 24.0,
                       {"bounds": hd})

            def overlaps(a, b):
                return not (a["x1"] <= b["x0"] or b["x1"] <= a["x0"]
                            or a["y1"] <= b["y0"] or b["y1"] <= a["y0"])

            # PPY-54: the overview page header no longer carries manual
            # "复制 URL" / "全部刷新" buttons; only the bell stays on the right.
            bell = controls.get("notifications-bell")
            self.check(prefix + ".header_manual_buttons_removed",
                       controls.get("hdr-copy-url") is None
                       and controls.get("hdr-refresh") is None
                       and bool(bell),
                       {"hdr_copy_url": controls.get("hdr-copy-url"),
                        "hdr_refresh": controls.get("hdr-refresh"),
                        "bell": bell})
            # Drag hot zones must not overlap header action buttons or sidebar nav rows.
            hdr_actions = [b for b in (bell,) if b]
            self.check(prefix + ".drag_header_clear_of_actions",
                       bool(hd) and len(hdr_actions) == 1
                       and all(hd["x1"] <= b["x0"] - 8.0 + 0.5 for b in hdr_actions),
                       {"drag_header": hd, "actions": hdr_actions})
            nav_bounds = [controls.get("nav-" + k) for k in
                          ("overview", "keys", "settings", "history") if controls.get("nav-" + k)]
            self.check(prefix + ".sidebar_nav_visible_and_clear_of_drag",
                       len(nav_bounds) == 4
                       and all(b["x0"] >= 8.0 and b["x1"] <= 200.0
                               and b["y0"] >= 0.0 and b["y1"] <= H - 6.0
                               and (not sb or not overlaps(sb, b)) for b in nav_bounds),
                       {"drag_sidebar": sb, "nav": nav_bounds})
            if sb and hd:
                self.check(prefix + ".drag_regions_disjoint", not overlaps(sb, hd),
                           {"sidebar": sb, "header": hd})
                sb_cx = (sb["x0"] + sb["x1"]) / 2.0
                sb_cy = (sb["y0"] + sb["y1"]) / 2.0
                hd_cx = (hd["x0"] + hd["x1"]) / 2.0
                hd_cy = (hd["y0"] + hd["y1"]) / 2.0
                d.draghit(sb_cx, sb_cy, 1)
                st = d.state()
                ev = st.get("drag_events") or []
                self.check(prefix + ".drag_sidebar_records_move",
                           len(ev) == 1 and ev[-1].get("region") == "drag-sidebar"
                           and ev[-1].get("click_count") == 1
                           and ev[-1].get("action") == "start_window_move"
                           and st["model_meta"]["next_request_seq"] == seq0,
                           {"events": ev})
                d.draghit(hd_cx, hd_cy, 2)
                st = d.state()
                ev = st.get("drag_events") or []
                self.check(prefix + ".drag_header_records_double_click",
                           len(ev) == 2 and ev[-1].get("region") == "drag-header"
                           and ev[-1].get("click_count") == 2
                           and ev[-1].get("action") == "titlebar_double_click"
                           and st["model_meta"]["next_request_seq"] == seq0,
                           {"events": ev})

            # Overview header action: the bell opens the notification drawer
            # (no IPC, not swallowed by the drag header). The address copy icon
            # lives in the MCP card and is covered by run_overview_icon_actions.
            drag_count = len(d.state().get("drag_events") or [])
            result, _ = self.click_header_control(d, "notifications-bell", W, H,
                                                  prefix + ".hdr_bell")
            st = d.state()
            self.check(prefix + ".hdr_bell_click_works",
                       result is not None
                       and (st.get("theme") or {}).get("notifications_open") is True
                       and st["model_meta"]["next_request_seq"] == seq0
                       and len(st.get("drag_events") or []) == drag_count,
                       {"notifications_open": (st.get("theme") or {}).get("notifications_open"),
                        "seq": st["model_meta"]["next_request_seq"],
                        "drag_events": st.get("drag_events")})
            self.click_recorded(d, "notifications-close", prefix + ".hdr_bell_close")
            st = d.state()
            self.check(prefix + ".hdr_bell_drawer_closes",
                       (st.get("theme") or {}).get("notifications_open") is False,
                       {"theme": st.get("theme")})

            # Sidebar navigation click must not be swallowed by drag hot zones.
            result, _ = self.click_sidebar_control(d, "nav-keys", W, H, prefix + ".nav_keys")
            st = d.state()
            self.check(prefix + ".sidebar_nav_click_works",
                       result is not None and st.get("workspace") == "Keys"
                       and len(st.get("drag_events") or []) == drag_count,
                       {"workspace": st.get("workspace"), "result": result})
            controls_k = d.layout().get("control_bounds") or {}
            hd_k = controls_k.get("drag-header")
            keys_actions = [controls_k.get(k) for k in ("keys-refresh", "keys-toggle-wizard")
                            if controls_k.get(k)]
            self.check(prefix + ".keys_drag_header_clear_of_actions",
                       bool(hd_k) and len(keys_actions) == 2
                       and all(hd_k["x1"] <= b["x0"] - 8.0 + 0.5 for b in keys_actions),
                       {"drag_header": hd_k, "actions": keys_actions})
            seq_before = st["model_meta"]["next_request_seq"]
            result, _ = self.click_header_control(d, "keys-toggle-wizard", W, H,
                                                  prefix + ".keys_toggle_wizard")
            st = d.state()
            self.check(prefix + ".keys_toggle_wizard_click_works",
                       result is not None and st["keys"].get("show_wizard") is True
                       and st["model_meta"]["next_request_seq"] == seq_before
                       and len(st.get("drag_events") or []) == drag_count,
                       {"show_wizard": st["keys"].get("show_wizard"),
                        "seq": st["model_meta"]["next_request_seq"]})
            seq_before = st["model_meta"]["next_request_seq"]
            result, _ = self.click_header_control(d, "keys-refresh", W, H,
                                                  prefix + ".keys_refresh")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            self.check(prefix + ".keys_refresh_click_works",
                       result is not None and any(r.get("kind") == "KeysList" for r in reqs)
                       and len(st.get("drag_events") or []) == drag_count,
                       {"requests": [r.get("kind") for r in reqs[:5]]})

            # Settings header actions.
            result, _ = self.click_sidebar_control(d, "nav-settings", W, H, prefix + ".nav_settings")
            st = d.state()
            self.check(prefix + ".nav_settings_click_works",
                       result is not None and st.get("workspace") == "Settings"
                       and len(st.get("drag_events") or []) == drag_count,
                       {"workspace": st.get("workspace")})
            controls_s = d.layout().get("control_bounds") or {}
            hd_s = controls_s.get("drag-header")
            settings_actions = [controls_s.get(k) for k in ("settings-refresh", "settings-save")
                                if controls_s.get(k)]
            self.check(prefix + ".settings_drag_header_clear_of_actions",
                       bool(hd_s) and len(settings_actions) == 2
                       and all(hd_s["x1"] <= b["x0"] - 8.0 + 0.5 for b in settings_actions),
                       {"drag_header": hd_s, "actions": settings_actions})
            seq_before = st["model_meta"]["next_request_seq"]
            result, _ = self.click_header_control(d, "settings-refresh", W, H,
                                                  prefix + ".settings_refresh")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            self.check(prefix + ".settings_refresh_click_works",
                       result is not None and any(r.get("kind") == "SettingsGet" for r in reqs)
                       and len(st.get("drag_events") or []) == drag_count,
                       {"requests": [r.get("kind") for r in reqs[:5]]})
            seq_before = st["model_meta"]["next_request_seq"]
            result, _ = self.click_header_control(d, "settings-save", W, H,
                                                  prefix + ".settings_save")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            self.check(prefix + ".settings_save_click_works",
                       result is not None and any(r.get("kind") == "SettingsUpdate" for r in reqs)
                       and len(st.get("drag_events") or []) == drag_count,
                       {"requests": [r.get("kind") for r in reqs[:5]]})

            # History header action + nav click + no drag swallowing.
            result, _ = self.click_sidebar_control(d, "nav-history", W, H, prefix + ".nav_history")
            st = d.state()
            self.check(prefix + ".nav_history_click_works",
                       result is not None and st.get("workspace") == "History"
                       and len(st.get("drag_events") or []) == drag_count,
                       {"workspace": st.get("workspace")})
            controls_h = d.layout().get("control_bounds") or {}
            hd_h = controls_h.get("drag-header")
            bell_h = controls_h.get("notifications-bell")
            # History header no longer has a manual refresh button; the page
            # auto-refreshes on entry and on the status poll cadence.
            self.check(prefix + ".history_manual_refresh_buttons_removed",
                       bool(hd_h) and bool(bell_h)
                       and hd_h["x1"] <= bell_h["x0"] - 8.0 + 0.5
                       and "sessions-refresh" not in controls_h
                       and "audit-refresh" not in controls_h
                       and "audit-stats-refresh" not in controls_h,
                       {"drag_header": hd_h, "bell": bell_h,
                        "sessions_refresh": controls_h.get("sessions-refresh"),
                        "audit_refresh": controls_h.get("audit-refresh"),
                        "audit_stats_refresh": controls_h.get("audit-stats-refresh")})
        finally:
            d.quit()

    def run_appearance_redraw(self, fixture, W, H):
        """Fixture-level appearance simulation regression at 1280x800 and
        1100x720: simulate-appearance must run the window appearance observer
        callback (count), notify and repaint; forced themes ignore system
        appearance; switching back to System applies the simulated value
        immediately; subsequent changes follow it."""
        prefix = "appearance.%dx%d" % (W, H)
        shots_dir = self.out / "screenshots" / "appearance"
        shots_dir.mkdir(parents=True, exist_ok=True)
        has_decoder = bool(shutil.which("sips"))
        d, _ = self.start_fixture(fixture, "overview", "appearance-%dx%d" % (W, H),
                                  width=W, height=H)
        shots = {}
        try:
            s0 = d.state()
            th0 = s0.get("theme") or {}
            self.check(prefix + ".observer_registered",
                       th0.get("appearance_observer_registered") is True
                       and th0.get("appearance_notifications", 0) >= 1
                       and th0.get("render_count", 0) >= 1,
                       th0)
            self.check(prefix + ".starts_system_light",
                       th0.get("preference") == "system" and th0.get("mode") == "light"
                       and th0.get("system_mode") == "light",
                       th0)
            d.theme("light")
            s1 = d.state()
            th1 = s1.get("theme") or {}
            self.check(prefix + ".forced_light_mode",
                       th1.get("preference") == "light" and th1.get("mode") == "light"
                       and th1.get("system_mode") == "light",
                       th1)
            p_forced_light = shots_dir / ("%dx%d-forced-light.png" % (W, H))
            d.shot(str(p_forced_light))
            shots["forced_light"] = p_forced_light
            if has_decoder:
                self.check_theme_pixels(prefix + ".forced_light_pixels", p_forced_light, "light", W)
            else:
                self.skip(prefix + ".forced_light_pixels", "sips/PIL image decoder unavailable")
            n1 = th1.get("appearance_notifications", 0)
            r1 = th1.get("render_count", 0)
            d.simulate("dark")
            s2 = d.state()
            th2 = s2.get("theme") or {}
            self.check(prefix + ".forced_light_ignores_simulated_dark",
                       th2.get("preference") == "light" and th2.get("mode") == "light"
                       and th2.get("system_mode") == "dark",
                       th2)
            self.check(prefix + ".simulated_dark_runs_observer_and_redraw",
                       th2.get("appearance_notifications") == n1 + 1
                       and th2.get("appearance_observer_registered") is True
                       and th2.get("render_count", 0) > r1,
                       {"before": th1, "after": th2})
            p_after_dark = shots_dir / ("%dx%d-forced-light-after-sim-dark.png" % (W, H))
            d.shot(str(p_after_dark))
            shots["forced_light_after_dark"] = p_after_dark
            if has_decoder:
                self.check_theme_pixels(prefix + ".forced_light_stays_light", p_after_dark, "light", W)
            else:
                self.skip(prefix + ".forced_light_stays_light", "sips/PIL image decoder unavailable")
            n2 = th2.get("appearance_notifications", 0)
            r2 = th2.get("render_count", 0)
            d.theme("system")
            s3 = d.state()
            th3 = s3.get("theme") or {}
            self.check(prefix + ".system_switch_follows_simulated_dark_immediately",
                       th3.get("preference") == "system" and th3.get("mode") == "dark"
                       and th3.get("system_mode") == "dark"
                       and th3.get("appearance_notifications") == n2,
                       th3)
            self.check(prefix + ".system_dark_redraws",
                       th3.get("render_count", 0) > r2,
                       {"before": r2, "after": th3.get("render_count")})
            p_system_dark = shots_dir / ("%dx%d-system-dark.png" % (W, H))
            d.shot(str(p_system_dark))
            shots["system_dark"] = p_system_dark
            if has_decoder:
                self.check_theme_pixels(prefix + ".system_dark_pixels", p_system_dark, "dark", W)
                self.check(prefix + ".system_dark_differs_from_forced_light",
                           p_system_dark.read_bytes() != p_forced_light.read_bytes(), {})
            else:
                self.skip(prefix + ".system_dark_pixels", "sips/PIL image decoder unavailable")
            r3 = th3.get("render_count", 0)
            d.simulate("light")
            s4 = d.state()
            th4 = s4.get("theme") or {}
            self.check(prefix + ".system_follows_simulated_light",
                       th4.get("preference") == "system" and th4.get("mode") == "light"
                       and th4.get("system_mode") == "light",
                       th4)
            self.check(prefix + ".simulated_light_runs_observer_and_redraw",
                       th4.get("appearance_notifications") == n2 + 1
                       and th4.get("render_count", 0) > r3,
                       {"before": th3, "after": th4})
            p_system_light = shots_dir / ("%dx%d-system-light.png" % (W, H))
            d.shot(str(p_system_light))
            shots["system_light"] = p_system_light
            if has_decoder:
                self.check_theme_pixels(prefix + ".system_light_pixels", p_system_light, "light", W)
                self.check(prefix + ".system_light_differs_from_system_dark",
                           p_system_light.read_bytes() != p_system_dark.read_bytes(), {})
            else:
                self.skip(prefix + ".system_light_pixels", "sips/PIL image decoder unavailable")
            # Symmetric forced-dark path: system light must not override it.
            d.theme("dark")
            s5 = d.state()
            th5 = s5.get("theme") or {}
            self.check(prefix + ".forced_dark_mode",
                       th5.get("preference") == "dark" and th5.get("mode") == "dark",
                       th5)
            n5 = th5.get("appearance_notifications", 0)
            r5 = th5.get("render_count", 0)
            d.simulate("light")
            s6 = d.state()
            th6 = s6.get("theme") or {}
            self.check(prefix + ".forced_dark_ignores_simulated_light",
                       th6.get("preference") == "dark" and th6.get("mode") == "dark"
                       and th6.get("system_mode") == "light",
                       th6)
            self.check(prefix + ".forced_dark_simulated_light_runs_observer_and_redraw",
                       th6.get("appearance_notifications") == n5 + 1
                       and th6.get("render_count", 0) > r5,
                       {"before": th5, "after": th6})
            p_forced_dark_after_light = shots_dir / ("%dx%d-forced-dark-after-sim-light.png" % (W, H))
            d.shot(str(p_forced_dark_after_light))
            shots["forced_dark_after_light"] = p_forced_dark_after_light
            if has_decoder:
                self.check_theme_pixels(prefix + ".forced_dark_stays_dark",
                                        p_forced_dark_after_light, "dark", W)
            else:
                self.skip(prefix + ".forced_dark_stays_dark", "sips/PIL image decoder unavailable")
            d.theme("system")
            s7 = d.state()
            th7 = s7.get("theme") or {}
            self.check(prefix + ".system_switch_follows_simulated_light_immediately",
                       th7.get("preference") == "system" and th7.get("mode") == "light"
                       and th7.get("system_mode") == "light",
                       th7)
            self.artifacts.setdefault("appearance_screenshots", []).extend(
                p.name for p in shots.values())
        finally:
            d.quit()

    def run_switch_controls(self, fixture):
        # --- A. Dialog + drafts + focus + countdown across theme changes ---
        d, _ = self.start_fixture(fixture, "approval-dialog", "switch-dialog")
        try:
            s0 = d.state()
            dlg = (s0.get("sessions") or {}).get("dialog") or {}
            self.check("switch.baseline_dialog_open", dlg.get("approval_id") == "appr_q4_resume"
                       and dlg.get("remaining_seconds") == 98 and dlg.get("can_submit") is True,
                       {"dialog": dlg})
            self.check("switch.baseline_drafts_present",
                       s0["keys"]["wizard"]["name"] == "staging-agent"
                       and s0["keys"]["wizard"]["advanced_ack"] is True
                       and s0["settings"]["form"]["listen_port"] == "38999"
                       and s0["settings"]["form"]["retention_days"] == "45"
                       and s0["audit"]["filter_form"]["tool"] == "navigate"
                       and s0["sessions"].get("detail_open") is True
                       and s0["sessions"].get("detail_title") == "整理 Q4 产品更新",
                       {"wizard": s0["keys"]["wizard"]["name"],
                        "port": s0["settings"]["form"]["listen_port"],
                        "audit_tool": s0["audit"]["filter_form"]["tool"]})
            self.check("switch.baseline_focus", (s0.get("theme") or {}).get("focused_field") == "settings-port",
                       s0.get("theme"))
            bi = s0.get("build_info") or {}
            self.check("switch.baseline_build_info_and_ui_version",
                       bool(bi.get("version")) and bi.get("version") != "unknown"
                       and s0.get("ui_version") == bi.get("version"),
                       {"build_info": bi, "ui_version": s0.get("ui_version")})
            if getattr(self.args, "expect_build_version", ""):
                self.check("switch.baseline_expected_build_version",
                           bi.get("version") == self.args.expect_build_version,
                           {"version": bi.get("version"),
                            "expected": self.args.expect_build_version})
            base_fp = strip_state(s0)
            seq0 = s0["model_meta"]["next_request_seq"]
            th0 = s0.get("theme") or {}
            self.check("switch.baseline_appearance_observer_registered",
                       th0.get("appearance_observer_registered") is True
                       and th0.get("appearance_notifications", 0) >= 1
                       and th0.get("render_count", 0) >= 1,
                       th0)
            prev = s0
            for cmd_name, fn, expect_mode in [
                ("theme_light", lambda: d.theme("light"), "light"),
                ("theme_dark", lambda: d.theme("dark"), "dark"),
                ("theme_system", lambda: d.theme("system"), "light"),
                ("simulate_dark", lambda: d.simulate("dark"), "dark"),
                ("simulate_light", lambda: d.simulate("light"), "light"),
            ]:
                prev_th = prev.get("theme") or {}
                fn()
                st = d.state()
                th = st.get("theme") or {}
                self.check(f"switch.{cmd_name}.mode", th.get("mode") == expect_mode, th)
                if cmd_name.startswith("simulate_"):
                    self.check(f"switch.{cmd_name}.runs_observer_callback",
                               th.get("appearance_notifications") == prev_th.get("appearance_notifications", 0) + 1
                               and th.get("appearance_observer_registered") is True,
                               {"before": prev_th, "after": th})
                    self.check(f"switch.{cmd_name}.triggers_redraw",
                               th.get("render_count", 0) > prev_th.get("render_count", 0),
                               {"before": prev_th.get("render_count"), "after": th.get("render_count")})
                diff = json_diff(base_fp, strip_state(st))
                self.check(f"switch.{cmd_name}.preserves_model_drafts_focus_dialog", not diff,
                           {"diff": diff[:8]})
                self.check(f"switch.{cmd_name}.no_extra_ipc", st["model_meta"]["next_request_seq"] == seq0,
                           {"seq_before": seq0, "seq_after": st["model_meta"]["next_request_seq"]})
                prev = st
            # Forced preference ignores system appearance; back to system follows it.
            d.theme("dark")
            prior = d.state()
            d.simulate("light")
            st = d.state()
            th = st.get("theme") or {}
            self.check("switch.forced_dark_ignores_system_light",
                       th.get("preference") == "dark" and th.get("mode") == "dark"
                       and th.get("system_mode") == "light",
                       th)
            self.check("switch.forced_dark_observer_and_redraw",
                       th.get("appearance_notifications")
                       == (prior.get("theme") or {}).get("appearance_notifications", 0) + 1
                       and th.get("render_count", 0) > (prior.get("theme") or {}).get("render_count", 0),
                       {"before": prior.get("theme"), "after": th})
            before_system = d.state()
            d.theme("system")
            st = d.state()
            th = st.get("theme") or {}
            self.check("switch.system_follows_current_appearance",
                       th.get("preference") == "system" and th.get("mode") == "light"
                       and th.get("system_mode") == "light",
                       th)
            self.check("switch.system_switch_redraws",
                       th.get("render_count", 0)
                       > (before_system.get("theme") or {}).get("render_count", 0),
                       {"before": before_system.get("theme"), "after": th})
            # Countdown: T+10s tick then theme switch keeps remaining (no reset).
            d.theme("dark")
            d.tick(10000)
            st = d.state()
            rem10 = ((st["sessions"].get("dialog") or {}).get("remaining_seconds"))
            self.check("switch.countdown_after_10s_tick", rem10 == 88,
                       {"remaining": rem10})
            d.theme("light")
            st = d.state()
            rem_after_switch = ((st["sessions"].get("dialog") or {}).get("remaining_seconds"))
            self.check("switch.countdown_not_reset_by_theme_switch", rem_after_switch == 88,
                       {"remaining": rem_after_switch})
            self.check("switch.dialog_still_open_after_switch",
                       (st["sessions"].get("dialog") or {}).get("approval_id") == "appr_q4_resume"
                       and (st["sessions"].get("dialog") or {}).get("can_submit") is True,
                       st["sessions"].get("dialog"))
            d.tick(90000)
            st = d.state()
            dlg_exp = st["sessions"].get("dialog") or {}
            self.check("switch.countdown_expires_and_blocks_submit",
                       dlg_exp.get("expired") is True and dlg_exp.get("can_submit") is False
                       and dlg_exp.get("remaining_seconds") == 0,
                       {"dialog": dlg_exp})
            d.theme("dark")
            st = d.state()
            dlg_exp2 = st["sessions"].get("dialog") or {}
            self.check("switch.expired_dialog_preserved_under_other_theme",
                       dlg_exp2.get("expired") is True and dlg_exp2.get("can_submit") is False,
                       {"dialog": dlg_exp2, "theme": st.get("theme")})
            self.check("switch.no_decision_request_sent", st["model_meta"]["next_request_seq"] == seq0,
                       {"seq": st["model_meta"]["next_request_seq"]})
        finally:
            d.quit()

        # --- B. Settings draft + input focus survive theme switches ---
        d, _ = self.start_fixture(fixture, "settings", "switch-settings")
        try:
            s0 = d.state()
            self.check("draft.settings_focus_initial",
                       (s0.get("theme") or {}).get("focused_field") == "settings-port"
                       and s0["settings"]["form"]["listen_port"] == "38999",
                       {"theme": s0.get("theme"), "port": s0["settings"]["form"]["listen_port"]})
            d.type_text("5")
            s1 = d.state()
            self.check("draft.typed_into_focused_settings_port",
                       s1["settings"]["form"]["listen_port"] == "389995"
                       and (s1.get("theme") or {}).get("focused_field") == "settings-port",
                       {"port": s1["settings"]["form"]["listen_port"], "theme": s1.get("theme")})
            d.theme("dark")
            s2 = d.state()
            self.check("draft.theme_switch_keeps_settings_draft_and_focus",
                       s2["settings"]["form"]["listen_port"] == "389995"
                       and (s2.get("theme") or {}).get("focused_field") == "settings-port"
                       and (s2.get("theme") or {}).get("mode") == "dark",
                       {"port": s2["settings"]["form"]["listen_port"], "theme": s2.get("theme")})
            d.type_text("7")
            s3 = d.state()
            self.check("draft.focus_still_editable_after_theme_switch",
                       s3["settings"]["form"]["listen_port"] == "3899957",
                       {"port": s3["settings"]["form"]["listen_port"]})
        finally:
            d.quit()

    def run_remote_cancel_events(self, fixture):
        for pref in ("light", "dark"):
            # Remote session close cancels the approval.
            d, _ = self.start_fixture(fixture, "approval-dialog", "events-close-%s" % pref)
            try:
                d.theme(pref)
                s0 = d.state()
                seq0 = s0["model_meta"]["next_request_seq"]
                self.check("events.%s.dialog_open_before" % pref,
                           (s0["sessions"].get("dialog") or {}).get("approval_id") == "appr_q4_resume", {})
                d.push_event("approval.updated", 1, {
                    "id": "appr_q4_resume", "session_id": "sess_8043670578c7c15", "status": "canceled"})
                s1 = d.state()
                self.check("events.%s.dialog_auto_closes_on_approval_cancel" % pref,
                           s1["sessions"].get("dialog") is None
                           and all(a["id"] != "appr_q4_resume" for a in s1["sessions"].get("pending", []))
                           and any(a["id"] == "appr_q4_resume" and a["status"] == "canceled"
                                   for a in s1["sessions"]["approvals"]),
                           {"dialog": s1["sessions"].get("dialog"),
                            "pending": [a["id"] for a in s1["sessions"].get("pending", [])]})
                self.check("events.%s.theme_unchanged_after_cancel" % pref,
                           (s1.get("theme") or {}).get("mode") == pref, s1.get("theme"))
                d.push_event("session.updated", 2, {
                    "id": "sess_8043670578c7c15", "state": "closed",
                    "ownership": "agentDelegatedToUser", "fresh_read_required": False})
                s2 = d.state()
                sess = next((s for s in s2["sessions"]["sessions"] if s["id"] == "sess_8043670578c7c15"), None)
                self.check("events.%s.waiting_hint_cleared_on_remote_close" % pref,
                           sess is not None and sess["state"] == "closed"
                           and sess["is_waiting_user"] is False
                           and sess["waiting_indicator"] is None,
                           {"session": sess})
                self.check("events.%s.no_decide_request_on_remote_close" % pref,
                           s2["model_meta"]["next_request_seq"] == seq0,
                           {"seq_before": seq0, "seq_after": s2["model_meta"]["next_request_seq"]})
            finally:
                d.quit()

            # Key revoke cancels the approval of a waiting session.
            d, _ = self.start_fixture(fixture, "approval-dialog", "events-revoke-%s" % pref)
            try:
                d.theme(pref)
                r = d.open_approval("appr_orders_resume")
                self.check("events.%s.revoke_dialog_opened" % pref,
                           r.get("approval_id") == "appr_orders_resume", r)
                s0 = d.state()
                seq0 = s0["model_meta"]["next_request_seq"]
                d.push_event("approval.updated", 1, {
                    "id": "appr_orders_resume", "session_id": "sess_5e6f7a8b9c0d1e2f", "status": "canceled"})
                s1 = d.state()
                self.check("events.%s.dialog_auto_closes_on_key_revoke_cancel" % pref,
                           s1["sessions"].get("dialog") is None, {"dialog": s1["sessions"].get("dialog")})
                d.push_event("session.updated", 2, {
                    "id": "sess_5e6f7a8b9c0d1e2f", "state": "revoked",
                    "ownership": "agentDelegatedToUser"})
                d.push_event("keys.updated", 3, {"id": "key_2b8d4e6f1a3c5d7e", "action": "revoke"})
                s2 = d.state()
                sess = next((s for s in s2["sessions"]["sessions"] if s["id"] == "sess_5e6f7a8b9c0d1e2f"), None)
                self.check("events.%s.waiting_hint_cleared_on_key_revoke" % pref,
                           sess is not None and sess["state"] == "revoked"
                           and sess["is_waiting_user"] is False
                           and sess["waiting_indicator"] is None
                           and all(a["id"] != "appr_orders_resume" for a in s2["sessions"].get("pending", [])),
                           {"session": sess})
                self.check("events.%s.no_decide_request_on_key_revoke" % pref,
                           s2["model_meta"]["next_request_seq"] == seq0,
                           {"seq_before": seq0, "seq_after": s2["model_meta"]["next_request_seq"]})
                self.check("events.%s.theme_unchanged_after_revoke" % pref,
                           (s2.get("theme") or {}).get("mode") == pref, s2.get("theme"))
            finally:
                d.quit()

    def run_persistence(self, fixture):
        base = self.work / "persist"
        env = self.fresh_env("persist")
        d, _ = self.start_fixture(fixture, "overview", "persist-write", reuse_dir=str(base))
        try:
            d.theme("dark")
            self.check("persist.wrote_pref", True, {})
        finally:
            d.quit()
        pref_file = Path(env["EGOMCP_DATA_DIR"]) / "desktop-ui.json"
        self.check("persist.file_exists_with_theme",
                   pref_file.exists() and json.loads(pref_file.read_text()).get("theme") == "dark",
                   {"path": str(pref_file), "content": pref_file.read_text() if pref_file.exists() else None})
        d2, _ = self.start_fixture(fixture, "overview", "persist-read", reuse_dir=str(base))
        try:
            st = d2.state()
            self.check("persist.preference_restored_after_restart",
                       (st.get("theme") or {}).get("preference") == "dark"
                       and (st.get("theme") or {}).get("mode") == "dark",
                       st.get("theme"))
        finally:
            d2.quit()
        # Corrupt file -> System default.
        base2 = self.work / "persist-corrupt"
        env2 = self.fresh_env("persist-corrupt")
        (Path(env2["EGOMCP_DATA_DIR"]) / "desktop-ui.json").write_text("{broken json")
        d3, _ = self.start_fixture(fixture, "overview", "persist-corrupt-read", reuse_dir=str(base2))
        try:
            st = d3.state()
            self.check("persist.corrupt_falls_back_to_system",
                       (st.get("theme") or {}).get("preference") == "system",
                       st.get("theme"))
        finally:
            d3.quit()

    def run_ime_text_input(self, fixture):
        """IME composition, caret movement/click positioning and selection editing."""
        d, _ = self.start_fixture(fixture, "settings", "ime-input")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            def ime(op):
                return d.cmd("ime " + op).get("text_input") or {}

            s = ti()
            self.check("ime.settings_initial", s.get("field") == "settings-port"
                       and s.get("value") == "38999" and s.get("cursor_offset") == 5, s)
            d.cmd("key left")
            d.cmd("key left")
            s = ti()
            self.check("ime.settings_arrow_moves_caret", s.get("value") == "38999"
                       and s.get("selected_range") == [3, 3], s)
            s = ime("mark zhong")
            self.check("ime.settings_mark_in_middle", s.get("value") == "389zhong99"
                       and s.get("marked_utf16") == [3, 8], s)
            s = ime("commit 中")
            self.check("ime.settings_commit_in_middle", s.get("value") == "389中99"
                       and s.get("marked_range") is None and s.get("selected_utf16") == [4, 4], s)
            g = s.get("geometry") or {}
            self.check("ime.settings_geometry_matches", g.get("line_matches") is True, g)
            d.cmd("key cmd-a")
            d.cmd("type XY")
            s = ti()
            self.check("ime.settings_type_replaces_selection_once",
                       s.get("value") == "XY" and s.get("selected_range") == [2, 2], s)
            g = s.get("geometry") or {}
            d.cmd("click %.1f %.1f" % (g.get("left", 0) + 1.0,
                                        (g.get("top", 0) + g.get("bottom", 0)) / 2.0))
            s = ti()
            self.check("ime.settings_click_sets_caret", s.get("cursor_offset") == 0, s)
            d.cmd("type a")
            s = ti()
            self.check("ime.settings_type_after_click_no_duplicate", s.get("value") == "aXY", s)
            d.cmd("key left")
            d.cmd("key shift-right")
            s = ti()
            self.check("ime.settings_shift_right_selects",
                       s.get("selected_range") == [0, 1] and s.get("reversed") is False, s)
            s = ime("mark ni")
            self.check("ime.settings_mark_replaces_selection",
                       s.get("value") == "niXY" and s.get("marked_utf16") == [0, 2], s)
            s = ime("commit 你")
            self.check("ime.settings_commit_replaces_selection",
                       s.get("value") == "你XY" and s.get("marked_range") is None, s)
        finally:
            d.quit()

        d, _ = self.start_fixture(fixture, "history", "ime-history")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            def ime(op):
                return d.cmd("ime " + op).get("text_input") or {}

            d.cmd("focus audit-key-id")
            s = ime("mark ceshi")
            self.check("ime.history_mark_empty_field",
                       s.get("field") == "audit-key-id" and s.get("value") == "ceshi"
                       and s.get("marked_utf16") == [0, 5], s)
            s = ime("commit 测试")
            self.check("ime.history_commit_empty_field",
                       s.get("value") == "测试" and s.get("marked_range") is None, s)
            d.cmd("focus audit-tool")
            for _ in range(4):
                d.cmd("key left")
            s = ti()
            self.check("ime.history_arrow_moves_caret", s.get("cursor_offset") == 4, s)
            s = ime("mark shu")
            self.check("ime.history_mark_in_middle",
                       s.get("value") == "navishugate" and s.get("marked_utf16") == [4, 7], s)
            s = ime("commit 树")
            self.check("ime.history_commit_in_middle", s.get("value") == "navi树gate", s)
        finally:
            d.quit()

        d, _ = self.start_fixture(fixture, "keys", "ime-keys")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            def ime(op):
                return d.cmd("ime " + op).get("text_input") or {}

            d.cmd("focus key-name")
            for _ in range(6):
                d.cmd("key left")
            s = ti()
            self.check("ime.keys_arrow_moves_caret",
                       s.get("field") == "key-name" and s.get("cursor_offset") == 7, s)
            s = ime("mark ce")
            self.check("ime.keys_mark_in_middle",
                       s.get("value") == "stagingce-agent" and s.get("marked_utf16") == [7, 9], s)
            s = ime("commit 测")
            self.check("ime.keys_commit_in_middle",
                       s.get("value") == "staging测-agent" and s.get("marked_range") is None, s)
            d.cmd("focus key-profile")
            s = ime("mark ying")
            self.check("ime.keys_profile_mark_during_dropdown",
                       s.get("value") == "工作ying" and s.get("marked_utf16") == [2, 6], s)
            s = ime("commit 英")
            self.check("ime.keys_profile_commit", s.get("value") == "工作英", s)
            d.cmd("key escape")
            s = ti()
            self.check("ime.keys_profile_escape_keeps_text", s.get("value") == "工作英", s)
        finally:
            d.quit()

        d, _ = self.start_fixture(fixture, "overview", "ime-frp")
        try:
            d.nav("tunnel")
            d.cmd("frp-tab config")
            d.cmd("focus frp-listen-host")
            d.cmd("key left")
            d.cmd("key left")
            s = d.cmd("ime mark dian").get("text_input") or {}
            self.check("ime.frp_config_mark_in_middle",
                       s.get("field") == "frp-listen-host"
                       and s.get("value") == "127.0.0dian.1", s)
            s = d.cmd("ime commit 点").get("text_input") or {}
            self.check("ime.frp_config_commit_in_middle",
                       s.get("value") == "127.0.0点.1", s)
        finally:
            d.quit()

    @staticmethod
    def _bounds_inside_field(geometry, bounds):
        return bool(
            bounds
            and geometry
            and bounds.get("left", -1e9) >= geometry.get("left", 0) - 0.5
            and bounds.get("right", 1e9) <= geometry.get("right", 0) + 0.5
            and bounds.get("top", -1e9) >= geometry.get("top", 0) - 0.5
            and bounds.get("bottom", 1e9) <= geometry.get("bottom", 0) + 0.5
        )

    @staticmethod
    def _caret_paint_geometry_ok(geometry):
        caret = geometry.get("caret_bounds") or {}
        anchor = geometry.get("ime_anchor_bounds") or {}
        line_height = geometry.get("line_height", 0.0)
        field_center = (geometry.get("top", 0.0) + geometry.get("bottom", 0.0)) / 2.0
        caret_center = (caret.get("top", 0.0) + caret.get("bottom", 0.0)) / 2.0
        expected_height = line_height * 0.75
        return bool(
            geometry.get("line_matches") is True
            and line_height > 0.0
            and abs(geometry.get("height", 0.0) - line_height) <= 0.01
            and abs(caret.get("width", 0.0) - 1.0) <= 0.01
            and abs(caret.get("height", 0.0) - expected_height) <= 0.01
            and caret.get("top", -1e9) >= geometry.get("top", 0.0) - 0.01
            and caret.get("bottom", 1e9) <= geometry.get("bottom", 0.0) + 0.01
            and abs(caret_center - field_center) <= 0.05
            and abs(caret.get("left", -1e9) - geometry.get("cursor_x", 0.0)) <= 0.6
            and caret.get("right", 1e9) <= geometry.get("right", 0.0) + 0.5
            and abs(anchor.get("top", -1e9) - geometry.get("top", 0.0)) <= 0.01
            and abs(anchor.get("bottom", 1e9) - geometry.get("bottom", 0.0)) <= 0.01
            and abs(anchor.get("height", 0.0) - geometry.get("height", 0.0)) <= 0.01
            and abs(anchor.get("width", 0.0)) <= 0.01
            and abs(anchor.get("left", -1e9) - geometry.get("cursor_x", 0.0)) <= 1.0
        )

    @staticmethod
    def _custom_host_caret_geometry_ok(host_input):
        caret = host_input.get("caret_bounds") or {}
        line_height = host_input.get("line_height", 0.0)
        x0 = host_input.get("content_x0", 0.0)
        y0 = host_input.get("content_y0", 0.0)
        width = host_input.get("content_w", 0.0)
        height = host_input.get("content_h", 0.0)
        visible_x = host_input.get("caret_visible_x", -1e9)
        caret_center = (caret.get("top", 0.0) + caret.get("bottom", 0.0)) / 2.0
        content_center = y0 + height / 2.0
        expected_height = line_height * 0.75
        expected_left = min(max(x0 + visible_x, x0), (x0 + width - 1.0))
        return bool(
            line_height > 0.0
            and abs(height - line_height) <= 0.05
            and abs(caret.get("width", 0.0) - 1.0) <= 0.01
            and abs(caret.get("height", 0.0) - expected_height) <= 0.01
            and caret.get("top", -1e9) >= y0 - 0.01
            and caret.get("bottom", 1e9) <= y0 + height + 0.01
            and abs(caret_center - content_center) <= 0.05
            and abs(caret.get("left", -1e9) - expected_left) <= 0.6
            and caret.get("right", 1e9) <= x0 + width + 0.5
            and -0.5 <= visible_x <= width + 0.5
        )

    def run_ime_caret_paint_regressions(self, fixture):
        """Shared input caret paint sizing is 1 logical px wide and 75% of the
        shaped line height, vertically centered. Painted caret geometry is
        separate from click hit testing (full field bounds) and the IME
        candidate anchor (full line height), checked on a regular field and
        the History compact filter field."""
        d, _ = self.start_fixture(fixture, "settings", "ime-caret-paint-regular")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            d.cmd("focus settings-allowed-hosts")
            d.cmd("type allowed.example.com")
            for _ in range(3):
                d.cmd("key left")
            s = ti()
            g = s.get("geometry") or {}
            self.check("caret_paint.regular_value_and_cursor",
                       s.get("field") == "settings-allowed-hosts"
                       and s.get("value") == "allowed.example.com"
                       and s.get("selected_range") == [16, 16] and s.get("cursor_offset") == 16,
                       {"text_input": s})
            self.check("caret_paint.regular_geometry_matches_spec",
                       self._caret_paint_geometry_ok(g), {"geometry": g})
            b_collapsed = d.cmd("ime bounds 16 16").get("bounds") or {}
            self.check("caret_paint.regular_candidate_anchor_full_height",
                       self._bounds_inside_field(g, b_collapsed)
                       and abs(b_collapsed.get("height", 0.0) - g.get("height", 0.0)) <= 0.01
                       and abs(b_collapsed.get("top", 0.0) - g.get("top", 0.0)) <= 0.01
                       and abs(b_collapsed.get("bottom", 0.0) - g.get("bottom", 0.0)) <= 0.01
                       and abs(b_collapsed.get("left", 0.0) - g.get("cursor_x", 0.0)) <= 1.0,
                       {"bounds": b_collapsed, "geometry": g})
            caret = g.get("caret_bounds") or {}
            click_y = g.get("bottom", 0.0) - 1.0
            d.cmd("click %.2f %.2f" % (g.get("cursor_x", 0.0) + 0.2, click_y))
            s_click = ti()
            self.check("caret_paint.regular_click_below_caret_uses_full_field",
                       s_click.get("cursor_offset") == 16
                       and s_click.get("selected_range") == [16, 16]
                       and click_y > caret.get("bottom", 1e9) + 0.1
                       and click_y <= g.get("bottom", 0.0) + 0.01,
                       {"cursor_offset": s_click.get("cursor_offset"),
                        "selected_range": s_click.get("selected_range"),
                        "click_y": click_y, "caret_bounds": caret, "geometry": g})
        finally:
            d.quit()

        d, _ = self.start_fixture(fixture, "history", "ime-caret-paint-compact")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            d.cmd("focus audit-tool")
            d.cmd("ime select 4 4")
            s = ti()
            g = s.get("geometry") or {}
            cb = (d.layout().get("control_bounds") or {}).get("audit-tool-field") or {}
            self.check("caret_paint.history_compact_value_and_cursor",
                       s.get("field") == "audit-tool" and s.get("value") == "navigate"
                       and s.get("selected_range") == [4, 4] and s.get("cursor_offset") == 4
                       and abs(cb.get("h", 0.0) - 32.0) <= 0.5,
                       {"text_input": s, "control_bounds": cb})
            self.check("caret_paint.history_compact_geometry_matches_spec",
                       self._caret_paint_geometry_ok(g), {"geometry": g})
            b_collapsed = d.cmd("ime bounds 4 4").get("bounds") or {}
            self.check("caret_paint.history_compact_candidate_anchor_full_height",
                       self._bounds_inside_field(g, b_collapsed)
                       and abs(b_collapsed.get("height", 0.0) - g.get("height", 0.0)) <= 0.01
                       and abs(b_collapsed.get("top", 0.0) - g.get("top", 0.0)) <= 0.01
                       and abs(b_collapsed.get("bottom", 0.0) - g.get("bottom", 0.0)) <= 0.01
                       and abs(b_collapsed.get("left", 0.0) - g.get("cursor_x", 0.0)) <= 1.0,
                       {"bounds": b_collapsed, "geometry": g})
            caret = g.get("caret_bounds") or {}
            click_y = g.get("bottom", 0.0) - 1.0
            d.cmd("click %.2f %.2f" % (g.get("cursor_x", 0.0) + 0.2, click_y))
            s_click = ti()
            self.check("caret_paint.history_compact_click_below_caret_uses_full_field",
                       s_click.get("cursor_offset") == 4
                       and s_click.get("selected_range") == [4, 4]
                       and click_y > caret.get("bottom", 1e9) + 0.1
                       and click_y <= g.get("bottom", 0.0) + 0.01,
                       {"cursor_offset": s_click.get("cursor_offset"),
                        "selected_range": s_click.get("selected_range"),
                        "click_y": click_y, "caret_bounds": caret, "geometry": g})
        finally:
            d.quit()

        full = "2001:0db8:85a3:0000:0000:8a2e:0370:7334"
        d, _ = self.start_fixture(fixture, "settings", "ime-caret-paint-custom")
        try:
            host = self.scroll_workspace_to_control(d, "field-settings-host")
            self.check("caret_paint.custom_host_control_visible",
                       bool(host) and host.get("w", 0.0) > 0 and host.get("h", 0.0) > 0,
                       {"bounds": host})
            if host:
                d.click((host["x0"] + host["x1"]) / 2.0,
                        (host["y0"] + host["y1"]) / 2.0)
            self.click_recorded(d, "settings-host-custom")
            d.type_text(full)
            d.cmd("key home")
            for _ in range(20):
                d.cmd("key right")
            st = d.state()
            lay = d.layout()
            hi = lay.get("host_input") or {}
            form = st["settings"]["form"]
            self.check("caret_paint.custom_host_value_and_cursor",
                       form.get("listen_host_mode") == "custom"
                       and form.get("listen_host") == full
                       and form.get("host_cursor") == 20
                       and hi.get("text") == full
                       and hi.get("cursor") == 20,
                       {"form": form, "host_input": hi})
            self.check("caret_paint.custom_host_geometry_matches_spec",
                       self._custom_host_caret_geometry_ok(hi),
                       {"host_input": hi})
            shots_dir = self.out / "screenshots" / "ime"
            shots_dir.mkdir(parents=True, exist_ok=True)
            shot = shots_dir / "custom-host-caret.png"
            d.shot(str(shot))
            self.artifacts.setdefault("ime_regression_screenshots", []).append(shot.name)
        finally:
            d.quit()

    def run_ime_click_cancel_after_scroll_regressions(self, fixture):
        """BUG-05: the first mouse click that cancels unconfirmed IME pre-edit
        must recompute the insertion point from the restored text and current
        scroll offset in the same click, then let a later IME candidate commit
        at that clicked point. Covered for the custom listen-host input and the
        History filter field after horizontal scrolling."""
        full = "2001:0db8:85a3:0000:0000:8a2e:0370:7334"
        d, _ = self.start_fixture(fixture, "settings", "ime-click-cancel-custom", width=900, height=800)
        try:
            host = self.scroll_workspace_to_control(d, "field-settings-host", 900, 800)
            self.check("ime_click_cancel.custom.host_visible",
                       bool(host) and host.get("w", 0.0) > 0 and host.get("h", 0.0) > 0,
                       {"bounds": host})
            d.click((host["x0"] + host["x1"]) / 2.0, (host["y0"] + host["y1"]) / 2.0)
            self.click_recorded(d, "settings-host-custom", None, 900, 800)
            d.type_text(full)
            # Map every byte boundary of the restored text to its unscrolled
            # shaped x coordinate using the host input's own metrics.
            d.cmd("key home")
            boundary_x = []
            for _ in range(len(full)):
                st = d.state()
                lay = d.layout()
                hi = lay.get("host_input") or {}
                boundary_x.append((st["settings"]["form"]["host_cursor"], hi.get("caret_x", 0.0)))
                d.cmd("key right")
            st = d.state()
            lay = d.layout()
            hi = lay.get("host_input") or {}
            boundary_x.append((st["settings"]["form"]["host_cursor"], hi.get("caret_x", 0.0)))
            d.cmd("key end")
            self.check("ime_click_cancel.custom.long_value_scrolls",
                       st["settings"]["form"]["listen_host"] == full
                       and len(boundary_x) == len(full) + 1
                       and hi.get("text_width", 0.0) > hi.get("view_width", 0.0) + 50.0
                       and hi.get("scroll_x", 0.0) > 0.0
                       and boundary_x[-1][0] == len(full),
                       {"host_input": hi, "boundary_count": len(boundary_x)})
            self.check("ime_click_cancel.custom.caret_paint_matches_shared_spec",
                       self._custom_host_caret_geometry_ok(hi),
                       {"host_input": hi})

            s_pre = d.cmd("ime mark shu").get("text_input") or {}
            st_pre = d.state()
            lay_pre = d.layout()
            hi_pre = lay_pre.get("host_input") or {}
            self.check("ime_click_cancel.custom.pre_edit_active_and_scrolled",
                       s_pre.get("field") == "settings-host"
                       and s_pre.get("value") == full + "shu"
                       and s_pre.get("marked_utf16") == [len(full), len(full) + 3]
                       and st_pre["settings"]["form"]["listen_host"] == full + "shu"
                       and hi_pre.get("text") == full + "shu"
                       and hi_pre.get("scroll_x", 0.0) > 0.0,
                       {"text_input": s_pre, "host_input": hi_pre})
            self.check("ime_click_cancel.custom.pre_edit_caret_paint_matches_shared_spec",
                       self._custom_host_caret_geometry_ok(hi_pre),
                       {"host_input": hi_pre})

            scroll_pre = hi_pre.get("scroll_x", 0.0)
            local_x = 40.0
            target_x = local_x + scroll_pre
            expected, expected_x = min(boundary_x, key=lambda p: abs(p[1] - target_x))
            click_x = hi_pre.get("content_x0", 0.0) + local_x
            content_top = hi_pre.get("content_y0", 0.0)
            content_h = hi_pre.get("content_h", 0.0)
            caret_pre = hi_pre.get("caret_bounds") or {}
            click_y = content_top + content_h - 1.0
            d.click(click_x, click_y)
            st_click = d.state()
            ti_click = (st_click.get("theme") or {}).get("text_input") or {}
            form_click = st_click["settings"]["form"]
            lay_click = d.layout()
            hi_click = lay_click.get("host_input") or {}
            self.check("ime_click_cancel.custom.first_click_restores_and_places_caret",
                       ti_click.get("field") == "settings-host"
                       and ti_click.get("value") == full
                       and ti_click.get("selected_range") == [expected, expected]
                       and ti_click.get("cursor_offset") == expected
                       and ti_click.get("marked_range") is None
                       and ti_click.get("marked_utf16") is None
                       and form_click.get("listen_host") == full
                       and form_click.get("custom_listen_host") == full
                       and form_click.get("host_cursor") == expected
                       and form_click.get("host_select_all") is False
                       and "shu" not in form_click.get("listen_host", "")
                       and 0 < expected < len(full)
                       and click_y > caret_pre.get("bottom", 1e9) + 0.1
                       and click_y <= content_top + content_h + 0.01
                       and hi_click.get("text") == full
                       and hi_click.get("cursor") == expected
                       and self._custom_host_caret_geometry_ok(hi_click)
                       and abs(hi_click.get("caret_visible_x", -1e9)
                               - (expected_x - hi_click.get("scroll_x", 0.0))) <= 0.6,
                       {"expected": expected, "expected_x": expected_x,
                        "target_x": target_x, "click": [click_x, click_y],
                        "caret_pre": caret_pre, "host_input_after": hi_click,
                        "form": form_click, "text_input": ti_click})

            s_mark = d.cmd("ime mark ce").get("text_input") or {}
            marked_value = full[:expected] + "ce" + full[expected:]
            self.check("ime_click_cancel.custom.next_selection_marks_at_click",
                       s_mark.get("value") == marked_value
                       and s_mark.get("marked_range") == [expected, expected + 2]
                       and s_mark.get("cursor_offset") == expected + 2,
                       {"expected": expected, "text_input": s_mark})
            s_commit = d.cmd("ime commit 测").get("text_input") or {}
            committed_value = full[:expected] + "测" + full[expected:]
            st_commit = d.state()
            form_commit = st_commit["settings"]["form"]
            self.check("ime_click_cancel.custom.next_selection_commits_at_click",
                       s_commit.get("value") == committed_value
                       and s_commit.get("marked_range") is None
                       and s_commit.get("cursor_offset") == expected + len("测".encode("utf-8"))
                       and form_commit.get("listen_host") == committed_value
                       and form_commit.get("custom_listen_host") == committed_value
                       and form_commit.get("host_cursor") == expected + len("测".encode("utf-8")),
                       {"expected": expected, "text_input": s_commit, "form": form_commit})
        finally:
            d.quit()

        long_filter = ("navigate-document-entire-website-super-long-filter-value-"
                       "中文测试-1234567890-abcdefghij")
        base_bytes = long_filter.encode("utf-8")
        d, _ = self.start_fixture(fixture, "history", "ime-click-cancel-history")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            d.cmd("focus audit-tool")
            d.cmd("key cmd-a")
            s0 = d.cmd("ime commit " + long_filter).get("text_input") or {}
            g0 = s0.get("geometry") or {}
            self.check("ime_click_cancel.history.long_value_scrolls",
                       s0.get("field") == "audit-tool" and s0.get("value") == long_filter
                       and g0.get("line_width", 0.0) > g0.get("viewport_width", 0.0)
                       and g0.get("scroll_x", 0.0) > 0.0,
                       {"geometry": g0})
            # Collect unscrolled shaped x positions for each character boundary
            # of the restored text using the live geometry (cursor_x_raw +
            # scroll_x - bounds.left).
            d.cmd("key home")
            boundary_x = []
            for _ in range(300):
                s = ti()
                g = s.get("geometry") or {}
                offset = s.get("cursor_offset")
                xline = ((g.get("cursor_x_raw") or 0.0) - g.get("left", 0.0)
                         + g.get("scroll_x", 0.0))
                if not boundary_x or boundary_x[-1][0] != offset:
                    boundary_x.append((offset, xline))
                if offset == len(base_bytes):
                    break
                d.cmd("key right")
            d.cmd("key end")
            self.check("ime_click_cancel.history.boundaries_collected",
                       len(boundary_x) > 40 and boundary_x[-1][0] == len(base_bytes)
                       and boundary_x[0][0] == 0,
                       {"count": len(boundary_x), "first": boundary_x[:2],
                        "last": boundary_x[-2:]})

            s_pre = d.cmd("ime mark shu").get("text_input") or {}
            g_pre = s_pre.get("geometry") or {}
            self.check("ime_click_cancel.history.pre_edit_active_and_scrolled",
                       s_pre.get("field") == "audit-tool"
                       and s_pre.get("value") == long_filter + "shu"
                       and s_pre.get("marked_range") == [len(base_bytes), len(base_bytes) + 3]
                       and g_pre.get("scroll_x", 0.0) > 0.0,
                       {"text_input": s_pre})

            scroll_pre = g_pre.get("scroll_x", 0.0)
            viewport = g_pre.get("viewport_width", 0.0)
            selected_pair = None
            for (off1, x1), (off2, x2) in zip(boundary_x, boundary_x[1:]):
                if x2 <= x1 + 0.5:
                    continue
                if x1 >= scroll_pre + 8.0 and x2 <= scroll_pre + viewport - 8.0:
                    selected_pair = (off1, x1, x2)
                    break
            self.check("ime_click_cancel.history.click_target_visible",
                       selected_pair is not None,
                       {"selected_pair": selected_pair, "scroll_x": scroll_pre,
                        "viewport": viewport})
            if selected_pair is None:
                selected_pair = boundary_x[len(boundary_x) // 2] + (boundary_x[len(boundary_x) // 2 + 1][1],)
            expected, x1, x2 = selected_pair
            target_x = x1 + 0.25 * (x2 - x1)
            local_x = target_x - scroll_pre
            click_x = g_pre.get("left", 0.0) + local_x
            caret_pre = g_pre.get("caret_bounds") or {}
            click_y = g_pre.get("bottom", 0.0) - 1.0
            d.click(click_x, click_y)
            st_click = d.state()
            s_click = (st_click.get("theme") or {}).get("text_input") or {}
            self.check("ime_click_cancel.history.first_click_restores_and_places_caret",
                       s_click.get("field") == "audit-tool"
                       and s_click.get("value") == long_filter
                       and s_click.get("selected_range") == [expected, expected]
                       and s_click.get("cursor_offset") == expected
                       and s_click.get("marked_range") is None
                       and s_click.get("marked_utf16") is None
                       and st_click["audit"]["filter_form"]["tool"] == long_filter
                       and "shu" not in s_click.get("value", "")
                       and 0 < expected < len(base_bytes)
                       and click_y > caret_pre.get("bottom", 1e9) + 0.1,
                       {"expected": expected, "expected_x": x1, "next_x": x2,
                        "scroll_pre": scroll_pre, "click": [click_x, click_y],
                        "caret_bounds": caret_pre, "text_input": s_click,
                        "model_tool": st_click["audit"]["filter_form"]["tool"]})

            s_mark = d.cmd("ime mark ce").get("text_input") or {}
            marked_value = (base_bytes[:expected] + b"ce" + base_bytes[expected:]).decode("utf-8")
            self.check("ime_click_cancel.history.next_selection_marks_at_click",
                       s_mark.get("value") == marked_value
                       and s_mark.get("marked_range") == [expected, expected + 2]
                       and s_mark.get("cursor_offset") == expected + 2,
                       {"expected": expected, "text_input": s_mark})
            s_commit = d.cmd("ime commit 测").get("text_input") or {}
            commit_bytes = "测".encode("utf-8")
            committed_value = (base_bytes[:expected] + commit_bytes + base_bytes[expected:]).decode("utf-8")
            st_commit = d.state()
            self.check("ime_click_cancel.history.next_selection_commits_at_click",
                       s_commit.get("value") == committed_value
                       and s_commit.get("marked_range") is None
                       and s_commit.get("cursor_offset") == expected + len(commit_bytes)
                       and st_commit["audit"]["filter_form"]["tool"] == committed_value,
                       {"expected": expected, "text_input": s_commit,
                        "model_tool": st_commit["audit"]["filter_form"]["tool"]})
        finally:
            d.quit()

    def run_ime_long_text_regressions(self, fixture):
        """Regression probes for long single-line inputs: click-to-caret
        positioning after scrolling, caret visibility, and the candidate-window
        rectangle (EntityInputHandler::bounds_for_range via `ime bounds`)."""
        long_keys = (", ".join(
            "long-hostname-%02d.acceptance-regression.example.com" % i
            for i in range(1, 7)
        ) + ", 中文测试.example.com")
        d, _ = self.start_fixture(fixture, "keys", "ime-regress-keys-long")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            d.cmd("focus key-domains")
            d.cmd("key cmd-a")
            s = d.cmd("ime commit " + long_keys).get("text_input") or {}
            g = s.get("geometry") or {}
            self.check("ime_regress.keys_long_text_single_line",
                       s.get("field") == "key-domains" and s.get("value") == long_keys
                       and g.get("line_matches") is True and g.get("height", 999) < 30.0,
                       {"height": g.get("height"), "line_width": g.get("line_width"),
                        "viewport_width": g.get("viewport_width"),
                        "scroll_x": g.get("scroll_x")})
            self.check("ime_regress.keys_long_text_end_caret_and_candidate_inside",
                       g.get("line_width", 0) > g.get("viewport_width", 0)
                       and g.get("scroll_x", 0) > 0
                       and g.get("left", 0) <= g.get("cursor_x", -1) <= g.get("right", 0) - ((g.get("caret_bounds") or {}).get("width", 1.0)) + 0.5
                       and self._bounds_inside_field(g, g.get("caret_bounds")),
                       {"geometry": g, "caret_bounds": g.get("caret_bounds")})
            end_utf16 = (s.get("selected_utf16") or [0, 0])[0]
            b_end = d.cmd("ime bounds %d %d" % (end_utf16, end_utf16)).get("bounds") or {}
            self.check("ime_regress.keys_long_text_end_bounds_clamped",
                       self._bounds_inside_field(g, b_end)
                       and abs(b_end.get("left", -999) - g.get("cursor_x", 0)) <= 1.0,
                       {"bounds": b_end, "cursor_x": g.get("cursor_x"),
                        "left": g.get("left"), "right": g.get("right")})

            d.cmd("key home")
            s = ti()
            g = s.get("geometry") or {}
            self.check("ime_regress.keys_long_text_home_back_to_start",
                       s.get("cursor_offset") == 0 and abs(g.get("scroll_x", -1)) < 0.01
                       and abs(g.get("cursor_x", -999) - g.get("left", 0)) < 0.5,
                       {"cursor_offset": s.get("cursor_offset"), "scroll_x": g.get("scroll_x"),
                        "cursor_x": g.get("cursor_x"), "left": g.get("left")})
            s = d.cmd("ime select 94 94").get("text_input") or {}
            g = s.get("geometry") or {}
            b_mid = d.cmd("ime bounds 94 95").get("bounds") or {}
            self.check("ime_regress.keys_long_text_caret_and_candidate_bounds",
                       s.get("selected_range") == [94, 94]
                       and b_mid.get("width", 0) > 0
                       and self._bounds_inside_field(g, b_mid)
                       and abs(b_mid.get("left", -999) - g.get("cursor_x", 0)) <= 1.0,
                       {"selected_range": s.get("selected_range"), "bounds": b_mid,
                        "cursor_x": g.get("cursor_x"), "geometry": g})
            # Click in the lower half of the field at the caret x: a wrapped
            # two-line layout used to map this to byte 8 instead of byte 94.
            d.cmd("click %.2f %.2f" % (g.get("cursor_x", 0) + 0.2,
                                       g.get("bottom", 0) - 3.0))
            s = ti()
            self.check("ime_regress.keys_long_text_click_maps_visible_index",
                       s.get("selected_range") == [94, 94] and s.get("cursor_offset") == 94,
                       {"selected_range": s.get("selected_range"),
                        "cursor_offset": s.get("cursor_offset"),
                        "click_x": g.get("cursor_x", 0) + 0.2,
                        "click_y": g.get("bottom", 0) - 3.0})

            d.cmd("key end")
            s = ti()
            g = s.get("geometry") or {}
            end_offset = s.get("cursor_offset")
            d.cmd("click %.2f %.2f" % (g.get("cursor_x", 0) + 0.2,
                                       g.get("top", 0) + 4.0))
            s_click = ti()
            self.check("ime_regress.keys_long_text_click_after_scroll_maps_end",
                       s_click.get("cursor_offset") == end_offset
                       and s_click.get("selected_range") == s.get("selected_range"),
                       {"end_offset": end_offset, "cursor_offset": s_click.get("cursor_offset"),
                        "selected_range": s_click.get("selected_range")})
        finally:
            d.quit()

        long_filter = ("navigate-document-entire-website-super-long-filter-value-"
                       "中文测试-1234567890-abcdefghij")
        d, _ = self.start_fixture(fixture, "history", "ime-regress-history-long")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            d.cmd("focus audit-tool")
            d.cmd("key cmd-a")
            s = d.cmd("ime commit " + long_filter).get("text_input") or {}
            g = s.get("geometry") or {}
            self.check("ime_regress.history_long_filter_single_line_and_scrolled",
                       s.get("field") == "audit-tool" and s.get("value") == long_filter
                       and g.get("line_matches") is True and g.get("height", 999) < 30.0
                       and g.get("line_width", 0) > g.get("viewport_width", 0)
                       and g.get("scroll_x", 0) > 0
                       and g.get("left", 0) <= g.get("cursor_x", -1) <= g.get("right", 0) - ((g.get("caret_bounds") or {}).get("width", 1.0)) + 0.5
                       and self._bounds_inside_field(g, g.get("caret_bounds")),
                       {"height": g.get("height"), "scroll_x": g.get("scroll_x"),
                        "cursor_x": g.get("cursor_x"), "left": g.get("left"),
                        "right": g.get("right"), "viewport_width": g.get("viewport_width")})
            end_utf16 = (s.get("selected_utf16") or [0, 0])[0]
            b_end = d.cmd("ime bounds %d %d" % (end_utf16, end_utf16)).get("bounds") or {}
            b_last = d.cmd("ime bounds %d %d" % (end_utf16 - 1, end_utf16)).get("bounds") or {}
            self.check("ime_regress.history_long_filter_candidate_bounds_inside",
                       self._bounds_inside_field(g, b_end)
                       and self._bounds_inside_field(g, b_last)
                       and b_last.get("width", 0) > 0
                       and abs(b_end.get("left", -999) - g.get("cursor_x", 0)) <= 1.0
                       and abs(b_last.get("right", -999) - g.get("cursor_x", 0)) <= 1.0,
                       {"end_bounds": b_end, "last_bounds": b_last,
                        "cursor_x": g.get("cursor_x"), "left": g.get("left"),
                        "right": g.get("right")})

            shots_dir = self.out / "screenshots" / "ime"
            shots_dir.mkdir(parents=True, exist_ok=True)
            shot_end = shots_dir / "history-long-filter-end.png"
            shot_left3 = shots_dir / "history-long-filter-left3.png"
            d.shot(str(shot_end))
            md5_end = hashlib.md5(shot_end.read_bytes()).hexdigest()
            old_offset = s.get("cursor_offset")
            old_cursor_x = g.get("cursor_x", 0)
            old_scroll_x = g.get("scroll_x", 0)
            for _ in range(3):
                d.cmd("key left")
            s = ti()
            g = s.get("geometry") or {}
            caret_utf16 = s.get("selected_utf16") or [0, 0]
            b_left = d.cmd("ime bounds %d %d" % (caret_utf16[0], caret_utf16[1])).get("bounds") or {}
            self.check("ime_regress.history_long_filter_left_moves_caret_visibly",
                       s.get("cursor_offset") == old_offset - 3
                       and g.get("cursor_x", 1e9) < old_cursor_x - 5.0
                       and abs(g.get("scroll_x", -1) - old_scroll_x) < 0.01
                       and g.get("left", 0) <= g.get("cursor_x", -1) <= g.get("right", 0) - ((g.get("caret_bounds") or {}).get("width", 1.0)) + 0.5
                       and self._bounds_inside_field(g, b_left)
                       and abs(b_left.get("left", -999) - g.get("cursor_x", 0)) <= 1.0,
                       {"cursor_offset": s.get("cursor_offset"),
                        "old_offset": old_offset,
                        "cursor_x": g.get("cursor_x"), "old_cursor_x": old_cursor_x,
                        "scroll_x": g.get("scroll_x"), "bounds": b_left})
            d.shot(str(shot_left3))
            md5_left3 = hashlib.md5(shot_left3.read_bytes()).hexdigest()
            self.check("ime_regress.history_long_filter_left_repaints",
                       md5_end != md5_left3,
                       {"end_md5": md5_end, "left3_md5": md5_left3})
            self.artifacts.setdefault("ime_regression_screenshots", []).extend(
                [shot_end.name, shot_left3.name])
        finally:
            d.quit()

    def run_ime_blur_refocus_regressions(self, fixture):
        """Blur policy probe: clicking a History request row cancels active
        composition (restoring pre-composition text/selection), clears the
        active field/UI, and refocusing resumes editing with no stale mark."""
        d, _ = self.start_fixture(fixture, "history", "ime-regress-blur")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            d.cmd("focus audit-tool")
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_regress.history_blur_mark_before_click",
                       s.get("field") == "audit-tool" and s.get("value") == "navigateshu"
                       and s.get("marked_utf16") == [8, 11], s)

            _, row_bounds = self.click_control(
                d, "audit-row-card-req_resume_01", 1280, 800,
                "ime_regress.history_blur_click_row")
            st = d.state()
            th = st.get("theme") or {}
            audit = st.get("audit") or {}
            filter_form = audit.get("filter_form") or {}
            self.check("ime_regress.history_row_blur_cancels_and_clears_field",
                       th.get("text_input") is None
                       and th.get("focused_field") is None
                       and filter_form.get("tool") == "navigate"
                       and audit.get("selected_id") == "req_resume_01",
                       {"row_bounds": row_bounds, "text_input": th.get("text_input"),
                        "focused_field": th.get("focused_field"),
                        "model_tool": filter_form.get("tool"),
                        "selected_id": audit.get("selected_id")})

            _, field_bounds = self.click_control(
                d, "audit-tool-field", 1280, 800,
                "ime_regress.history_blur_refocus_field")
            s = ti()
            self.check("ime_regress.history_refocus_has_no_stale_mark",
                       s.get("field") == "audit-tool" and s.get("value") == "navigate"
                       and s.get("marked_range") is None and s.get("marked_utf16") is None,
                       {"field_bounds": field_bounds, "text_input": s})
            d.cmd("key end")
            s = d.cmd("ime mark ce").get("text_input") or {}
            self.check("ime_regress.history_refocus_ime_mark_works",
                       s.get("value") == "navigatece"
                       and s.get("marked_utf16") == [8, 10], s)
            s = d.cmd("ime commit 测").get("text_input") or {}
            self.check("ime_regress.history_refocus_ime_commit_works",
                       s.get("value") == "navigate测" and s.get("marked_range") is None, s)
        finally:
            d.quit()

    def run_ime_composition_cancel_regressions(self, fixture):
        """BUG-04 probes: unconfirmed pre-edit is cancelled (restoring the
        pre-composition text and selection), explicitly committed candidates
        survive, and save/create/query requests never carry raw composing text
        in either blur-then-action or direct-action ordering."""

        def latest_request(state, kind):
            requests = (state.get("model_meta") or {}).get("requests") or []
            return next((r for r in reversed(requests) if r.get("kind") == kind), None)

        # History: selection replacement restore, blur-then-query, and direct
        # click query after an explicitly committed candidate.
        d, _ = self.start_fixture(fixture, "history", "ime-cancel-history")
        try:
            def ti():
                return (d.state().get("theme") or {}).get("text_input") or {}

            d.cmd("focus audit-tool")
            s = d.cmd("ime select 4 8").get("text_input") or {}
            self.check("ime_cancel.selection_selected_gate",
                       s.get("selected_range") == [4, 8], s)
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_cancel.selection_mark_replaces_selection",
                       s.get("value") == "navishu"
                       and s.get("marked_range") == [4, 7]
                       and s.get("marked_utf16") == [4, 7], s)
            s = d.cmd("ime unmark").get("text_input") or {}
            self.check("ime_cancel.unmark_restores_text_and_selection",
                       s.get("value") == "navigate"
                       and s.get("selected_range") == [4, 8]
                       and s.get("marked_range") is None
                       and s.get("marked_utf16") is None, s)
            st = d.state()
            self.check("ime_cancel.unmark_restores_model_tool",
                       (st.get("audit") or {}).get("filter_form", {}).get("tool") == "navigate",
                       {"model_tool": (st.get("audit") or {}).get("filter_form")})

            d.cmd("ime select 4 8")
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_cancel.selection_mark_before_blur",
                       s.get("value") == "navishu", s)
            _, row_bounds = self.click_control(
                d, "audit-row-card-req_resume_01", 1280, 800,
                "ime_cancel.history_blur_row")
            st = d.state()
            th = st.get("theme") or {}
            audit = st.get("audit") or {}
            self.check("ime_cancel.history_blur_restores_selection_replaced_text",
                       th.get("text_input") is None and th.get("focused_field") is None
                       and (audit.get("filter_form") or {}).get("tool") == "navigate"
                       and audit.get("selected_id") == "req_resume_01",
                       {"row_bounds": row_bounds, "model_tool": audit.get("filter_form"),
                        "selected_id": audit.get("selected_id")})
            seq = st["model_meta"]["next_request_seq"]
            self.click_control(d, "audit-query", 1280, 800,
                               "ime_cancel.history_blur_then_query")
            st = d.state()
            reqs = self.requests_after(st, seq)
            query = next((r for r in reqs if r.get("kind") == "AuditQuery"), None)
            stats = next((r for r in reqs if r.get("kind") == "AuditStats"), None)
            query_params = (query or {}).get("params") or {}
            stats_params = (stats or {}).get("params") or {}
            self.check("ime_cancel.history_blur_then_query_only_confirmed_text",
                       bool(query) and bool(stats)
                       and query_params.get("tool") == "navigate"
                       and stats_params.get("tool") == "navigate"
                       and "shu" not in json.dumps(query_params, ensure_ascii=False),
                       {"requests": reqs,
                        "model_tool": (st.get("audit") or {}).get("filter_form")})

            d.cmd("focus audit-tool")
            d.cmd("key end")
            s = d.cmd("ime commit 书").get("text_input") or {}
            self.check("ime_cancel.history_commit_candidate_before_direct",
                       s.get("value") == "navigate书" and s.get("marked_range") is None, s)
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_cancel.history_direct_mark_before_query",
                       s.get("value") == "navigate书shu"
                       and s.get("marked_utf16") == [9, 12], s)
            st = d.state()
            seq = st["model_meta"]["next_request_seq"]
            self.click_control(d, "audit-query", 1280, 800,
                               "ime_cancel.history_direct_query")
            st = d.state()
            reqs = self.requests_after(st, seq)
            query = next((r for r in reqs if r.get("kind") == "AuditQuery"), None)
            stats = next((r for r in reqs if r.get("kind") == "AuditStats"), None)
            query_params = (query or {}).get("params") or {}
            stats_params = (stats or {}).get("params") or {}
            self.check("ime_cancel.history_direct_query_only_confirmed_text",
                       bool(query) and bool(stats)
                       and query_params.get("tool") == "navigate书"
                       and stats_params.get("tool") == "navigate书"
                       and "shu" not in json.dumps(query_params, ensure_ascii=False)
                       and (st.get("audit") or {}).get("filter_form", {}).get("tool") == "navigate书",
                       {"requests": reqs,
                        "model_tool": (st.get("audit") or {}).get("filter_form")})
            s = ti()
            self.check("ime_cancel.history_direct_query_clears_mark",
                       (s == {} or (s.get("value") == "navigate书"
                                    and s.get("marked_range") is None)), s)
        finally:
            d.quit()

        # Settings: blur-then-save keeps a committed candidate; direct save
        # restores the empty pre-composition text.
        d, _ = self.start_fixture(fixture, "settings", "ime-cancel-settings-blur")
        try:
            d.cmd("focus settings-allowed-hosts")
            s = d.cmd("ime commit 书").get("text_input") or {}
            self.check("ime_cancel.settings_commit_candidate_before_blur",
                       s.get("value") == "书", s)
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_cancel.settings_mark_before_blur",
                       s.get("field") == "settings-allowed-hosts"
                       and s.get("value") == "书shu"
                       and s.get("marked_utf16") == [1, 4], s)
            d.cmd("focus settings-allowed-origins")
            st = d.state()
            th = st.get("theme") or {}
            form = (st.get("settings") or {}).get("form") or {}
            self.check("ime_cancel.settings_blur_restores_committed_candidate",
                       form.get("allowed_hosts") == "书"
                       and (th.get("text_input") or {}).get("field") == "settings-allowed-origins",
                       {"allowed_hosts": form.get("allowed_hosts"),
                        "text_input": th.get("text_input")})
            seq = st["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-save", 1280, 800,
                                      "ime_cancel.settings_blur_then_save")
            st = d.state()
            update = latest_request(st, "SettingsUpdate")
            reqs = self.requests_after(st, seq)
            params = (update or {}).get("params") or {}
            self.check("ime_cancel.settings_blur_then_save_only_confirmed_text",
                       bool(reqs) and params.get("allowed_hosts") == ["书"]
                       and "shu" not in json.dumps(params, ensure_ascii=False),
                       {"requests": reqs, "allowed_hosts": params.get("allowed_hosts")})
        finally:
            d.quit()

        d, _ = self.start_fixture(fixture, "settings", "ime-cancel-settings-direct")
        try:
            d.cmd("focus settings-allowed-hosts")
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_cancel.settings_direct_mark_before_save",
                       s.get("field") == "settings-allowed-hosts"
                       and s.get("value") == "shu"
                       and s.get("marked_utf16") == [0, 3], s)
            st = d.state()
            seq = st["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-save", 1280, 800,
                                      "ime_cancel.settings_direct_save")
            st = d.state()
            reqs = self.requests_after(st, seq)
            update = latest_request(st, "SettingsUpdate")
            params = (update or {}).get("params") or {}
            form = (st.get("settings") or {}).get("form") or {}
            self.check("ime_cancel.settings_direct_save_only_confirmed_text",
                       bool(reqs) and params.get("allowed_hosts") == []
                       and form.get("allowed_hosts") == ""
                       and "shu" not in json.dumps(params, ensure_ascii=False),
                       {"requests": reqs, "allowed_hosts": params.get("allowed_hosts"),
                        "form_allowed_hosts": form.get("allowed_hosts")})
            th = st.get("theme") or {}
            s = th.get("text_input") or {}
            self.check("ime_cancel.settings_direct_save_clears_mark",
                       s == {} or (s.get("field") == "settings-allowed-hosts"
                                   and s.get("value") == ""
                                   and s.get("marked_range") is None), s)
        finally:
            d.quit()

        # Keys: blur-then-create restores the original domain list; direct
        # create keeps an explicitly committed extra domain.
        d, _ = self.start_fixture(fixture, "keys", "ime-cancel-keys-blur")
        try:
            d.cmd("focus key-domains")
            d.cmd("key end")
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_cancel.keys_mark_before_blur",
                       s.get("field") == "key-domains"
                       and s.get("value").endswith("*.internal.testshu")
                       and s.get("marked_utf16") == [37, 40], s)
            d.cmd("focus key-name")
            st = d.state()
            wizard = (st.get("keys") or {}).get("wizard") or {}
            self.check("ime_cancel.keys_blur_restores_original_domains",
                       wizard.get("allowed_domains") == "intranet.example.com, *.internal.test"
                       and ((st.get("theme") or {}).get("text_input") or {}).get("field") == "key-name",
                       {"allowed_domains": wizard.get("allowed_domains"),
                        "text_input": (st.get("theme") or {}).get("text_input")})
            seq = st["model_meta"]["next_request_seq"]
            self.click_control(d, "keys-create-submit", 1280, 800,
                               "ime_cancel.keys_blur_then_create")
            st = d.state()
            reqs = self.requests_after(st, seq)
            create = next((r for r in reqs if r.get("kind") == "KeyCreate"), None)
            params = (create or {}).get("params") or {}
            self.check("ime_cancel.keys_blur_then_create_only_confirmed_text",
                       bool(create)
                       and params.get("allowed_domains") == ["intranet.example.com", "*.internal.test"]
                       and "shu" not in json.dumps(params, ensure_ascii=False),
                       {"requests": reqs, "allowed_domains": params.get("allowed_domains")})
        finally:
            d.quit()

        d, _ = self.start_fixture(fixture, "keys", "ime-cancel-keys-direct")
        try:
            d.cmd("focus key-domains")
            d.cmd("key end")
            s = d.cmd("ime commit 额外.example").get("text_input") or {}
            self.check("ime_cancel.keys_commit_candidate_before_direct",
                       s.get("value") == "intranet.example.com, *.internal.test额外.example", s)
            s = d.cmd("ime mark shu").get("text_input") or {}
            self.check("ime_cancel.keys_direct_mark_before_create",
                       s.get("value") == "intranet.example.com, *.internal.test额外.exampleshu"
                       and s.get("marked_range") is not None, s)
            st = d.state()
            seq = st["model_meta"]["next_request_seq"]
            self.click_control(d, "keys-create-submit", 1280, 800,
                               "ime_cancel.keys_direct_create")
            st = d.state()
            reqs = self.requests_after(st, seq)
            create = next((r for r in reqs if r.get("kind") == "KeyCreate"), None)
            params = (create or {}).get("params") or {}
            wizard = (st.get("keys") or {}).get("wizard") or {}
            self.check("ime_cancel.keys_direct_create_only_confirmed_text",
                       bool(create)
                       and params.get("allowed_domains")
                       == ["intranet.example.com", "*.internal.test额外.example"]
                       and wizard.get("allowed_domains")
                       == "intranet.example.com, *.internal.test额外.example"
                       and "shu" not in json.dumps(params, ensure_ascii=False),
                       {"requests": reqs, "allowed_domains": params.get("allowed_domains"),
                        "wizard_domains": wizard.get("allowed_domains")})
        finally:
            d.quit()

    PPY51_PATHS = ("settings-port", "history-filter", "frp-external", "custom-host")
    PPY51_FOCUS = {
        "settings-port": "focus settings-port",
        "history-filter": "focus audit-tool",
        "frp-external": "focus-frp 0 host",
        "custom-host": "focus settings-host",
    }
    PPY51_FIELD = {
        "settings-port": "settings-port",
        "history-filter": "audit-tool",
        "frp-external": "frp-address-host-0",
        "custom-host": "settings-host",
    }
    PPY51_LONG_TEXT = "abcdefghijklmnopqrstuvwxyz0123456789" * 2
    PPY51_SEGMENT_TEXT = "https://example.com:8080/x-y_z"
    PPY51_DOUBLE_CLICK_TEXT = "ab-1.cd"

    @staticmethod
    def _ppy51_text_input(d):
        return ((d.state().get("theme") or {}).get("text_input") or {})

    @staticmethod
    def _ppy51_bounds(d, start_utf16, end_utf16):
        return (d.cmd("ime bounds %d %d" % (start_utf16, end_utf16)).get("bounds") or {})

    def _ppy51_start_path(self, fixture, kind, tag):
        screen = {
            "settings-port": "settings",
            "history-filter": "history",
            "frp-external": "overview",
            "custom-host": "settings",
        }[kind]
        d, _ = self.start_fixture(fixture, screen, "ppy51-%s-%s" % (tag, kind))
        if kind == "frp-external":
            d.nav("tunnel")
            d.cmd("frp-tab config")
        elif kind == "custom-host":
            host = self.scroll_workspace_to_control(d, "field-settings-host")
            if host:
                d.click((host["x0"] + host["x1"]) / 2.0,
                        (host["y0"] + host["y1"]) / 2.0)
            self.click_recorded(d, "settings-host-custom")
        return d

    def _ppy51_focus(self, d, kind):
        d.cmd(self.PPY51_FOCUS[kind])

    def _ppy51_reveal_geometry(self, d, width=1280, height=800):
        for _ in range(12):
            ti = self._ppy51_text_input(d)
            g = ti.get("geometry") or {}
            if not g:
                return {}
            sc = d.layout().get("scroll") or {}
            top = sc.get("top", 66.0)
            bottom = sc.get("bottom", float(height))
            if g.get("top", 0.0) >= top + 2.0 and g.get("bottom", 0.0) <= bottom - 2.0:
                return g
            if g.get("bottom", 0.0) > bottom - 2.0:
                d.scroll(width - 100.0, (top + bottom) / 2.0,
                         -(g["bottom"] - (bottom - 8.0)))
            else:
                d.scroll(width - 100.0, (top + bottom) / 2.0,
                         (top + 8.0) - g["top"])
        return (self._ppy51_text_input(d).get("geometry") or {})

    def _ppy51_boundary_x(self, d, index):
        return float(self._ppy51_bounds(d, index, index)["left"])

    def _ppy51_glyph_x(self, d, byte_index, frac=0.25):
        left = self._ppy51_boundary_x(d, byte_index)
        right = self._ppy51_boundary_x(d, byte_index + 1)
        return left + (right - left) * frac

    @staticmethod
    def _ppy51_pixel_at(image, width, height, x, y):
        pixel = image.get("pixel")
        if pixel is None:
            return None
        sx = image["width"] / float(width)
        sy = image["height"] / float(height)
        px = int(x * sx)
        py = int(y * sy)
        if px < 0 or py < 0 or px >= image["width"] or py >= image["height"]:
            return None
        return pixel(px, py)

    @staticmethod
    def _ppy51_count_color(image, width, height, target, x0, y0, x1, y1, tol=6):
        pixel = image.get("pixel")
        if pixel is None:
            return None, 0
        sx = image["width"] / float(width)
        sy = image["height"] / float(height)
        px0 = max(0, int(x0 * sx))
        px1 = min(image["width"], int(x1 * sx + 0.999))
        py0 = max(0, int(y0 * sy))
        py1 = min(image["height"], int(y1 * sy + 0.999))
        hits = total = 0
        for py in range(py0, py1):
            for px in range(px0, px1):
                total += 1
                c = pixel(px, py)
                if c is not None and close_rgb(c, target, tol):
                    hits += 1
        return hits, total

    @staticmethod
    def _ppy51_palette(state):
        theme = state.get("theme") or {}
        palette = theme.get("palette") or {}
        return {
            "surface": palette.get("surface", THEME["light"]["surface"]),
            "accent": palette.get("accent", THEME["light"]["accent"]),
            "accent_soft": palette.get("accent_soft", THEME["light"]["accent_soft"]),
        }

    def _ppy51_screenshot(self, self_out, d, name):
        shots_dir = self_out / "screenshots" / "ppy51"
        shots_dir.mkdir(parents=True, exist_ok=True)
        path = shots_dir / name
        d.shot(str(path))
        self.artifacts.setdefault("ppy51_screenshots", []).append(path.name)
        return path, load_image(path)

    def run_ppy51_blink(self, fixture):
        """PPY-51 5.1: 530ms bright/dark blink on all four input paths, focus/
        edit/activation resets, hidden caret while inactive, no timers/repaints
        after blur."""
        for kind in self.PPY51_PATHS:
            d = self._ppy51_start_path(fixture, kind, "blink")
            try:
                if kind == "custom-host":
                    d.type_text("127")
                self._ppy51_focus(d, kind)
                expected_field = self.PPY51_FIELD[kind]

                def snapshot():
                    st = d.state()
                    th = st.get("theme") or {}
                    return th, (th.get("text_input") or {})

                th, ti = snapshot()
                self.check("ppy51.blink.%s.focus_visible" % kind,
                           ti.get("field") == expected_field
                           and ti.get("caret_visible") is True,
                           {"field": ti.get("field"),
                            "caret_visible": ti.get("caret_visible")})
                d.tick(400)
                th, ti = snapshot()
                self.check("ppy51.blink.%s.visible_at_400ms" % kind,
                           ti.get("caret_visible") is True,
                           {"caret_visible": ti.get("caret_visible")})
                d.tick(130)
                th, ti = snapshot()
                geometry = ti.get("geometry") or {}
                hidden_ok = (ti.get("caret_visible") is False
                             and geometry.get("caret_bounds") is not None)
                if kind == "custom-host":
                    hi = d.layout().get("host_input") or {}
                    hidden_ok = (hidden_ok
                                 and hi.get("caret_visible") is False
                                 and hi.get("caret_bounds") is not None)
                self.check("ppy51.blink.%s.hidden_after_530ms" % kind,
                           hidden_ok,
                           {"caret_visible": ti.get("caret_visible"),
                            "caret_bounds": geometry.get("caret_bounds"),
                            "host_input": (d.layout().get("host_input")
                                           if kind == "custom-host" else None)})
                d.tick(530)
                th, ti = snapshot()
                visible_ok = ti.get("caret_visible") is True
                if kind == "custom-host":
                    hi = d.layout().get("host_input") or {}
                    visible_ok = visible_ok and hi.get("caret_visible") is True
                self.check("ppy51.blink.%s.visible_again_after_1060ms" % kind,
                           visible_ok,
                           {"caret_visible": ti.get("caret_visible")})
                d.tick(530)
                th, ti = snapshot()
                self.check("ppy51.blink.%s.dark_again_after_1590ms" % kind,
                           ti.get("caret_visible") is False,
                           {"caret_visible": ti.get("caret_visible")})
                before_value = ti.get("value", "")
                d.type_text("x")
                th, ti = snapshot()
                self.check("ppy51.blink.%s.typing_in_dark_immediately_visible" % kind,
                           ti.get("caret_visible") is True
                           and ti.get("value") == before_value + "x",
                           {"caret_visible": ti.get("caret_visible"),
                            "value": ti.get("value")})
                d.simulate_window_active(False)
                # Read layout before snapshotting render_count: the layout
                # command refreshes the window and therefore increments it.
                host_inactive = (d.layout().get("host_input") or {}
                                 if kind == "custom-host" else {})
                th, ti = snapshot()
                inactive_ok = ti.get("caret_visible") is False
                if kind == "custom-host":
                    inactive_ok = (inactive_ok
                                   and host_inactive.get("caret_visible") is False
                                   and host_inactive.get("caret_bounds") is not None)
                self.check("ppy51.blink.%s.window_inactive_hides" % kind,
                           inactive_ok,
                           {"caret_visible": ti.get("caret_visible")})
                render_before = th.get("render_count")
                d.tick(400)
                th2, ti2 = snapshot()
                self.check("ppy51.blink.%s.inactive_tick_stays_hidden_no_repaint" % kind,
                           ti2.get("caret_visible") is False
                           and th2.get("render_count") == render_before,
                           {"caret_visible": ti2.get("caret_visible"),
                            "render_before": render_before,
                            "render_after": th2.get("render_count")})
                d.simulate_window_active(True)
                th, ti = snapshot()
                self.check("ppy51.blink.%s.window_reactivated_resets_visible" % kind,
                           ti.get("caret_visible") is True,
                           {"caret_visible": ti.get("caret_visible")})
                blur_ws = {
                    "settings-port": "history",
                    "history-filter": "settings",
                    "frp-external": "settings",
                    "custom-host": "history",
                }[kind]
                d.nav(blur_ws)
                th, ti = snapshot()
                render_blur = th.get("render_count")
                d.tick(400)
                d.tick(400)
                d.tick(400)
                th2, ti2 = snapshot()
                self.check("ppy51.blink.%s.blur_ticks_no_caret_no_repaint" % kind,
                           th.get("text_input") is None
                           and th2.get("text_input") is None
                           and th2.get("render_count") == render_blur,
                           {"text_input_before": th.get("text_input"),
                            "render_before": render_blur,
                            "render_after": th2.get("render_count")})
            finally:
                d.quit()

    def run_ppy51_drag_selection(self, fixture):
        """PPY-51 5.2: mouse drag selection (incl. reverse, Shift+drag and
        edge auto-scroll) on all four input paths."""
        long = self.PPY51_LONG_TEXT
        for kind in self.PPY51_PATHS:
            d = self._ppy51_start_path(fixture, kind, "drag")
            try:
                self._ppy51_focus(d, kind)
                d.cmd("key cmd-a")
                d.type_text("abcdef")
                g = self._ppy51_reveal_geometry(d)
                self.check("ppy51.drag.%s.fixture_value_ready" % kind,
                           self._ppy51_text_input(d).get("value") == "abcdef"
                           and abs(g.get("scroll_x", 1.0)) <= 0.01,
                           {"geometry": g,
                            "value": self._ppy51_text_input(d).get("value")})
                xs = [self._ppy51_boundary_x(d, i) for i in range(7)]
                y = (g["top"] + g["bottom"]) / 2.0

                d.mousedown(xs[1] + 0.2, y, 1)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.mousedown_anchors_caret" % kind,
                           ti.get("selected_range") == [1, 1]
                           and ti.get("cursor_offset") == 1
                           and ti.get("value") == "abcdef",
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset")})
                d.dragmove(xs[4] + 0.2, y)
                ti = self._ppy51_text_input(d)
                geom = ti.get("geometry") or {}
                self.check("ppy51.drag.%s.drag_selects_forward" % kind,
                           ti.get("selected_range") == [1, 4]
                           and ti.get("cursor_offset") == 4
                           and ti.get("reversed") is False
                           and ti.get("caret_visible") is False
                           and geom.get("caret_bounds") is not None,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "reversed": ti.get("reversed"),
                            "caret_visible": ti.get("caret_visible")})
                d.mouseup(xs[4] + 0.2, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.release_keeps_selection" % kind,
                           ti.get("selected_range") == [1, 4]
                           and ti.get("cursor_offset") == 4
                           and ti.get("reversed") is False
                           and ti.get("caret_visible") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "caret_visible": ti.get("caret_visible")})

                d.mousedown(xs[5] - 0.25, y, 1, ("shift",))
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.shift_drag_keeps_anchor" % kind,
                           ti.get("selected_range") == [1, 5]
                           and ti.get("cursor_offset") == 5
                           and ti.get("reversed") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "reversed": ti.get("reversed")})
                d.dragmove(xs[3] + 0.2, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.shift_drag_extends_from_anchor" % kind,
                           ti.get("selected_range") == [1, 3]
                           and ti.get("cursor_offset") == 3
                           and ti.get("reversed") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "reversed": ti.get("reversed")})
                d.mouseup(xs[3] + 0.2, y)

                d.mousedown(xs[4] + 0.2, y, 1)
                d.dragmove(xs[1] + 0.2, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.crossing_anchor_reverses" % kind,
                           ti.get("selected_range") == [1, 4]
                           and ti.get("cursor_offset") == 1
                           and ti.get("reversed") is True
                           and ti.get("caret_visible") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "reversed": ti.get("reversed"),
                            "caret_visible": ti.get("caret_visible")})
                d.mouseup(xs[1] + 0.2, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.release_after_reverse_keeps_selection" % kind,
                           ti.get("selected_range") == [1, 4]
                           and ti.get("cursor_offset") == 1
                           and ti.get("reversed") is True,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "reversed": ti.get("reversed")})

                self._ppy51_focus(d, kind)
                d.cmd("key cmd-a")
                d.type_text(long)
                d.cmd("key home")
                g0 = self._ppy51_reveal_geometry(d)
                visible_width = g0.get("viewport_width", 0.0) - 1.0
                last_visible = len(long)
                for idx in range(len(long) + 1):
                    r = d.cmd("ime select %d %d" % (idx, idx))
                    gg = (r.get("text_input") or {}).get("geometry") or {}
                    x = (gg.get("cursor_x_raw", 0.0) - gg.get("left", 0.0)
                         + gg.get("scroll_x", 0.0))
                    if x > visible_width + 0.01:
                        last_visible = idx - 1
                        break
                d.cmd("ime select 0 0")
                g = self._ppy51_reveal_geometry(d)
                ti = self._ppy51_text_input(d)
                y = (g["top"] + g["bottom"]) / 2.0
                scroll_before = (ti.get("geometry") or {}).get("scroll_x", 0.0)
                self.check("ppy51.drag.%s.long_text_ready_for_edge_scroll" % kind,
                           ti.get("value") == long
                           and ti.get("selected_range") == [0, 0]
                           and ti.get("cursor_offset") == 0
                           and abs(scroll_before) <= 0.01
                           and 0 < last_visible < len(long),
                           {"last_visible": last_visible,
                            "scroll_before": scroll_before,
                            "geometry": g})
                outside_x = g["right"] + 30.0
                d.mousedown(g["left"] + 0.2, y, 1)
                d.dragmove(outside_x, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.outside_right_stops_at_visible_edge" % kind,
                           ti.get("selected_range") == [0, last_visible]
                           and ti.get("cursor_offset") == last_visible
                           and ti.get("reversed") is False
                           and ti.get("caret_visible") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "last_visible": last_visible})
                d.tick(50)
                ti = self._ppy51_text_input(d)
                step_cursor = ti.get("cursor_offset")
                step_scroll = (ti.get("geometry") or {}).get("scroll_x", 0.0)
                self.check("ppy51.drag.%s.edge_auto_scroll_advances" % kind,
                           isinstance(step_cursor, int)
                           and step_cursor > last_visible
                           and ti.get("selected_range") == [0, step_cursor]
                           and step_scroll > scroll_before + 0.001,
                           {"cursor_offset": step_cursor,
                            "scroll_before": scroll_before,
                            "scroll_after": step_scroll,
                            "selected_range": ti.get("selected_range")})
                cursor_now = step_cursor if isinstance(step_cursor, int) else last_visible
                for _ in range(len(long) + 5):
                    if cursor_now >= len(long):
                        break
                    d.tick(50)
                    ti = self._ppy51_text_input(d)
                    cursor_now = ti.get("cursor_offset", cursor_now)
                ti = self._ppy51_text_input(d)
                end_range = ti.get("selected_range")
                end_cursor = ti.get("cursor_offset")
                end_scroll = (ti.get("geometry") or {}).get("scroll_x", 0.0)
                self.check("ppy51.drag.%s.auto_scroll_reaches_text_end" % kind,
                           end_cursor == len(long)
                           and end_range == [0, len(long)]
                           and end_scroll > step_scroll,
                           {"cursor_offset": end_cursor,
                            "selected_range": end_range,
                            "scroll": end_scroll,
                            "expected_len": len(long)})
                d.tick(50)
                d.tick(50)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.auto_scroll_stops_at_end" % kind,
                           ti.get("cursor_offset") == end_cursor
                           and ti.get("selected_range") == end_range
                           and abs((ti.get("geometry") or {}).get("scroll_x", 0.0)
                                   - end_scroll) <= 0.001,
                           {"cursor_offset": ti.get("cursor_offset"),
                            "selected_range": ti.get("selected_range"),
                            "scroll": (ti.get("geometry") or {}).get("scroll_x")})
                d.mouseup(outside_x, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.drag.%s.release_outside_keeps_selection" % kind,
                           ti.get("cursor_offset") == end_cursor
                           and ti.get("selected_range") == end_range
                           and abs((ti.get("geometry") or {}).get("scroll_x", 0.0)
                                   - end_scroll) <= 0.001
                           and ti.get("value") == long,
                           {"cursor_offset": ti.get("cursor_offset"),
                            "selected_range": ti.get("selected_range"),
                            "scroll": (ti.get("geometry") or {}).get("scroll_x")})
            finally:
                d.quit()

    def run_ppy51_double_click(self, fixture):
        """PPY-51 5.3: double-click selects a segment, drag expands by whole
        segments, third click is a single click, Shift+double-click is normal."""
        text = self.PPY51_DOUBLE_CLICK_TEXT
        for kind in self.PPY51_PATHS:
            d = self._ppy51_start_path(fixture, kind, "dblclick")
            try:
                self._ppy51_focus(d, kind)
                d.cmd("key cmd-a")
                d.type_text(text)
                g = self._ppy51_reveal_geometry(d)
                xs = [self._ppy51_boundary_x(d, i) for i in range(len(text) + 1)]
                y = (g["top"] + g["bottom"]) / 2.0

                d.mousedown(self._ppy51_glyph_x(d, 1), y, 2)
                ti = self._ppy51_text_input(d)
                geom = ti.get("geometry") or {}
                self.check("ppy51.double_click.%s.selects_word_segment" % kind,
                           ti.get("value") == text
                           and ti.get("selected_range") == [0, 2]
                           and ti.get("cursor_offset") == 2
                           and ti.get("reversed") is False
                           and ti.get("caret_visible") is False
                           and geom.get("caret_bounds") is not None,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "reversed": ti.get("reversed"),
                            "caret_visible": ti.get("caret_visible")})
                d.mouseup(self._ppy51_glyph_x(d, 1), y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.double_click.%s.release_keeps_word_selection" % kind,
                           ti.get("selected_range") == [0, 2]
                           and ti.get("cursor_offset") == 2,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset")})

                x_d = self._ppy51_glyph_x(d, 6)
                x_b = self._ppy51_glyph_x(d, 1)
                d.mousedown(x_d, y, 2)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.double_click.%s.second_double_click_selects_other_word" % kind,
                           ti.get("selected_range") == [5, 7]
                           and ti.get("cursor_offset") == 7
                           and ti.get("reversed") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset")})
                d.dragmove(x_b, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.double_click.%s.drag_expands_by_whole_segments" % kind,
                           ti.get("selected_range") == [0, len(text)]
                           and ti.get("cursor_offset") == 0
                           and ti.get("reversed") is True,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset"),
                            "reversed": ti.get("reversed")})
                d.mouseup(x_b, y)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.double_click.%s.word_drag_release_keeps_selection" % kind,
                           ti.get("selected_range") == [0, len(text)]
                           and ti.get("cursor_offset") == 0
                           and ti.get("reversed") is True,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset")})

                x_a = self._ppy51_glyph_x(d, 0)
                d.mousedown(x_a, y, 3)
                ti = self._ppy51_text_input(d)
                self.check("ppy51.double_click.%s.third_click_is_single_click" % kind,
                           ti.get("selected_range") == [0, 0]
                           and ti.get("cursor_offset") == 0
                           and ti.get("reversed") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset")})
                d.mouseup(x_a, y)

                d.mousedown(self._ppy51_glyph_x(d, 1), y, 2, ("shift",))
                ti = self._ppy51_text_input(d)
                self.check("ppy51.double_click.%s.shift_double_click_is_normal" % kind,
                           ti.get("selected_range") == [0, 2]
                           and ti.get("cursor_offset") == 2,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset")})
                d.mouseup(self._ppy51_glyph_x(d, 1), y)

                if kind == "settings-port":
                    d.cmd("key cmd-a")
                    d.cmd("key backspace")
                    ti_empty = self._ppy51_text_input(d)
                    ge = ti_empty.get("geometry") or {}
                    ey = (ge.get("top", 0.0) + ge.get("bottom", 0.0)) / 2.0
                    d.mousedown(ge.get("left", 0.0) + 0.3, ey, 2)
                    d.mouseup(ge.get("left", 0.0) + 0.3, ey)
                    ti_after = self._ppy51_text_input(d)
                    self.check("ppy51.double_click.empty_field_does_nothing",
                               ti_after.get("value") == ""
                               and ti_after.get("selected_range") == [0, 0]
                               and ti_after.get("cursor_offset") == 0,
                               {"selected_range": ti_after.get("selected_range"),
                                "cursor_offset": ti_after.get("cursor_offset")})
            finally:
                d.quit()

    def run_ppy51_segment_keys(self, fixture):
        """PPY-51 5.4: Option+Arrow/Backspace/Delete segment movement and
        deletion (plus Cmd+Arrow line edges) on all four input paths."""
        value = self.PPY51_SEGMENT_TEXT
        trimmed_back = "https://example.com:8080/x-z"
        trimmed_delete = "https://example.com:8080/x-"
        for kind in self.PPY51_PATHS:
            d = self._ppy51_start_path(fixture, kind, "segment-keys")
            try:
                self._ppy51_focus(d, kind)
                d.cmd("key cmd-a")
                d.type_text(value)

                def key(k):
                    d.cmd("key " + k)
                    return self._ppy51_text_input(d)

                def expect(tag, ti, sel, cursor, expected_value=value, reversed_=False):
                    self.check("ppy51.segment.%s.%s" % (kind, tag),
                               ti.get("value") == expected_value
                               and ti.get("selected_range") == sel
                               and ti.get("cursor_offset") == cursor
                               and ti.get("reversed") is reversed_,
                               {"value": ti.get("value"),
                                "selected_range": ti.get("selected_range"),
                                "cursor_offset": ti.get("cursor_offset"),
                                "reversed": ti.get("reversed")})

                expect("option_left_from_end", key("alt-left"), [27, 27], 27)
                expect("option_left_adjacent_segment", key("alt-left"), [26, 26], 26)
                expect("option_right_to_segment_end", key("alt-right"), [27, 27], 27)
                expect("option_right_next_segment_end", key("alt-right"), [30, 30], 30)
                expect("option_left_again", key("alt-left"), [27, 27], 27)
                ti = key("shift-alt-right")
                self.check("ppy51.segment.%s.shift_option_right_extends" % kind,
                           ti.get("value") == value
                           and ti.get("selected_range") == [27, 30]
                           and ti.get("cursor_offset") == 30
                           and ti.get("reversed") is False,
                           {"selected_range": ti.get("selected_range"),
                            "cursor_offset": ti.get("cursor_offset")})
                expect("option_left_with_selection_collapses",
                       key("alt-left"), [27, 27], 27)
                expect("cmd_left_line_start", key("cmd-left"), [0, 0], 0)
                expect("cmd_right_line_end", key("cmd-right"), [30, 30], 30)

                d.cmd("key cmd-a")
                d.type_text(value)
                expect("delete_setup_option_left", key("alt-left"), [27, 27], 27)
                expect("delete_setup_right_one", key("right"), [28, 28], 28)
                expect("delete_setup_right_two", key("right"), [29, 29], 29)
                expect("option_backspace_mid_segment_deletes_to_boundary",
                       key("alt-backspace"), [27, 27], 27, trimmed_back)
                expect("option_delete_deletes_adjacent_segment",
                       key("alt-delete"), [27, 27], 27, trimmed_delete)

                d.cmd("key cmd-a")
                d.type_text(value)
                d.cmd("key cmd-a")
                expect("option_backspace_with_selection_only_deletes_selection",
                       key("alt-backspace"), [0, 0], 0, "")
                d.cmd("key cmd-a")
                d.type_text(value)
                d.cmd("key cmd-a")
                expect("option_delete_with_selection_only_deletes_selection",
                       key("alt-delete"), [0, 0], 0, "")
                if kind == "custom-host":
                    form = d.state()["settings"]["form"]
                    self.check("ppy51.segment.custom.host_mirror_in_sync",
                               form.get("host_cursor") == 0
                               and form.get("host_select_all") is False
                               and form.get("listen_host") == "",
                               {"host_cursor": form.get("host_cursor"),
                                "host_select_all": form.get("host_select_all"),
                                "listen_host": form.get("listen_host")})
            finally:
                d.quit()

    def run_ppy51_custom_host(self, fixture):
        """PPY-51 5.5: custom listen-host joins the shared overlay: box
        accent only on untouched first fill, inline selection/IME underline
        pixels, Cmd+A inline highlight keeping the model flag, and new mouse
        operations clearing select-all."""
        seed = "127.0.0.1"

        d = self._ppy51_start_path(fixture, "custom-host", "custom-first")
        try:
            d.theme("light")
            st = d.state()
            th = st.get("theme") or {}
            ti = th.get("text_input") or {}
            form = st["settings"]["form"]
            g = self._ppy51_reveal_geometry(d)
            y = (g["top"] + g["bottom"]) / 2.0
            self.check("ppy51.custom.first_fill_state",
                       form.get("listen_host_mode") == "custom"
                       and form.get("host_select_all") is True
                       and form.get("listen_host") == seed
                       and th.get("focused_field") == "settings-host"
                       and ti.get("selected_range") == [0, len(seed)]
                       and ti.get("caret_visible") is False,
                       {"form": form, "focused_field": th.get("focused_field"),
                        "selected_range": ti.get("selected_range")})
            pal = self._ppy51_palette(st)
            sel_rgb = blend(rgb_tuple(pal["surface"]), pal["accent"], 0.22)
            soft_rgb = rgb_tuple(pal["accent_soft"])
            surface_rgb = rgb_tuple(pal["surface"])
            accent_rgb = rgb_tuple(pal["accent"])
            sel_bounds = self._ppy51_bounds(d, 0, len(seed))
            path, image = self._ppy51_screenshot(self.out, d, "ppy51-custom-first-fill.png")
            if image["pixel"] is None:
                self.skip("ppy51.custom.first_fill_pixels",
                          "sips/PIL image decoder unavailable")
            else:
                soft_hits, total = self._ppy51_count_color(
                    image, 1280, 800, soft_rgb,
                    sel_bounds["left"], sel_bounds["top"],
                    sel_bounds["right"], sel_bounds["bottom"])
                blend_hits, _ = self._ppy51_count_color(
                    image, 1280, 800, sel_rgb,
                    sel_bounds["left"], sel_bounds["top"],
                    sel_bounds["right"], sel_bounds["bottom"])
                pad = self._ppy51_pixel_at(image, 1280, 800, g["left"] - 5.0, y)
                self.check("ppy51.custom.first_fill_box_accent_no_inline_highlight",
                           pad is not None and close_rgb(pad, soft_rgb, 4)
                           and soft_hits > 100 and blend_hits <= 8,
                           {"pad": pad, "soft_rgb": soft_rgb,
                            "soft_hits": soft_hits, "blend_hits": blend_hits,
                            "total": total, "path": path.name})

            d.cmd("key cmd-a")
            st = d.state()
            th = st.get("theme") or {}
            ti = th.get("text_input") or {}
            form = st["settings"]["form"]
            self.check("ppy51.custom.cmd_a_keeps_model_select_all",
                       form.get("host_select_all") is True
                       and ti.get("selected_range") == [0, len(seed)]
                       and ti.get("caret_visible") is False,
                       {"host_select_all": form.get("host_select_all"),
                        "selected_range": ti.get("selected_range")})
            sel_bounds = self._ppy51_bounds(d, 0, len(seed))
            path2, image2 = self._ppy51_screenshot(self.out, d, "ppy51-custom-cmd-a-inline.png")
            if image2["pixel"] is None:
                self.skip("ppy51.custom.cmd_a_pixels",
                          "sips/PIL image decoder unavailable")
            else:
                pad = self._ppy51_pixel_at(image2, 1280, 800, g["left"] - 5.0, y)
                blend_hits, total = self._ppy51_count_color(
                    image2, 1280, 800, sel_rgb,
                    sel_bounds["left"], sel_bounds["top"],
                    sel_bounds["right"], sel_bounds["bottom"])
                self.check("ppy51.custom.cmd_a_inline_highlight_without_box_accent",
                           pad is not None and close_rgb(pad, surface_rgb, 4)
                           and blend_hits > 200,
                           {"pad": pad, "surface_rgb": surface_rgb,
                            "blend_hits": blend_hits, "total": total,
                            "path": path2.name})

            xs = [self._ppy51_boundary_x(d, i) for i in range(len(seed) + 1)]
            d.mousedown(xs[4] + 0.2, y, 1, ("shift",))
            d.mouseup(xs[4] + 0.2, y)
            st = d.state()
            ti = st["theme"]["text_input"]
            form = st["settings"]["form"]
            self.check("ppy51.custom.shift_click_from_select_all_extends_and_clears",
                       form.get("host_select_all") is False
                       and ti.get("selected_range") == [0, 4]
                       and ti.get("cursor_offset") == 4
                       and ti.get("reversed") is False,
                       {"host_select_all": form.get("host_select_all"),
                        "selected_range": ti.get("selected_range"),
                        "cursor_offset": ti.get("cursor_offset")})
            d.mousedown(xs[2] + 0.2, y, 1)
            d.mouseup(xs[2] + 0.2, y)
            d.mousedown(xs[6] + 0.2, y, 1, ("shift",))
            st = d.state()
            ti = st["theme"]["text_input"]
            form = st["settings"]["form"]
            self.check("ppy51.custom.shift_click_extends_from_existing_anchor",
                       form.get("host_select_all") is False
                       and ti.get("selected_range") == [2, 6]
                       and ti.get("cursor_offset") == 6
                       and ti.get("reversed") is False,
                       {"host_select_all": form.get("host_select_all"),
                        "selected_range": ti.get("selected_range"),
                        "cursor_offset": ti.get("cursor_offset"),
                        "reversed": ti.get("reversed")})
            d.mouseup(xs[6] + 0.2, y)

            d.cmd("key cmd-a")
            d.type_text("hello")
            mark = d.cmd("ime mark pinyin").get("text_input") or {}
            self.check("ppy51.custom.ime_mark_state",
                       mark.get("value") == "hellopinyin"
                       and mark.get("marked_utf16") == [5, 11]
                       and mark.get("field") == "settings-host",
                       {"value": mark.get("value"),
                        "marked_utf16": mark.get("marked_utf16"),
                        "field": mark.get("field")})
            mb = self._ppy51_bounds(d, 5, 11)
            path3, image3 = self._ppy51_screenshot(self.out, d, "ppy51-custom-ime-underline.png")
            if image3["pixel"] is None:
                self.skip("ppy51.custom.ime_underline_pixels",
                          "sips/PIL image decoder unavailable")
            else:
                bottom_hits, bottom_total = self._ppy51_count_color(
                    image3, 1280, 800, accent_rgb,
                    mb["left"] + 2.0, mb["bottom"] - 2.0,
                    mb["right"] - 3.0, mb["bottom"] - 0.1, tol=8)
                above_hits, above_total = self._ppy51_count_color(
                    image3, 1280, 800, accent_rgb,
                    mb["left"] + 2.0, mb["bottom"] - 5.0,
                    mb["right"] - 3.0, mb["bottom"] - 3.0, tol=8)
                self.check("ppy51.custom.ime_underline_pixels",
                           bottom_hits >= 40 and above_hits <= 2,
                           {"bottom_hits": bottom_hits, "bottom_total": bottom_total,
                            "above_hits": above_hits, "above_total": above_total,
                            "accent_rgb": accent_rgb, "path": path3.name})
        finally:
            d.quit()

        d = self._ppy51_start_path(fixture, "custom-host", "custom-drag")
        try:
            d.theme("light")
            g = self._ppy51_reveal_geometry(d)
            y = (g["top"] + g["bottom"]) / 2.0
            xs = [self._ppy51_boundary_x(d, i) for i in range(len(seed) + 1)]
            d.mousedown(xs[1] + 0.2, y, 1)
            st = d.state()
            ti = st["theme"]["text_input"]
            form = st["settings"]["form"]
            self.check("ppy51.custom.drag_press_clears_select_all",
                       form.get("host_select_all") is False
                       and form.get("host_cursor") == 1
                       and ti.get("selected_range") == [1, 1],
                       {"host_select_all": form.get("host_select_all"),
                        "host_cursor": form.get("host_cursor"),
                        "selected_range": ti.get("selected_range")})
            d.dragmove(xs[4] + 0.2, y)
            st = d.state()
            ti = st["theme"]["text_input"]
            form = st["settings"]["form"]
            hi = d.layout().get("host_input") or {}
            self.check("ppy51.custom.drag_selects_and_mirrors_host_input",
                       form.get("host_select_all") is False
                       and form.get("host_cursor") == 4
                       and ti.get("selected_range") == [1, 4]
                       and ti.get("cursor_offset") == 4
                       and ti.get("caret_visible") is False
                       and hi.get("cursor") == 4
                       and hi.get("caret_visible") is False
                       and hi.get("caret_bounds") is not None,
                       {"form_host_cursor": form.get("host_cursor"),
                        "selected_range": ti.get("selected_range"),
                        "host_input": hi})
            d.mouseup(xs[4] + 0.2, y)
            st = d.state()
            ti = st["theme"]["text_input"]
            pal = self._ppy51_palette(st)
            sel_rgb = blend(rgb_tuple(pal["surface"]), pal["accent"], 0.22)
            surface_rgb = rgb_tuple(pal["surface"])
            sel_bounds = self._ppy51_bounds(d, 1, 4)
            path, image = self._ppy51_screenshot(self.out, d, "ppy51-custom-drag-selection.png")
            if image["pixel"] is None:
                self.skip("ppy51.custom.local_selection_pixels",
                          "sips/PIL image decoder unavailable")
            else:
                blend_hits, total = self._ppy51_count_color(
                    image, 1280, 800, sel_rgb,
                    sel_bounds["left"], sel_bounds["top"],
                    sel_bounds["right"], sel_bounds["bottom"])
                pad = self._ppy51_pixel_at(image, 1280, 800, g["left"] - 5.0, y)
                self.check("ppy51.custom.local_selection_highlight_pixels",
                           pad is not None and close_rgb(pad, surface_rgb, 4)
                           and blend_hits > 50,
                           {"pad": pad, "surface_rgb": surface_rgb,
                            "blend_hits": blend_hits, "total": total,
                            "path": path.name})
        finally:
            d.quit()

        d = self._ppy51_start_path(fixture, "custom-host", "custom-doubleclick")
        try:
            d.theme("light")
            g = self._ppy51_reveal_geometry(d)
            y = (g["top"] + g["bottom"]) / 2.0
            x = self._ppy51_glyph_x(d, 1)
            d.mousedown(x, y, 2)
            st = d.state()
            ti = st["theme"]["text_input"]
            form = st["settings"]["form"]
            self.check("ppy51.custom.double_click_selects_segment_and_clears_select_all",
                       form.get("host_select_all") is False
                       and form.get("host_cursor") == len(seed)
                       and ti.get("selected_range") == [0, len(seed)]
                       and ti.get("cursor_offset") == len(seed)
                       and ti.get("reversed") is False
                       and ti.get("caret_visible") is False,
                       {"host_select_all": form.get("host_select_all"),
                        "host_cursor": form.get("host_cursor"),
                        "selected_range": ti.get("selected_range"),
                        "cursor_offset": ti.get("cursor_offset")})
            d.mouseup(x, y)
            ti = self._ppy51_text_input(d)
            self.check("ppy51.custom.double_click_release_keeps_selection",
                       ti.get("selected_range") == [0, len(seed)]
                       and ti.get("cursor_offset") == len(seed),
                       {"selected_range": ti.get("selected_range"),
                        "cursor_offset": ti.get("cursor_offset")})
        finally:
            d.quit()

    def run_ppy61_frp_config_tab_order(self, fixture):
        """PPY-61: Tab/Shift+Tab traverse the Tunnel config fields and every
        external-address input in visual order; a Tab-reached address input
        accepts direct keys and IME composition without clicking it first."""
        fx = json.loads(Path(fixture).read_text(encoding="utf-8"))
        addresses = [
            {"id": "addr_1", "label": "入口一", "host": "a.example.com",
             "port": 7000, "enabled": True},
            {"id": "addr_2", "label": "入口二", "host": "b.example.com",
             "port": 7001, "enabled": True},
        ]
        fx["frp"]["draft"]["external_addresses"] = json.loads(json.dumps(addresses))
        fx["frp"]["applied"]["external_addresses"] = json.loads(json.dumps(addresses))
        fx_path = self.work / "ppy61-frp-config-tab-order.json"
        fx_path.write_text(json.dumps(fx, ensure_ascii=False), encoding="utf-8")

        d, _ = self.start_fixture(fx_path, "overview", "ppy61-frp-tab-order")
        try:
            d.nav("tunnel")
            d.cmd("frp-tab config")

            def focus_key():
                th = d.state().get("theme") or {}
                if th.get("frp_focused"):
                    return th["frp_focused"]
                if th.get("focused_field"):
                    return th["focused_field"]
                return (th.get("text_input") or {}).get("field")

            def text_input():
                return ((d.state().get("theme") or {}).get("text_input") or {})

            forward = [
                "frp-listen-host", "frp-listen-port", "frp-proxy-bind-host",
                "frp-allowed-ports", "frp-http-port", "frp-https-port",
                "frp-address-label-0", "frp-address-host-0", "frp-address-port-0",
                "frp-address-label-1", "frp-address-host-1", "frp-address-port-1",
                "tab:config", "frp-listen-host",
            ]
            got = []
            for _ in forward:
                d.cmd("key tab")
                got.append(focus_key())
            self.check("ppy61.config_tab_order.forward",
                       got == forward, {"got": got, "expected": forward})

            d.cmd("frp-tab config")
            backward = [
                "frp-address-port-1", "frp-address-host-1", "frp-address-label-1",
                "frp-address-port-0", "frp-address-host-0", "frp-address-label-0",
                "frp-https-port", "frp-http-port", "frp-allowed-ports",
                "frp-proxy-bind-host", "frp-listen-port", "frp-listen-host",
                "tab:config",
            ]
            got_back = []
            for _ in backward:
                d.cmd("key shift-tab")
                got_back.append(focus_key())
            self.check("ppy61.config_tab_order.backward",
                       got_back == backward, {"got": got_back, "expected": backward})

            # Tab into row 0 host: direct keys and IME composition both edit it.
            d.cmd("frp-tab config")
            for _ in range(8):
                d.cmd("key tab")
            ti = text_input()
            self.check("ppy61.address_input.tab_focus",
                       ti.get("field") == "frp-address-host-0"
                       and ti.get("value") == "a.example.com",
                       ti)
            d.cmd("key x")
            d.cmd("key y")
            ti = text_input()
            self.check("ppy61.address_input.direct_keys_after_tab",
                       ti.get("field") == "frp-address-host-0"
                       and ti.get("value") == "a.example.comxy",
                       ti)
            d.cmd("key left")
            d.cmd("key left")
            d.cmd("ime mark dian")
            ti = text_input()
            self.check("ppy61.address_input.ime_mark_after_tab",
                       ti.get("field") == "frp-address-host-0"
                       and ti.get("value") == "a.example.comdianxy"
                       and ti.get("marked_utf16") == [13, 17],
                       ti)
            d.cmd("ime commit 点")
            ti = text_input()
            self.check("ppy61.address_input.ime_commit_after_tab",
                       ti.get("field") == "frp-address-host-0"
                       and ti.get("value") == "a.example.com点xy"
                       and ti.get("marked_range") is None,
                       ti)

            # Tab continues to the next address row; its inputs are editable too.
            d.cmd("key tab")
            ti = text_input()
            self.check("ppy61.address_input.tab_next_widget",
                       ti.get("field") == "frp-address-port-0"
                       and ti.get("value") == "7000",
                       ti)
            d.type_text("9")
            ti = text_input()
            self.check("ppy61.address_input.text_input_after_tab",
                       ti.get("field") == "frp-address-port-0"
                       and ti.get("value") == "70009",
                       ti)
            d.cmd("key tab")
            ti = text_input()
            d.cmd("key q")
            ti = text_input()
            self.check("ppy61.address_input.second_row_editable",
                       ti.get("field") == "frp-address-label-1"
                       and ti.get("value") == "入口二q",
                       ti)
        finally:
            d.quit()

    def run_runtime_phase(self):
        if not self.args.egomcp or not self.args.ego_browser:
            self.skip("runtime.real_sidecar_theme_switch", "pass --egomcp and --ego-browser to enable")
            return
        env = self.fresh_env("runtime")
        env.update({
            "EGOMCP_BIN": str(Path(self.args.egomcp).resolve()),
            "EGOMCP_EGO_BROWSER_PATH": str(Path(self.args.ego_browser).resolve()),
        })
        log = self.out / "logs" / "runtime.stderr.log"
        log.parent.mkdir(parents=True, exist_ok=True)
        d = Driver(self.args.driver, env_extra=env, log_path=str(log))
        try:
            ready = False
            deadline = time.time() + 20
            st = None
            while time.time() < deadline:
                st = d.state()
                if st.get("initial_loaded") and (st.get("overview") or {}).get("status") and (st.get("settings") or {}).get("loaded"):
                    ready = True
                    break
                time.sleep(0.1)
            self.check("runtime.driver_ready", ready, {"initial_loaded": st.get("initial_loaded") if st else None})
            if not ready:
                return
            s0 = d.state()
            bi0 = s0.get("build_info") or {}
            self.check("runtime.build_info_and_ui_version",
                       bool(bi0.get("version")) and bi0.get("version") != "unknown"
                       and s0.get("ui_version") == bi0.get("version"),
                       {"build_info": bi0, "ui_version": s0.get("ui_version")})
            if getattr(self.args, "expect_build_version", ""):
                self.check("runtime.expected_build_version",
                           bi0.get("version") == self.args.expect_build_version,
                           {"version": bi0.get("version"),
                            "expected": self.args.expect_build_version})
            seq0 = s0["model_meta"]["next_request_seq"]
            ws0 = s0["workspace"]
            self.check("runtime.appearance_observer_registered",
                       (s0.get("theme") or {}).get("appearance_observer_registered") is True
                       and (s0.get("theme") or {}).get("appearance_notifications", 0) >= 1,
                       s0.get("theme"))
            d.theme("dark")
            s1 = d.state()
            d.theme("light")
            s2 = d.state()
            self.check("runtime.theme_switches_content", (s1.get("theme") or {}).get("mode") == "dark"
                       and (s2.get("theme") or {}).get("mode") == "light",
                       {"dark": s1.get("theme"), "light": s2.get("theme")})
            runtime_shots = self.out / "screenshots" / "runtime"
            runtime_shots.mkdir(parents=True, exist_ok=True)
            light_path = runtime_shots / "forced-light.png"
            d.shot(str(light_path))
            self.check_theme_pixels("runtime.forced_light_redrawn", light_path, "light")
            self.check("runtime.workspace_preserved", s1["workspace"] == ws0 and s2["workspace"] == ws0,
                       {"workspace": ws0})
            self.check("runtime.theme_switch_no_extra_ipc",
                       s2["model_meta"]["next_request_seq"] == seq0,
                       {"seq_before": seq0, "seq_after": s2["model_meta"]["next_request_seq"]})
            # Forced light must ignore simulated system appearance; switching
            # back to System follows the simulated value and subsequent changes.
            theme_before = s2.get("theme") or {}
            notifications_before = theme_before.get("appearance_notifications", 0)
            render_before = theme_before.get("render_count", 0)
            d.simulate("dark")
            s3 = d.state()
            th3 = s3.get("theme") or {}
            self.check("runtime.forced_light_ignores_simulated_dark",
                       th3.get("preference") == "light" and th3.get("mode") == "light"
                       and th3.get("system_mode") == "dark",
                       th3)
            self.check("runtime.simulated_dark_runs_platform_observer",
                       th3.get("appearance_notifications") == notifications_before + 1
                       and th3.get("appearance_observer_registered") is True,
                       {"before": theme_before, "after": th3})
            self.check("runtime.simulated_dark_triggers_redraw",
                       th3.get("render_count", 0) > render_before,
                       {"before": render_before, "after": th3.get("render_count")})
            forced_light_path = runtime_shots / "forced-light-after-dark.png"
            d.shot(str(forced_light_path))
            self.check_theme_pixels("runtime.forced_light_redrawn_after_dark", forced_light_path, "light")
            self.check("runtime.forced_light_after_dark_pixels_unchanged",
                       forced_light_path.read_bytes() == light_path.read_bytes(), {})
            n3 = th3.get("appearance_notifications", 0)
            r3 = th3.get("render_count", 0)
            d.theme("system")
            s4 = d.state()
            th4 = s4.get("theme") or {}
            self.check("runtime.system_preference_follows_simulated_dark",
                       th4.get("preference") == "system" and th4.get("mode") == "dark"
                       and th4.get("system_mode") == "dark"
                       and th4.get("appearance_notifications") == n3,
                       th4)
            self.check("runtime.system_switch_to_dark_redraws",
                       th4.get("render_count", 0) > r3,
                       {"before": r3, "after": th4.get("render_count")})
            dark_path = runtime_shots / "system-dark.png"
            d.shot(str(dark_path))
            self.check_theme_pixels("runtime.system_dark_redrawn", dark_path, "dark")
            self.check("runtime.system_dark_differs_from_forced_light",
                       dark_path.read_bytes() != forced_light_path.read_bytes(), {})
            r4 = th4.get("render_count", 0)
            d.simulate("light")
            s5 = d.state()
            th5 = s5.get("theme") or {}
            self.check("runtime.system_preference_follows_simulated_light",
                       th5.get("preference") == "system" and th5.get("mode") == "light"
                       and th5.get("system_mode") == "light",
                       th5)
            self.check("runtime.simulated_light_runs_platform_observer_and_redraw",
                       th5.get("appearance_notifications") == n3 + 1
                       and th5.get("render_count", 0) > r4,
                       {"before": th4, "after": th5})
            system_light_path = runtime_shots / "system-light.png"
            d.shot(str(system_light_path))
            self.check_theme_pixels("runtime.system_light_redrawn", system_light_path, "light")
            self.check("runtime.system_light_differs_from_system_dark",
                       system_light_path.read_bytes() != dark_path.read_bytes(), {})
            self.artifacts["runtime_screenshots"] = [
                light_path.name, forced_light_path.name, dark_path.name, system_light_path.name]
        finally:
            d.quit()

    def click_recorded(self, d, control, check_name=None, width=1280, height=800):
        """Click the center of a recorded control bound without restricting it
        to the page-content area (used for overlays/drawers/toasts)."""
        layout = d.layout()
        bounds = (layout.get("control_bounds") or {}).get(control)
        valid = bool(bounds and bounds.get("w", 0) > 0 and bounds.get("h", 0) > 0
                     and bounds["x0"] >= 0 and bounds["x1"] <= width + 0.5
                     and bounds["y0"] >= 0 and bounds["y1"] <= height + 0.5)
        if check_name:
            self.check(check_name + ".actual_bounds_visible", valid,
                       {"control": control, "bounds": bounds})
        if not valid:
            return None, bounds
        result = d.click((bounds["x0"] + bounds["x1"]) / 2.0,
                         (bounds["y0"] + bounds["y1"]) / 2.0)
        return result, bounds

    def dismiss_toasts(self, d, width=1280, height=800):
        """Dismiss visible floating notification toasts (top-right overlay)
        when a test needs an unobstructed view of workspace controls."""
        for _ in range(4):
            st = d.state()
            toasts = (st.get("notifications") or {}).get("toasts") or []
            if not toasts:
                break
            self.click_recorded(d, "toast-dismiss-%d" % toasts[0], None,
                                width=width, height=height)

    def run_overview_responsive_layouts(self, fixture, stress):
        """PPY-54: two service cards share one row at >=1000px with equal
        heights and equal-height dividers; below 1000px they stack vertically.
        MCP and FRP footer metrics stay inside their cells at every width."""
        cases = [
            (720, 800, fixture, "normal"),
            (720, 720, fixture, "normal"),
            (760, 800, fixture, "normal"),
            (800, 800, fixture, "normal"),
            (900, 800, fixture, "normal"),
            (924, 800, fixture, "normal"),
            (925, 800, fixture, "normal"),
            (999, 800, fixture, "normal"),
            (1000, 800, fixture, "normal"),
            (1100, 720, fixture, "normal"),
            (1280, 800, fixture, "normal"),
            (720, 800, stress, "stress"),
            (800, 800, stress, "stress"),
            (900, 800, stress, "stress"),
            (999, 800, stress, "stress"),
            (1000, 800, stress, "stress"),
            (1280, 800, stress, "stress"),
        ]
        mcp_keys = ["sessions", "approvals", "calls", "avg"]
        frp_keys = ["online", "registered", "connections"]
        for W, H, fx, kind in cases:
            tag = "overview-responsive-%s-%dx%d" % (kind, W, H)
            d, _ = self.start_fixture(fx, "overview", tag, width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                layout = d.layout()
                controls = layout.get("control_bounds") or {}
                prefix = "responsive.overview.%s.%dx%d" % (kind, W, H)
                self.check(prefix + ".window_size_honored",
                           st.get("window_size") == {"width": W, "height": H}
                           and st.get("workspace") == "Overview",
                           {"window_size": st.get("window_size"), "workspace": st.get("workspace")})
                mcp_card = controls.get("overview-service-card-mcp")
                frp_card = controls.get("overview-service-card-frp")
                mcp_div = controls.get("overview-service-mcp-divider")
                frp_div = controls.get("overview-service-frp-divider")
                for name, box in (("mcp_card", mcp_card), ("frp_card", frp_card)):
                    self.check(prefix + ".%s_in_window" % name,
                               bool(box) and box["x0"] >= 208.0 - 0.5
                               and box["x1"] <= W - 6.0 + 0.5
                               and box["y0"] >= 66.0 - 0.5
                               and box["y1"] <= H - 6.0 + 0.5
                               and box["w"] >= 200.0 and box["h"] >= 140.0,
                               {"bounds": box})
                for name, div, card in (("mcp", mcp_div, mcp_card), ("frp", frp_div, frp_card)):
                    self.check(prefix + ".%s_divider_inside_card" % name,
                               bool(div) and bool(card)
                               and div["x0"] >= card["x0"] - 0.5
                               and div["x1"] <= card["x1"] + 0.5
                               and div["y0"] >= card["y0"]
                               and div["y1"] <= card["y1"]
                               and 0.5 <= (div["y1"] - div["y0"]) <= 2.0
                               and 55.0 <= (card["y1"] - div["y0"]) <= 80.0,
                               {"divider": div, "card": card})
                if bool(mcp_card) and bool(frp_card):
                    if W < 1000:
                        self.check(prefix + ".service_cards_stacked",
                                   frp_card["y0"] >= mcp_card["y1"] - 0.5
                                   and abs(mcp_card["x0"] - frp_card["x0"]) <= 0.5
                                   and abs(mcp_card["w"] - frp_card["w"]) <= 0.5,
                                   {"mcp": mcp_card, "frp": frp_card})
                    else:
                        self.check(prefix + ".service_cards_side_by_side",
                                   mcp_card["x1"] <= frp_card["x0"] - 8.0
                                   and abs(mcp_card["y0"] - frp_card["y0"]) <= 0.5
                                   and abs(mcp_card["h"] - frp_card["h"]) <= 0.5
                                   and abs(mcp_card["w"] - frp_card["w"]) <= 1.0,
                                   {"mcp": mcp_card, "frp": frp_card})
                        self.check(prefix + ".dividers_equal_height",
                                   bool(mcp_div) and bool(frp_div)
                                   and abs(mcp_div["y0"] - frp_div["y0"]) <= 0.5
                                   and abs(mcp_div["y1"] - frp_div["y1"]) <= 0.5,
                                   {"mcp_divider": mcp_div, "frp_divider": frp_div})
                for key in mcp_keys:
                    c = controls.get("overview-metric-" + key)
                    v = controls.get("overview-metric-" + key + "-value")
                    h = controls.get("overview-metric-" + key + "-helper")
                    self.check(prefix + ".mcp_metric_in_footer." + key,
                               bool(c) and bool(mcp_card) and bool(mcp_div)
                               and c["x0"] >= mcp_card["x0"] - 0.5
                               and c["x1"] <= mcp_card["x1"] + 0.5
                               and c["y0"] >= mcp_div["y0"] - 0.5
                               and c["y1"] <= mcp_card["y1"] + 0.5
                               and c["w"] >= 40.0,
                               {"bounds": c, "divider": mcp_div, "card": mcp_card})
                    self.check(prefix + ".mcp_metric_value_inside_cell." + key,
                               bool(v) and bool(c)
                               and v["x0"] >= c["x0"] - 0.5
                               and v["x1"] <= c["x1"] + 0.5
                               and v["y0"] >= c["y0"] - 0.5
                               and v["y1"] <= c["y1"] + 0.5,
                               {"bounds": v, "cell": c})
                    if key in ("calls", "avg"):
                        self.check(prefix + ".mcp_metric_helper_inside_cell." + key,
                                   bool(h) and bool(c)
                                   and h["x0"] >= c["x0"] - 0.5
                                   and h["x1"] <= c["x1"] + 0.5
                                   and h["y0"] >= c["y0"] - 0.5
                                   and h["y1"] <= c["y1"] + 0.5,
                                   {"bounds": h, "cell": c})
                for key in frp_keys:
                    c = controls.get("overview-frp-metric-" + key)
                    v = controls.get("overview-frp-metric-" + key + "-value")
                    self.check(prefix + ".frp_metric_in_footer." + key,
                               bool(c) and bool(frp_card) and bool(frp_div)
                               and c["x0"] >= frp_card["x0"] - 0.5
                               and c["x1"] <= frp_card["x1"] + 0.5
                               and c["y0"] >= frp_div["y0"] - 0.5
                               and c["y1"] <= frp_card["y1"] + 0.5
                               and c["w"] >= 40.0,
                               {"bounds": c, "divider": frp_div, "card": frp_card})
                    self.check(prefix + ".frp_metric_value_inside_cell." + key,
                               bool(v) and bool(c)
                               and v["x0"] >= c["x0"] - 0.5
                               and v["x1"] <= c["x1"] + 0.5
                               and v["y0"] >= c["y0"] - 0.5
                               and v["y1"] <= c["y1"] + 0.5,
                               {"bounds": v, "cell": c})
                out = {}
                for k, b in controls.items():
                    scroll_child = is_overview_scroll_child(k)
                    x_bad = b["x1"] > W + 0.5 or b["x0"] < -0.5
                    y_bad = (not scroll_child) and (b["y1"] > H + 0.5 or b["y0"] < -0.5)
                    if x_bad or y_bad:
                        out[k] = b
                self.check(prefix + ".no_cropped_recorded_controls", not out,
                           {"out_of_window": out})
            finally:
                d.quit()

    def run_settings_layout(self, fixture, stress):
        """Settings 「监听模式与接入配置」 layout: uniform mode cards, two-half
        listen row (address+port left, external URL right) aligned with the
        whitelist fields at >=900px, stacked narrow layout below 900px, no
        legacy quick-host chips, and custom dropdown state alignment."""
        cases = [
            (1280, 800, fixture, "normal"),
            (1100, 800, fixture, "normal"),
            (900, 800, fixture, "normal"),
            (899, 800, fixture, "normal"),
            (820, 800, fixture, "normal"),
            (760, 800, fixture, "normal"),
            (720, 800, fixture, "normal"),
            (720, 720, fixture, "normal"),
            (1280, 800, stress, "stress"),
            (900, 800, stress, "stress"),
            (720, 800, stress, "stress"),
        ]
        modes = ["loopback", "vpn", "reverse_proxy", "dev_plaintext"]
        shots_dir = self.out / "screenshots" / "settings"
        shots_dir.mkdir(parents=True, exist_ok=True)
        for W, H, fx, kind in cases:
            tag = "settings-layout-%s-%dx%d" % (kind, W, H)
            d, _ = self.start_fixture(fx, "settings", tag, width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                lay = d.layout()
                cb = lay.get("control_bounds") or {}
                prefix = "settings.layout.%s.%dx%d" % (kind, W, H)
                cards = [cb.get("net-mode-" + m) for m in modes]
                self.check(prefix + ".mode_cards_uniform_height",
                           all(cards) and max(c["h"] for c in cards) - min(c["h"] for c in cards) <= 0.5
                           and all(100.0 <= c["h"] <= 130.0 for c in cards)
                           and all(c["x0"] >= 208.0 and c["x1"] <= W - 6.0 + 0.5 for c in cards),
                           {"cards": cards})
                if all(cards):
                    if W >= 1100:
                        self.check(prefix + ".mode_cards_single_row",
                                   all(abs(c["y0"] - cards[0]["y0"]) <= 0.5 for c in cards),
                                   {"cards": cards})
                    else:
                        self.check(prefix + ".mode_cards_2x2",
                                   abs(cards[0]["y0"] - cards[1]["y0"]) <= 0.5
                                   and abs(cards[2]["y0"] - cards[3]["y0"]) <= 0.5
                                   and cards[2]["y0"] > cards[0]["y0"] + 1.0
                                   and abs(cards[0]["x0"] - cards[2]["x0"]) <= 0.5
                                   and abs(cards[1]["x0"] - cards[3]["x0"]) <= 0.5,
                                   {"cards": cards})
                row = cb.get("settings-listen-row")
                host = cb.get("field-settings-host")
                port = cb.get("field-settings-port")
                ext = cb.get("field-settings-external-url")
                wh = cb.get("settings-whitelist-row")
                hosts = cb.get("field-settings-allowed-hosts")
                origins = cb.get("field-settings-allowed-origins")
                form = st["settings"]["form"]
                self.check(prefix + ".host_select_default",
                           form["listen_host_mode"] == "preset"
                           and form["listen_host"] == "127.0.0.1"
                           and form["custom_listen_host"] is None
                           and form["listen_host_dropdown_open"] is False
                           and bool(host) and host["w"] > 0 and host["h"] > 0,
                           {"form": form, "host": host})
                legacy_ids = ("settings-host-loopback", "settings-host-v4-any",
                              "settings-host-v6-any", "settings-host-custom",
                              "settings-host-dropdown-panel")
                legacy_present = {k: cb.get(k) for k in legacy_ids if cb.get(k)}
                self.check(prefix + ".host_quick_chips_removed",
                           not legacy_present, {"present": legacy_present})
                panel = cb.get("settings-config-panel")
                desc = cb.get("settings-config-description")
                self.check(prefix + ".config_description_inside_panel",
                           bool(panel) and bool(desc)
                           and desc["x0"] >= panel["x0"] + 14.5
                           and desc["x1"] <= panel["x1"] - 14.5
                           and desc["y0"] >= panel["y0"] + 14.0
                           and desc["y1"] <= panel["y1"]
                           and desc["x1"] <= W - 6.0 + 0.5,
                           {"panel": panel, "desc": desc})
                if W <= 720:
                    self.check(prefix + ".config_description_wraps_narrow",
                               bool(panel) and bool(desc)
                               and desc["w"] <= panel["w"] - 30.0
                               and desc["h"] >= 28.0,
                               {"panel": panel, "desc": desc})
                if kind == "normal" and (W, H) == (720, 800):
                    p = shots_dir / "720x800-settings-config-wrapped.png"
                    shot = d.shot(str(p))
                    self.check(prefix + ".config_wrapped_screenshot_dims",
                               shot.get("dims") == [W * 2, H * 2], shot)
                    self.artifacts.setdefault("settings_screenshots", []).append(p.name)
                if W >= 900:
                    self.check(prefix + ".listen_row_two_halves_aligned",
                               bool(row) and bool(host) and bool(port) and bool(ext)
                               and bool(hosts) and bool(origins)
                               and abs(host["y0"] - port["y0"]) <= 0.5
                               and abs(host["y0"] - ext["y0"]) <= 16.0
                               and host["x1"] <= port["x0"] - 4.0
                               and port["x1"] <= ext["x0"] - 4.0
                               and abs(host["x0"] - hosts["x0"]) <= 0.5
                               and abs(port["x1"] - hosts["x1"]) <= 1.0
                               and abs(ext["x0"] - origins["x0"]) <= 0.5
                               and abs(ext["x1"] - origins["x1"]) <= 1.0
                               and ext["w"] <= (row["w"] - 12.0) / 2.0 + 1.0
                               and abs(host["x0"] - row["x0"]) <= 0.5
                               and abs(ext["x1"] - row["x1"]) <= 1.0,
                               {"row": row, "host": host, "port": port,
                                "external": ext, "hosts": hosts, "origins": origins})
                else:
                    self.check(prefix + ".listen_row_stacked_narrow",
                               bool(row) and bool(host) and bool(port) and bool(ext)
                               and abs(host["y0"] - port["y0"]) <= 0.5
                               and host["x1"] <= port["x0"] - 4.0
                               and abs(host["x0"] - row["x0"]) <= 0.5
                               and abs(port["x1"] - row["x1"]) <= 1.0
                               and ext["y0"] > host["y1"] + 1.0
                               and abs(ext["x0"] - row["x0"]) <= 0.5
                               and abs(ext["x1"] - row["x1"]) <= 1.0,
                               {"row": row, "host": host, "port": port,
                                "external": ext})
                wrapped_whitelist = bool(hosts) and bool(origins) and origins["y0"] > hosts["y1"] + 1.0
                self.check(prefix + ".whitelist_wrap_threshold_900",
                           bool(hosts) and bool(origins)
                           and wrapped_whitelist == (W < 900),
                           {"wrapped": wrapped_whitelist, "expected_wrapped": W < 900,
                            "hosts": hosts, "origins": origins})
                if wrapped_whitelist:
                    self.check(prefix + ".whitelist_fields_wrap_aligned",
                               bool(wh) and abs(hosts["x0"] - wh["x0"]) <= 0.5
                               and abs(origins["x0"] - wh["x0"]) <= 0.5
                               and hosts["x1"] >= wh["x1"] - 2.0
                               and origins["x1"] >= wh["x1"] - 2.0
                               and abs(hosts["h"] - origins["h"]) <= 0.5,
                               {"row": wh, "hosts": hosts, "origins": origins})
                else:
                    self.check(prefix + ".whitelist_fields_equal_side_by_side",
                               bool(wh) and bool(hosts) and bool(origins)
                               and abs(hosts["y0"] - origins["y0"]) <= 0.5
                               and abs(hosts["w"] - origins["w"]) <= 1.0
                               and abs(hosts["h"] - origins["h"]) <= 0.5
                               and abs(hosts["x0"] - wh["x0"]) <= 0.5
                               and abs(origins["x1"] - wh["x1"]) <= 0.5
                               and hosts["x1"] <= origins["x0"] - 4.0,
                               {"row": wh, "hosts": hosts, "origins": origins})
                # Custom mode keeps the same alignment and controls stay usable.
                if kind == "normal" and (W, H) in ((1280, 800), (1100, 800),
                                                   (900, 800), (899, 800),
                                                   (720, 800)):
                    hb = self.scroll_workspace_to_control(d, "field-settings-host", W, H)
                    self.check(prefix + ".host_select_reachable",
                               bool(hb) and hb["w"] > 0 and hb["h"] > 0, {"bounds": hb})
                    if hb:
                        d.click((hb["x0"] + hb["x1"]) / 2.0,
                                (hb["y0"] + hb["y1"]) / 2.0)
                        st_open = d.state()
                        cb_open = d.layout().get("control_bounds") or {}
                        option_ids = ["settings-host-loopback", "settings-host-v4-any",
                                      "settings-host-v6-any", "settings-host-custom"]
                        opts = [cb_open.get(k) for k in option_ids]
                        self.check(prefix + ".host_dropdown_opens_with_four_options",
                                   st_open["settings"]["form"]["listen_host_dropdown_open"] is True
                                   and all(bool(o) and o["w"] > 0
                                           and 0 <= o["x0"] and o["x1"] <= W + 0.5
                                           and 66.0 <= o["y0"] and o["y1"] <= H - 6.0 + 0.5
                                           for o in opts)
                                   and all(opts[i]["y1"] <= opts[i + 1]["y0"] + 0.5
                                           for i in range(len(opts) - 1)),
                                   {"open": st_open["settings"]["form"]["listen_host_dropdown_open"],
                                    "options": {k: cb_open.get(k) for k in option_ids}})
                        if all(opts):
                            self.click_recorded(d, "settings-host-custom",
                                                prefix + ".select_custom_option")
                        st_c = d.state()
                        fc = st_c["settings"]["form"]
                        self.check(prefix + ".custom_mode_seeded_and_select_all",
                                   fc["listen_host_mode"] == "custom"
                                   and fc["listen_host"] == "127.0.0.1"
                                   and fc["custom_listen_host"] == "127.0.0.1"
                                   and fc["host_select_all"] is True
                                   and fc["listen_host_dropdown_open"] is False,
                                   {"form": fc})
                        lay_c = d.layout()
                        cb_c = lay_c.get("control_bounds") or {}
                        host_c = cb_c.get("field-settings-host")
                        port_c = cb_c.get("field-settings-port")
                        ext_c = cb_c.get("field-settings-external-url")
                        hosts_c = cb_c.get("field-settings-allowed-hosts")
                        origins_c = cb_c.get("field-settings-allowed-origins")
                        toggle_c = cb_c.get("settings-host-dropdown-toggle")
                        input_c = cb_c.get("settings-host-custom-input")
                        hints_c = (st_c.get("theme") or {}).get("icon_hints") or {}
                        self.check(prefix + ".custom_mode_controls_present",
                                   bool(host_c) and bool(toggle_c) and bool(input_c)
                                   and 20.0 <= toggle_c["w"] <= 32.0
                                   and 20.0 <= toggle_c["h"] <= 32.0
                                   and hints_c.get("settings-host-dropdown-toggle") == "选择监听地址"
                                   and input_c["w"] > 0 and input_c["h"] > 0,
                                   {"host": host_c, "toggle": toggle_c,
                                    "input": input_c,
                                    "hint": hints_c.get("settings-host-dropdown-toggle")})
                        if W >= 900:
                            self.check(prefix + ".custom_listen_row_aligned",
                                       bool(host_c) and bool(port_c) and bool(ext_c)
                                       and bool(hosts_c) and bool(origins_c)
                                       and abs(host_c["y0"] - port_c["y0"]) <= 0.5
                                       and abs(host_c["y0"] - ext_c["y0"]) <= 16.0
                                       and host_c["x1"] <= port_c["x0"] - 4.0
                                       and port_c["x1"] <= ext_c["x0"] - 4.0
                                       and abs(host_c["x0"] - hosts_c["x0"]) <= 0.5
                                       and abs(port_c["x1"] - hosts_c["x1"]) <= 1.0
                                       and abs(ext_c["x0"] - origins_c["x0"]) <= 0.5
                                       and abs(ext_c["x1"] - origins_c["x1"]) <= 1.0,
                                       {"host": host_c, "port": port_c, "external": ext_c,
                                        "hosts": hosts_c, "origins": origins_c})
                        else:
                            self.check(prefix + ".custom_listen_row_stacked",
                                       bool(host_c) and bool(port_c) and bool(ext_c)
                                       and abs(host_c["y0"] - port_c["y0"]) <= 0.5
                                       and host_c["x1"] <= port_c["x0"] - 4.0
                                       and ext_c["y0"] > host_c["y1"] + 1.0,
                                       {"host": host_c, "port": port_c, "external": ext_c})
                        if kind == "normal" and (W, H) == (1280, 800):
                            p = shots_dir / "1280x800-settings-host-custom.png"
                            shot = d.shot(str(p))
                            self.check(prefix + ".custom_mode_screenshot_dims",
                                       shot.get("dims") == [W * 2, H * 2], shot)
                            self.artifacts.setdefault("settings_screenshots", []).append(p.name)
            finally:
                d.quit()

    def run_ppy53_settings_controls(self, fixture):
        """PPY-53: listen-address dropdown (preset matching on load/save,
        custom echo/draft/select-all/validation), address-switch field
        preservation, mode-switch sync, save-failure retention and the
        suggestion apply icon button."""
        fix = json.loads(Path(fixture).read_text(encoding="utf-8"))
        base_settings = json.loads(json.dumps(fix["settings"]["settings"]))
        W, H = 1280, 800
        prefix = "ppy53.settings"
        preserve_keys = ("listen_port", "external_url", "allowed_hosts",
                         "allowed_origins", "network_mode",
                         "dev_allow_plaintext_remote")

        def make_settings(**overrides):
            obj = json.loads(json.dumps(base_settings))
            obj.update(overrides)
            return obj

        def payload(settings, url, listen_addr):
            return {"settings": settings, "url": url, "listen_addr": listen_addr,
                    "local_url": url}

        d, _ = self.start_fixture(fixture, "settings", "ppy53-settings")
        try:
            d.theme("light")

            def open_preset_dropdown(name):
                b = self.scroll_workspace_to_control(d, "field-settings-host", W, H)
                valid = bool(b and b["w"] > 0 and b["h"] > 0)
                self.check(prefix + "." + name + ".host_field_visible", valid,
                           {"bounds": b})
                if valid:
                    d.click((b["x0"] + b["x1"]) / 2.0,
                            (b["y0"] + b["y1"]) / 2.0)
                st = d.state()
                self.check(prefix + "." + name + ".dropdown_opened",
                           st["settings"]["form"]["listen_host_mode"] == "preset"
                           and st["settings"]["form"]["listen_host_dropdown_open"] is True,
                           {"form": st["settings"]["form"]})
                return st

            def open_custom_dropdown(name):
                self.scroll_workspace_to_control(d, "field-settings-host", W, H)
                self.click_recorded(d, "settings-host-dropdown-toggle",
                                    prefix + "." + name + ".toggle")
                st = d.state()
                self.check(prefix + "." + name + ".dropdown_opened",
                           st["settings"]["form"]["listen_host_mode"] == "custom"
                           and st["settings"]["form"]["listen_host_dropdown_open"] is True,
                           {"form": st["settings"]["form"]})
                return st

            def choose(option_id, name):
                self.click_recorded(d, option_id, prefix + "." + name + ".pick")
                return d.state()["settings"]["form"]

            def dismiss():
                self.dismiss_toasts(d, W, H)

            def click_mode(mode, name):
                self.scroll_workspace_to_control(d, "net-mode-" + mode, W, H)
                self.click_control(d, "net-mode-" + mode, W, H,
                                   prefix + "." + name)
                return d.state()["settings"]["form"]

            # ---- Initial load: preset dropdown, no chips, no suggestion yet ----
            st = d.state()
            form = st["settings"]["form"]
            self.check(prefix + ".initial_load_preset_echo",
                       form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "127.0.0.1"
                       and form["custom_listen_host"] is None
                       and form["host_select_all"] is False
                       and form["listen_host_dropdown_open"] is False,
                       {"form": form})
            cb = d.layout().get("control_bounds") or {}
            legacy = {k: cb.get(k) for k in
                      ("settings-host-loopback", "settings-host-v4-any",
                       "settings-host-v6-any", "settings-host-custom",
                       "settings-apply-url-suggestions")}
            self.check(prefix + ".no_inline_chips_and_suggestion_hidden_without_url",
                       all(v is None for v in legacy.values()),
                       {"legacy": legacy})
            st = open_preset_dropdown("open_initial")
            cb = d.layout().get("control_bounds") or {}
            option_ids = ["settings-host-loopback", "settings-host-v4-any",
                          "settings-host-v6-any", "settings-host-custom"]
            opts = [cb.get(k) for k in option_ids]
            self.check(prefix + ".dropdown_has_ordered_four_options",
                       bool(cb.get("settings-host-dropdown-panel"))
                       and all(bool(o) and o["w"] > 0 and o["h"] > 0
                               and o["x0"] >= 208.0 and o["x1"] <= W - 6.0 + 0.5
                               and o["y0"] >= 66.0 and o["y1"] <= H - 6.0 + 0.5
                               for o in opts)
                       and all(opts[i]["y0"] < opts[i + 1]["y0"]
                               for i in range(3)),
                       {"panel": cb.get("settings-host-dropdown-panel"),
                        "options": {k: cb.get(k) for k in option_ids}})
            d.cmd("key escape")
            st = d.state()
            self.check(prefix + ".escape_closes_dropdown",
                       st["settings"]["form"]["listen_host_dropdown_open"] is False
                       and st["settings"]["form"]["listen_host_mode"] == "preset",
                       {"form": st["settings"]["form"]})

            # ---- First switch to custom: seed preset + select-all overwrite ----
            open_preset_dropdown("open_for_custom")
            form = choose("settings-host-custom", "select_custom_first")
            st = d.state()
            self.check(prefix + ".custom_first_switch_seeds_preset_select_all",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "127.0.0.1"
                       and form["custom_listen_host"] == "127.0.0.1"
                       and form["host_select_all"] is True
                       and form["listen_host_dropdown_open"] is False
                       and (st.get("theme") or {}).get("focused_field") == "settings-host",
                       {"form": form, "focused": (st.get("theme") or {}).get("focused_field")})
            d.type_text("192.168.1.8")
            st = d.state()
            form = st["settings"]["form"]
            cb = d.layout().get("control_bounds") or {}
            hints = (st.get("theme") or {}).get("icon_hints") or {}
            toggle = cb.get("settings-host-dropdown-toggle")
            self.check(prefix + ".select_all_first_typing_replaces_seed",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "192.168.1.8"
                       and form["custom_listen_host"] == "192.168.1.8"
                       and form["host_select_all"] is False,
                       {"form": form})
            self.check(prefix + ".custom_controls_icon_and_hint",
                       bool(cb.get("settings-host-custom-input"))
                       and bool(toggle) and 20.0 <= toggle["w"] <= 32.0
                       and 20.0 <= toggle["h"] <= 32.0
                       and hints.get("settings-host-dropdown-toggle") == "选择监听地址",
                       {"input": cb.get("settings-host-custom-input"),
                        "toggle": toggle,
                        "hint": hints.get("settings-host-dropdown-toggle")})
            snapshot = {k: form[k] for k in preserve_keys}

            # ---- Custom draft B retained across preset switch; empty draft too ----
            open_custom_dropdown("open_from_custom")
            form = choose("settings-host-loopback", "preset_from_custom")
            self.check(prefix + ".preset_keeps_draft_and_unrelated_fields",
                       form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "127.0.0.1"
                       and form["custom_listen_host"] == "192.168.1.8"
                       and form["host_select_all"] is False
                       and all(form[k] == snapshot[k] for k in preserve_keys),
                       {"form": form, "snapshot": snapshot})
            open_preset_dropdown("open_restore_custom")
            form = choose("settings-host-custom", "restore_custom_b")
            st = d.state()
            self.check(prefix + ".custom_draft_b_restored_and_focused",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "192.168.1.8"
                       and form["custom_listen_host"] == "192.168.1.8"
                       and form["host_select_all"] is False
                       and all(form[k] == snapshot[k] for k in preserve_keys)
                       and (st.get("theme") or {}).get("focused_field") == "settings-host",
                       {"form": form, "focused": (st.get("theme") or {}).get("focused_field")})
            d.cmd("key backspace")
            form = d.state()["settings"]["form"]
            self.check(prefix + ".custom_draft_edit_updates_both_buffers",
                       form["listen_host"] == "192.168.1."
                       and form["custom_listen_host"] == "192.168.1."
                       and form["listen_host_mode"] == "custom",
                       {"form": form})
            d.type_text("9")
            form = d.state()["settings"]["form"]
            self.check(prefix + ".custom_append_keeps_custom_mode",
                       form["listen_host"] == "192.168.1.9"
                       and form["custom_listen_host"] == "192.168.1.9",
                       {"form": form})
            for _ in range(24):
                if d.state()["settings"]["form"]["listen_host"] == "":
                    break
                d.cmd("key backspace")
            form = d.state()["settings"]["form"]
            self.check(prefix + ".custom_empty_draft_recorded",
                       form["listen_host"] == ""
                       and form["custom_listen_host"] == ""
                       and form["listen_host_mode"] == "custom",
                       {"form": form})
            open_custom_dropdown("open_from_empty_custom")
            form = choose("settings-host-loopback", "preset_after_empty")
            self.check(prefix + ".preset_keeps_empty_draft",
                       form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "127.0.0.1"
                       and form["custom_listen_host"] == ""
                       and form["host_select_all"] is False,
                       {"form": form})
            open_preset_dropdown("open_empty_draft_custom")
            form = choose("settings-host-custom", "restore_empty_custom")
            self.check(prefix + ".empty_custom_draft_restored",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == ""
                       and form["custom_listen_host"] == ""
                       and form["host_select_all"] is False,
                       {"form": form})

            # ---- Typing a preset value stays custom; invalid/empty blocks save ----
            d.type_text("127.0.0.1")
            form = d.state()["settings"]["form"]
            self.check(prefix + ".typed_preset_value_stays_custom",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "127.0.0.1"
                       and form["custom_listen_host"] == "127.0.0.1",
                       {"form": form})
            for _ in range(12):
                if d.state()["settings"]["form"]["listen_host"] == "":
                    break
                d.cmd("key backspace")
            d.type_text("bad")
            st = d.state()
            reqs_before = len(st["model_meta"]["requests"])
            self.check(prefix + ".invalid_custom_ip_detected",
                       st["settings"]["form"]["listen_host"] == "bad"
                       and "invalid_listen_host" in
                       (st["settings"].get("validation_error") or ""),
                       {"form": st["settings"]["form"],
                        "validation_error": st["settings"].get("validation_error")})
            self.click_header_control(d, "settings-save", W, H,
                                      prefix + ".save_invalid_custom")
            st = d.state()
            self.check(prefix + ".invalid_custom_blocks_save_and_keeps_input",
                       len(st["model_meta"]["requests"]) == reqs_before
                       and st["settings"]["form"]["listen_host"] == "bad"
                       and st["settings"]["form"]["listen_host_mode"] == "custom"
                       and "invalid_listen_host" in (st["settings"].get("error") or ""),
                       {"form": st["settings"]["form"],
                        "error": st["settings"].get("error"),
                        "requests_before": reqs_before,
                        "requests_after": len(st["model_meta"]["requests"])})
            dismiss()
            open_custom_dropdown("open_after_invalid")
            form = choose("settings-host-loopback", "preset_hides_bad_draft")
            st = d.state()
            self.check(prefix + ".hidden_invalid_draft_does_not_block_preset",
                       form["listen_host"] == "127.0.0.1"
                       and form["listen_host_mode"] == "preset"
                       and form["custom_listen_host"] == "bad"
                       and st["settings"].get("validation_error") is None
                       and st["settings"]["preview"]["local_url"] ==
                       "http://127.0.0.1:38999/mcp",
                       {"form": form,
                        "validation_error": st["settings"].get("validation_error"),
                        "preview": st["settings"].get("preview")})

            # Save preset succeeds -> reload keeps preset and drops old draft.
            seq_before = st["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-save", W, H,
                                      prefix + ".save_preset")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            update = next((r for r in reqs if r.get("kind") == "SettingsUpdate"), None)
            params = (update or {}).get("params") or {}
            self.check(prefix + ".save_preset_payload_uses_preset_host",
                       bool(update) and params.get("listen_host") == "127.0.0.1"
                       and params.get("listen_port") == 38999
                       and params.get("network_mode") == "loopback",
                       {"params": params})
            if update:
                saved = make_settings(
                    listen_host="127.0.0.1", listen_port=38999,
                    network_mode="loopback", external_url="",
                    allowed_hosts=[], allowed_origins=[])
                d.respond(update["seq"], payload(
                    saved, "http://127.0.0.1:38999/mcp", "127.0.0.1:38999"))
            st = d.state()
            form = st["settings"]["form"]
            self.check(prefix + ".preset_save_reload_restores_preset_only",
                       form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "127.0.0.1"
                       and form["custom_listen_host"] is None
                       and st["settings"]["current"]["listen_host"] == "127.0.0.1"
                       and st["settings"].get("error") is None
                       and "已保存并生效" in (st["settings"].get("last_result") or ""),
                       {"form": form,
                        "current": st["settings"]["current"],
                        "last_result": st["settings"].get("last_result"),
                        "error": st["settings"].get("error")})
            dismiss()

            # ---- Incompatible mode (0.0.0.0 under loopback) blocks save ----
            open_preset_dropdown("open_for_incompatible")
            form = choose("settings-host-v4-any", "pick_wildcard_in_loopback")
            st = d.state()
            reqs_before = len(st["model_meta"]["requests"])
            self.check(prefix + ".incompatible_mode_validation",
                       form["listen_host"] == "0.0.0.0"
                       and form["listen_host_mode"] == "preset"
                       and "plaintext_remote_forbidden" in
                       (st["settings"].get("validation_error") or ""),
                       {"form": form,
                        "validation_error": st["settings"].get("validation_error")})
            self.click_header_control(d, "settings-save", W, H,
                                      prefix + ".save_incompatible")
            st = d.state()
            self.check(prefix + ".incompatible_mode_blocks_save",
                       len(st["model_meta"]["requests"]) == reqs_before
                       and st["settings"]["form"]["listen_host"] == "0.0.0.0",
                       {"requests_before": reqs_before,
                        "requests_after": len(st["model_meta"]["requests"]),
                        "form": st["settings"]["form"]})
            dismiss()
            open_preset_dropdown("open_after_incompatible")
            choose("settings-host-loopback", "reset_after_incompatible")

            # ---- Empty custom IP blocks save ----
            open_preset_dropdown("open_for_empty_ip")
            choose("settings-host-custom", "select_custom_empty_check")
            for _ in range(14):
                if d.state()["settings"]["form"]["listen_host"] == "":
                    break
                d.cmd("key backspace")
            st = d.state()
            reqs_before = len(st["model_meta"]["requests"])
            self.check(prefix + ".empty_custom_ip_validation",
                       st["settings"]["form"]["listen_host"] == ""
                       and st["settings"]["form"]["listen_host_mode"] == "custom"
                       and "invalid_listen_host" in
                       (st["settings"].get("validation_error") or ""),
                       {"form": st["settings"]["form"],
                        "validation_error": st["settings"].get("validation_error")})
            self.click_header_control(d, "settings-save", W, H,
                                      prefix + ".save_empty_custom_ip")
            st = d.state()
            self.check(prefix + ".empty_custom_ip_blocks_save",
                       len(st["model_meta"]["requests"]) == reqs_before
                       and st["settings"]["form"]["listen_host"] == "",
                       {"requests_before": reqs_before,
                        "requests_after": len(st["model_meta"]["requests"])})
            dismiss()
            open_custom_dropdown("open_after_empty_ip")
            choose("settings-host-loopback", "reset_after_empty_ip")

            # ---- Suggestion icon button: appears with URL, tooltip/aria hint,
            #      merges preserving manual entries, idempotent, no auto-save ----
            d.cmd("focus settings-external-url")
            d.type_text("https://mcp.example.test/mcp")
            st = d.state()
            self.check(prefix + ".external_url_preview_suggestions",
                       st["settings"]["form"]["external_url"] ==
                       "https://mcp.example.test/mcp"
                       and st["settings"]["preview"]["host_suggestion"] ==
                       "mcp.example.test"
                       and st["settings"]["preview"]["origin_suggestion"] ==
                       "https://mcp.example.test",
                       {"preview": st["settings"].get("preview")})
            d.cmd("focus settings-allowed-hosts")
            d.type_text("existing.test")
            b = self.scroll_workspace_to_control(
                d, "settings-apply-url-suggestions", W, H)
            st = d.state()
            cb = d.layout().get("control_bounds") or {}
            hints = (st.get("theme") or {}).get("icon_hints") or {}
            self.check(prefix + ".suggestion_icon_button_small_with_accessible_hint",
                       bool(b) and 20.0 <= b["w"] <= 32.0
                       and 20.0 <= b["h"] <= 32.0
                       and hints.get("settings-apply-url-suggestions") ==
                       "应用 URL 建议到白名单"
                       and "settings-apply-url-suggestions" in cb,
                       {"bounds": b,
                        "hint": hints.get("settings-apply-url-suggestions")})
            seq_before = st["model_meta"]["next_request_seq"]
            self.click_recorded(d, "settings-apply-url-suggestions",
                                prefix + ".apply_url_suggestions_click")
            st = d.state()
            self.check(prefix + ".suggestion_merge_preserves_manual_entries_no_autosave",
                       st["settings"]["form"]["allowed_hosts"] ==
                       "existing.test, mcp.example.test"
                       and st["settings"]["form"]["allowed_origins"] ==
                       "https://mcp.example.test"
                       and st["model_meta"]["next_request_seq"] == seq_before,
                       {"form": st["settings"]["form"],
                        "seq_before": seq_before,
                        "seq_after": st["model_meta"]["next_request_seq"]})
            dismiss()
            b = self.scroll_workspace_to_control(
                d, "settings-apply-url-suggestions", W, H)
            self.click_recorded(d, "settings-apply-url-suggestions",
                                prefix + ".apply_url_suggestions_again")
            st = d.state()
            self.check(prefix + ".suggestion_merge_idempotent_no_autosave",
                       st["settings"]["form"]["allowed_hosts"] ==
                       "existing.test, mcp.example.test"
                       and st["settings"]["form"]["allowed_origins"] ==
                       "https://mcp.example.test"
                       and st["model_meta"]["next_request_seq"] == seq_before,
                       {"form": st["settings"]["form"],
                        "seq_before": seq_before,
                        "seq_after": st["model_meta"]["next_request_seq"]})

            # ---- Address switch preserves port/URL/whitelists/mode/plaintext ----
            snapshot = {k: st["settings"]["form"][k] for k in preserve_keys}
            open_preset_dropdown("open_for_preserve")
            form = choose("settings-host-custom", "preserve_to_custom_empty")
            self.check(prefix + ".switch_to_custom_preserves_fields",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == ""
                       and all(form[k] == snapshot[k] for k in preserve_keys),
                       {"form": form, "snapshot": snapshot})
            d.type_text("192.168.1.8")
            form = d.state()["settings"]["form"]
            self.check(prefix + ".typing_custom_preserves_fields",
                       form["listen_host"] == "192.168.1.8"
                       and all(form[k] == snapshot[k] for k in preserve_keys),
                       {"form": form, "snapshot": snapshot})
            open_custom_dropdown("open_preserve_preset")
            form = choose("settings-host-loopback", "preserve_to_preset")
            self.check(prefix + ".switch_to_preset_preserves_fields",
                       form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "127.0.0.1"
                       and all(form[k] == snapshot[k] for k in preserve_keys),
                       {"form": form, "snapshot": snapshot})
            open_preset_dropdown("open_preserve_custom_back")
            form = choose("settings-host-custom", "preserve_to_custom_again")
            self.check(prefix + ".switch_back_custom_preserves_fields",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "192.168.1.8"
                       and all(form[k] == snapshot[k] for k in preserve_keys),
                       {"form": form, "snapshot": snapshot})

            # ---- Mode switch keeps original linkage and syncs dropdown ----
            form = click_mode("vpn", "mode_vpn_custom_host")
            self.check(prefix + ".mode_switch_custom_host_sync",
                       form["network_mode"] == "vpn"
                       and form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "192.168.1.8"
                       and form["custom_listen_host"] == "192.168.1.8"
                       and form["external_url"] == ""
                       and form["allowed_hosts"] == "192.168.1.8:38999"
                       and form["allowed_origins"] == "",
                       {"form": form})
            form = click_mode("loopback", "mode_loopback_sync")
            self.check(prefix + ".mode_switch_loopback_sync_preset",
                       form["network_mode"] == "loopback"
                       and form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "127.0.0.1"
                       and form["custom_listen_host"] == "192.168.1.8",
                       {"form": form})
            form = click_mode("vpn", "mode_vpn_from_preset")
            self.check(prefix + ".mode_switch_preset_auto_wildcard",
                       form["network_mode"] == "vpn"
                       and form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "0.0.0.0",
                       {"form": form})
            form = click_mode("loopback", "mode_loopback_again")
            self.check(prefix + ".mode_switch_loopback_again",
                       form["network_mode"] == "loopback"
                       and form["listen_host_mode"] == "preset"
                       and form["listen_host"] == "127.0.0.1",
                       {"form": form})

            # ---- Save failure keeps input + prior effective config; retry wins ----
            click_mode("vpn", "mode_vpn_before_save")
            open_preset_dropdown("open_before_save")
            form = choose("settings-host-custom", "custom_before_save")
            self.check(prefix + ".custom_host_before_save",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "192.168.1.8"
                       and form["network_mode"] == "vpn"
                       and form["listen_port"] == "38999",
                       {"form": form})
            before_save = d.state()["settings"]
            seq_before = d.state()["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-save", W, H,
                                      prefix + ".save_attempt")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            update = next((r for r in reqs if r.get("kind") == "SettingsUpdate"), None)
            params = (update or {}).get("params") or {}
            self.check(prefix + ".save_request_payload_custom_vpn",
                       bool(update)
                       and params.get("listen_host") == "192.168.1.8"
                       and params.get("listen_port") == 38999
                       and params.get("network_mode") == "vpn"
                       and params.get("dev_allow_plaintext_remote") is False,
                       {"params": params})
            if update:
                d.respond_error(update["seq"], "listen_failed",
                                "listen tcp 192.168.1.8:38999: bind: address already in use")
            st = d.state()
            form = st["settings"]["form"]
            self.check(prefix + ".save_failure_keeps_input_and_effective_config",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "192.168.1.8"
                       and form["custom_listen_host"] == "192.168.1.8"
                       and form["network_mode"] == "vpn"
                       and form["listen_port"] == "38999"
                       and "listen_failed" in (st["settings"].get("error") or "")
                       and "address already in use" in (st["settings"].get("error") or "")
                       and st["settings"]["current"]["listen_host"] ==
                       before_save["current"]["listen_host"]
                       and st["settings"]["effective_url"] ==
                       before_save["effective_url"],
                       {"form": form,
                        "error": st["settings"].get("error"),
                        "current": st["settings"]["current"],
                        "effective_url": st["settings"]["effective_url"],
                        "before_current": before_save["current"],
                        "before_effective": before_save["effective_url"]})
            dismiss()
            seq_before = st["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-save", W, H,
                                      prefix + ".save_retry")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            update2 = next((r for r in reqs if r.get("kind") == "SettingsUpdate"), None)
            self.check(prefix + ".save_retry_payload_still_custom_vpn",
                       bool(update2)
                       and (update2.get("params") or {}).get("listen_host") ==
                       "192.168.1.8"
                       and (update2.get("params") or {}).get("network_mode") == "vpn",
                       {"params": (update2 or {}).get("params")})
            if update2:
                saved = make_settings(
                    listen_host="192.168.1.8", listen_port=38999,
                    network_mode="vpn", external_url="",
                    allowed_hosts=["192.168.1.8:38999"], allowed_origins=[])
                d.respond(update2["seq"], payload(
                    saved, "http://192.168.1.8:38999/mcp",
                    "192.168.1.8:38999"))
            st = d.state()
            form = st["settings"]["form"]
            self.check(prefix + ".save_success_echoes_custom_ip_editable",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "192.168.1.8"
                       and form["custom_listen_host"] == "192.168.1.8"
                       and form["network_mode"] == "vpn"
                       and st["settings"]["current"]["listen_host"] == "192.168.1.8"
                       and st["settings"]["effective_url"] ==
                       "http://192.168.1.8:38999/mcp"
                       and st["settings"].get("error") is None
                       and "已保存并生效" in (st["settings"].get("last_result") or ""),
                       {"form": form,
                        "current": st["settings"]["current"],
                        "effective_url": st["settings"]["effective_url"],
                        "last_result": st["settings"].get("last_result"),
                        "error": st["settings"].get("error")})
            dismiss()

            # ---- Load custom IP echo (::1) stays custom and editable ----
            seq_before = d.state()["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-refresh", W, H,
                                      prefix + ".reload_custom_ip")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            get_req = next((r for r in reqs if r.get("kind") == "SettingsGet"), None)
            self.check(prefix + ".reload_sends_settings_get", bool(get_req),
                       {"kinds": [r.get("kind") for r in reqs]})
            if get_req:
                loaded = make_settings(
                    listen_host="::1", listen_port=38471,
                    network_mode="loopback", external_url="",
                    allowed_hosts=[], allowed_origins=[])
                d.respond(get_req["seq"], payload(
                    loaded, "http://[::1]:38471/mcp", "[::1]:38471"))
            st = d.state()
            form = st["settings"]["form"]
            cb = d.layout().get("control_bounds") or {}
            hints = (st.get("theme") or {}).get("icon_hints") or {}
            self.check(prefix + ".load_custom_ip_auto_selects_custom_echo",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "::1"
                       and form["custom_listen_host"] == "::1"
                       and form["host_select_all"] is False
                       and bool(cb.get("settings-host-custom-input"))
                       and bool(cb.get("settings-host-dropdown-toggle"))
                       and hints.get("settings-host-dropdown-toggle") == "选择监听地址"
                       and st["settings"]["preview"]["local_url"] ==
                       "http://[::1]:38471/mcp",
                       {"form": form,
                        "custom_input": cb.get("settings-host-custom-input"),
                        "toggle": cb.get("settings-host-dropdown-toggle"),
                        "preview": st["settings"].get("preview")})
        finally:
            d.quit()

    def run_ppy53_ipv6_900_acceptance(self, fixture):
        """PPY-53 regression: at 900px window width, entering a complete IPv6
        custom listen address keeps the input single-line at the same height
        as the port/external URL controls, keeps both columns aligned, scrolls
        horizontally with a visible caret while editing, preserves the full
        value through cursor movement and save, and echoes the saved IP."""
        fix = json.loads(Path(fixture).read_text(encoding="utf-8"))
        base_settings = json.loads(json.dumps(fix["settings"]["settings"]))
        FULL = "2001:0db8:85a3:0000:0000:8a2e:0370:7334"
        W, H = 900, 800
        prefix = "ppy53.ipv6-900"

        def make_settings(**overrides):
            obj = json.loads(json.dumps(base_settings))
            obj.update(overrides)
            return obj

        def payload(settings, url, listen_addr):
            return {"settings": settings, "url": url, "listen_addr": listen_addr,
                    "local_url": url}

        d, _ = self.start_fixture(fixture, "settings", "ppy53-ipv6-900",
                                  width=W, height=H)
        try:
            d.theme("light")

            # VPN mode accepts a non-loopback IPv6 listen host for save echo.
            self.scroll_workspace_to_control(d, "net-mode-vpn", W, H)
            self.click_control(d, "net-mode-vpn", W, H, prefix + ".mode_vpn")
            form = d.state()["settings"]["form"]
            self.check(prefix + ".mode_vpn_preset_ready",
                       form["network_mode"] == "vpn"
                       and form["listen_host"] == "0.0.0.0"
                       and form["listen_host_mode"] == "preset",
                       {"form": form})

            # Open the dropdown and switch to custom via the menu option.
            host = self.scroll_workspace_to_control(
                d, "field-settings-host", W, H)
            self.check(prefix + ".host_control_visible",
                       bool(host) and host["w"] > 0 and host["h"] > 0,
                       {"bounds": host})
            if host:
                d.click((host["x0"] + host["x1"]) / 2.0,
                        (host["y0"] + host["y1"]) / 2.0)
            st = d.state()
            self.check(prefix + ".dropdown_opened",
                       st["settings"]["form"]["listen_host_dropdown_open"] is True,
                       {"form": st["settings"]["form"]})
            self.click_recorded(d, "settings-host-custom",
                                prefix + ".choose_custom", W, H)
            st = d.state()
            form = st["settings"]["form"]
            self.check(prefix + ".custom_seeded_select_all_focused",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == "0.0.0.0"
                       and form["custom_listen_host"] == "0.0.0.0"
                       and form["host_select_all"] is True
                       and form["host_cursor"] == len("0.0.0.0")
                       and (st.get("theme") or {}).get("focused_field") == "settings-host",
                       {"form": form,
                        "focused": (st.get("theme") or {}).get("focused_field")})

            # Type the complete 39-char IPv6 address; it must stay intact.
            d.type_text(FULL)
            st = d.state()
            form = st["settings"]["form"]
            lay = d.layout()
            cb = lay.get("control_bounds") or {}
            hi = lay.get("host_input") or {}
            self.check(prefix + ".full_ipv6_preserved_in_form",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == FULL
                       and form["custom_listen_host"] == FULL
                       and form["host_select_all"] is False
                       and form["host_cursor"] == len(FULL)
                       and st["settings"].get("validation_error") is None
                       and st["settings"]["preview"]["local_url"] ==
                       "http://[%s]:38999/mcp" % FULL,
                       {"form": form,
                        "validation_error": st["settings"].get("validation_error"),
                        "preview": st["settings"].get("preview")})

            row = cb.get("settings-listen-row")
            host_b = cb.get("field-settings-host")
            inp = cb.get("settings-host-custom-input")
            toggle = cb.get("settings-host-dropdown-toggle")
            port = cb.get("field-settings-port")
            ext = cb.get("field-settings-external-url")
            wh = cb.get("settings-whitelist-row")
            hosts = cb.get("field-settings-allowed-hosts")
            origins = cb.get("field-settings-allowed-origins")
            heights = [b["h"] for b in (host_b, inp, port, ext) if b]
            self.check(prefix + ".controls_equal_height_single_line",
                       bool(row) and bool(host_b) and bool(inp) and bool(port)
                       and bool(ext) and len(heights) == 4
                       and max(heights) - min(heights) <= 0.5
                       and abs(inp["h"] - 35.5) <= 0.5
                       and abs(host_b["h"] - inp["h"]) <= 0.5
                       and row["h"] <= 62.0
                       and abs(row["y1"] - host_b["y1"]) <= 0.5
                       and row["w"] >= 600.0,
                       {"row": row, "host": host_b, "input": inp,
                        "port": port, "external": ext})
            self.check(prefix + ".dropdown_toggle_centered_in_short_row",
                       bool(toggle) and bool(inp) and bool(host_b)
                       and 20.0 <= toggle["w"] <= 32.0
                       and 20.0 <= toggle["h"] <= 32.0
                       and abs((toggle["y0"] + toggle["y1"]) / 2.0
                               - (inp["y0"] + inp["y1"]) / 2.0) <= 0.5
                       and toggle["x0"] >= inp["x1"] - 0.5
                       and toggle["x1"] <= host_b["x1"] + 0.5,
                       {"toggle": toggle, "input": inp, "host": host_b})
            self.check(prefix + ".listen_and_whitelist_columns_aligned",
                       bool(host_b) and bool(port) and bool(ext) and bool(hosts)
                       and bool(origins) and bool(wh)
                       and abs(host_b["y0"] - port["y0"]) <= 0.5
                       and abs(host_b["y0"] - ext["y0"]) <= 0.5
                       and abs(host_b["h"] - hosts["h"]) <= 0.5
                       and abs(port["h"] - origins["h"]) <= 0.5
                       and host_b["x1"] <= port["x0"] - 4.0
                       and port["x1"] <= ext["x0"] - 4.0
                       and abs(host_b["x0"] - hosts["x0"]) <= 0.5
                       and abs(port["x1"] - hosts["x1"]) <= 1.0
                       and abs(ext["x0"] - origins["x0"]) <= 0.5
                       and abs(ext["x1"] - origins["x1"]) <= 1.0
                       and abs(wh["x0"] - row["x0"]) <= 0.5
                       and abs(wh["x1"] - row["x1"]) <= 1.0,
                       {"row": row, "host": host_b, "port": port,
                        "external": ext, "whitelist_row": wh,
                        "hosts": hosts, "origins": origins})
            self.check(prefix + ".single_line_clips_and_scrolls_with_visible_caret",
                       bool(inp) and bool(hi)
                       and hi.get("text") == FULL
                       and hi.get("cursor") == len(FULL)
                       and hi.get("text_width", 0.0) > hi.get("view_width", 0.0) + 50.0
                       and hi.get("scroll_x", 0.0) > 0.0
                       and hi.get("caret_x", 0.0) >= hi.get("text_width", 0.0) - 1.0
                       and 0.0 <= hi.get("caret_visible_x", -1.0)
                       <= hi.get("view_width", 0.0) - 0.5
                       and abs(hi.get("content_h", 0.0) - 19.5) <= 0.5
                       and abs(hi.get("view_width", 0.0) - (inp["w"] - 22.0)) <= 1.0,
                       {"input": inp, "host_input": hi})

            shots_dir = self.out / "screenshots" / "settings"
            shots_dir.mkdir(parents=True, exist_ok=True)
            shot_path = shots_dir / "900x800-custom-ipv6-single-line.png"
            shot = d.shot(str(shot_path))
            self.check(prefix + ".ipv6_focused_screenshot_dims",
                       shot.get("dims") == [W * 2, H * 2], shot)
            self.artifacts.setdefault("settings_screenshots", []).append(
                shot_path.name)

            # Cursor navigation shows the edit position and never truncates the
            # full IPv6 value; Home returns to the start, End to the end.
            before_caret = hi.get("caret_x", 0.0)
            d.cmd("key left")
            st = d.state()
            lay = d.layout()
            hi_left = lay.get("host_input") or {}
            cb_left = lay.get("control_bounds") or {}
            self.check(prefix + ".cursor_left_visible_and_value_intact",
                       st["settings"]["form"]["listen_host"] == FULL
                       and st["settings"]["form"]["host_cursor"] == len(FULL) - 1
                       and hi_left.get("text") == FULL
                       and hi_left.get("caret_x", before_caret) < before_caret
                       and 0.0 <= hi_left.get("caret_visible_x", -1.0)
                       <= hi_left.get("view_width", 0.0) - 0.5
                       and abs((cb_left.get("settings-host-custom-input") or {})
                               .get("h", 0.0) - 35.5) <= 0.5,
                       {"form": st["settings"]["form"], "host_input": hi_left,
                        "input": cb_left.get("settings-host-custom-input")})
            d.cmd("key home")
            st = d.state()
            lay = d.layout()
            hi_home = lay.get("host_input") or {}
            cb_home = lay.get("control_bounds") or {}
            self.check(prefix + ".cursor_home_scrolls_to_start_and_keeps_full_ip",
                       st["settings"]["form"]["listen_host"] == FULL
                       and st["settings"]["form"]["host_cursor"] == 0
                       and hi_home.get("text") == FULL
                       and hi_home.get("scroll_x") == 0.0
                       and abs(hi_home.get("caret_visible_x", -1.0)) <= 0.5
                       and abs((cb_home.get("settings-host-custom-input") or {})
                               .get("h", 0.0) - 35.5) <= 0.5
                       and abs((cb_home.get("field-settings-host") or {})
                               .get("y0", -1.0)
                               - (cb_home.get("field-settings-external-url") or {})
                               .get("y0", -2.0)) <= 0.5,
                       {"form": st["settings"]["form"], "host_input": hi_home})

            # Mouse click inside the single-line field places the caret at the
            # clicked glyph position while keeping the value/height/alignment.
            inp_home = cb_home.get("settings-host-custom-input")
            if inp_home:
                d.click(inp_home["x0"] + 11.0 + 100.0,
                        (inp_home["y0"] + inp_home["y1"]) / 2.0)
            st = d.state()
            lay = d.layout()
            hi_click = lay.get("host_input") or {}
            cb_click = lay.get("control_bounds") or {}
            click_cursor = st["settings"]["form"]["host_cursor"]
            self.check(prefix + ".mouse_click_places_caret_and_keeps_layout",
                       st["settings"]["form"]["listen_host"] == FULL
                       and 0 < click_cursor < len(FULL)
                       and hi_click.get("text") == FULL
                       and 0.0 <= hi_click.get("caret_visible_x", -1.0)
                       <= hi_click.get("view_width", 0.0) - 0.5
                       and abs((cb_click.get("settings-host-custom-input") or {})
                               .get("h", 0.0) - 35.5) <= 0.5
                       and abs((cb_click.get("field-settings-host") or {})
                               .get("y0", -1.0)
                               - (cb_click.get("field-settings-external-url") or {})
                               .get("y0", -2.0)) <= 0.5,
                       {"form": st["settings"]["form"], "host_input": hi_click,
                        "input": cb_click.get("settings-host-custom-input"),
                        "external": cb_click.get("field-settings-external-url")})

            d.cmd("key end")
            st = d.state()
            lay = d.layout()
            hi_end = lay.get("host_input") or {}
            cb_end = lay.get("control_bounds") or {}
            self.check(prefix + ".cursor_end_restores_tail_view_with_full_ip",
                       st["settings"]["form"]["listen_host"] == FULL
                       and st["settings"]["form"]["host_cursor"] == len(FULL)
                       and hi_end.get("text") == FULL
                       and hi_end.get("scroll_x", 0.0) > 0.0
                       and 0.0 <= hi_end.get("caret_visible_x", -1.0)
                       <= hi_end.get("view_width", 0.0) - 0.5
                       and abs((cb_end.get("settings-host-custom-input") or {})
                               .get("h", 0.0) - 35.5) <= 0.5
                       and abs((cb_end.get("field-settings-host") or {})
                               .get("h", 0.0) - 35.5) <= 0.5
                       and abs((cb_end.get("field-settings-port") or {})
                               .get("h", 0.0) - 35.5) <= 0.5
                       and abs((cb_end.get("field-settings-external-url") or {})
                               .get("h", 0.0) - 35.5) <= 0.5,
                       {"form": st["settings"]["form"], "host_input": hi_end})

            # Save request carries the complete IPv6 and success echoes it back
            # as an editable custom address with aligned/equal-height controls.
            seq_before = d.state()["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-save", W, H,
                                      prefix + ".save")
            st = d.state()
            reqs = self.requests_after(st, seq_before)
            update = next((r for r in reqs if r.get("kind") == "SettingsUpdate"), None)
            params = (update or {}).get("params") or {}
            self.check(prefix + ".save_request_contains_full_ipv6",
                       bool(update)
                       and params.get("listen_host") == FULL
                       and params.get("listen_port") == 38999
                       and params.get("network_mode") == "vpn",
                       {"params": params,
                        "kinds": [r.get("kind") for r in reqs]})
            if update:
                saved = make_settings(
                    listen_host=FULL, listen_port=38999, network_mode="vpn",
                    external_url="", allowed_hosts=[], allowed_origins=[])
                url = "http://[%s]:38999/mcp" % FULL
                listen_addr = "[%s]:38999" % FULL
                d.respond(update["seq"], payload(saved, url, listen_addr))
            st = d.state()
            form = st["settings"]["form"]
            lay = d.layout()
            cb_echo = lay.get("control_bounds") or {}
            hi_echo = lay.get("host_input") or {}
            echo_host = cb_echo.get("field-settings-host")
            echo_inp = cb_echo.get("settings-host-custom-input")
            echo_port = cb_echo.get("field-settings-port")
            echo_ext = cb_echo.get("field-settings-external-url")
            echo_hosts = cb_echo.get("field-settings-allowed-hosts")
            echo_origins = cb_echo.get("field-settings-allowed-origins")
            echo_heights = [b["h"] for b in (echo_host, echo_inp, echo_port, echo_ext) if b]
            self.check(prefix + ".save_echo_keeps_full_ipv6_custom_editable",
                       form["listen_host_mode"] == "custom"
                       and form["listen_host"] == FULL
                       and form["custom_listen_host"] == FULL
                       and form["host_select_all"] is False
                       and form["host_cursor"] == len(FULL)
                       and form["network_mode"] == "vpn"
                       and st["settings"]["current"]["listen_host"] == FULL
                       and st["settings"]["effective_url"] ==
                       "http://[%s]:38999/mcp" % FULL
                       and st["settings"].get("error") is None
                       and "已保存并生效" in (st["settings"].get("last_result") or "")
                       and FULL in (st["settings"].get("last_result") or ""),
                       {"form": form,
                        "current": st["settings"]["current"],
                        "effective_url": st["settings"]["effective_url"],
                        "last_result": st["settings"].get("last_result"),
                        "error": st["settings"].get("error")})
            self.check(prefix + ".save_echo_layout_equal_height_and_aligned",
                       bool(echo_host) and bool(echo_inp) and bool(echo_port)
                       and bool(echo_ext) and bool(echo_hosts)
                       and bool(echo_origins) and len(echo_heights) == 4
                       and max(echo_heights) - min(echo_heights) <= 0.5
                       and abs(echo_inp["h"] - 35.5) <= 0.5
                       and abs(echo_host["y0"] - echo_port["y0"]) <= 0.5
                       and abs(echo_host["y0"] - echo_ext["y0"]) <= 0.5
                       and abs(echo_host["x0"] - echo_hosts["x0"]) <= 0.5
                       and abs(echo_port["x1"] - echo_hosts["x1"]) <= 1.0
                       and abs(echo_ext["x0"] - echo_origins["x0"]) <= 0.5
                       and abs(echo_ext["x1"] - echo_origins["x1"]) <= 1.0
                       and hi_echo.get("text") == FULL
                       and hi_echo.get("text_width", 0.0) > hi_echo.get("view_width", 0.0) + 50.0
                       and 0.0 <= hi_echo.get("caret_visible_x", -1.0)
                       <= hi_echo.get("view_width", 0.0),
                       {"host": echo_host, "input": echo_inp,
                        "port": echo_port, "external": echo_ext,
                        "hosts": echo_hosts, "origins": echo_origins,
                        "host_input": hi_echo})
        finally:
            d.quit()

    def run_ppy53_port_width_acceptance(self, fixture):
        """PPY-53 follow-up: narrow the listen-port field to fit seven digits
        (keeping shared padding and existing port validation) and cover the
        900px/899px layout plus full-IPv6 regression after the width change."""
        fix = json.loads(Path(fixture).read_text(encoding="utf-8"))
        base_settings = json.loads(json.dumps(fix["settings"]["settings"]))
        FULL = "2001:0db8:85a3:0000:0000:8a2e:0370:7334"
        H = 800

        for W in (900, 899):
            prefix = "ppy53.port-%d" % W

            def make_settings(**overrides):
                obj = json.loads(json.dumps(base_settings))
                obj.update(overrides)
                return obj

            def payload(settings, url, listen_addr):
                return {"settings": settings, "url": url, "listen_addr": listen_addr,
                        "local_url": url}

            d, _ = self.start_fixture(fixture, "settings",
                                      "ppy53-port-%d" % W,
                                      width=W, height=H)
            try:
                d.theme("light")
                # Initial 900px two-half / 899px stacked layout with narrow port.
                self.scroll_workspace_to_control(d, "field-settings-host", W, H)
                lay = d.layout()
                cb = lay.get("control_bounds") or {}
                row = cb.get("settings-listen-row")
                host = cb.get("field-settings-host")
                port = cb.get("field-settings-port")
                ext = cb.get("field-settings-external-url")
                wh = cb.get("settings-whitelist-row")
                hosts = cb.get("field-settings-allowed-hosts")
                origins = cb.get("field-settings-allowed-origins")
                base_ok = (bool(row) and bool(host) and bool(port) and bool(ext)
                           and bool(wh) and bool(hosts) and bool(origins)
                           and abs(port["w"] - 80.0) <= 0.5
                           and port["w"] < 120.0
                           and abs(host["h"] - 35.5) <= 0.5
                           and abs(port["h"] - 35.5) <= 0.5
                           and abs(ext["h"] - 35.5) <= 0.5
                           and abs(host["y0"] - port["y0"]) <= 0.5
                           and host["x1"] <= port["x0"] - 4.0
                           and abs(host["x0"] - row["x0"]) <= 0.5
                           and port["x1"] <= row["x1"] + 1.0)
                if W >= 900:
                    aligned = (base_ok
                               and row["h"] <= 62.0
                               and abs(ext["y0"] - host["y0"]) <= 0.5
                               and port["x1"] <= ext["x0"] - 4.0
                               and abs(host["x0"] - hosts["x0"]) <= 0.5
                               and abs(port["x1"] - hosts["x1"]) <= 1.0
                               and abs(ext["x0"] - origins["x0"]) <= 0.5
                               and abs(ext["x1"] - origins["x1"]) <= 1.0
                               and abs(wh["x0"] - row["x0"]) <= 0.5
                               and abs(wh["x1"] - row["x1"]) <= 1.0)
                else:
                    aligned = (base_ok
                               and abs(port["x1"] - row["x1"]) <= 1.0
                               and ext["y0"] > host["y1"] + 1.0
                               and abs(ext["x0"] - row["x0"]) <= 0.5
                               and abs(ext["x1"] - row["x1"]) <= 1.0
                               and abs(hosts["x0"] - row["x0"]) <= 0.5
                               and abs(origins["x1"] - row["x1"]) <= 1.0)
                self.check(prefix + ".initial_layout_port_narrowed_aligned",
                           aligned,
                           {"row": row, "host": host, "port": port,
                            "external": ext, "whitelist_row": wh,
                            "hosts": hosts, "origins": origins})
                row_h = row["h"] if row else 0.0

                # Seven digits occupy the narrowed port field on one line while
                # the existing range validation still rejects the value.
                self.check(prefix + ".port_focused_before_typing",
                           (d.state().get("theme") or {}).get("focused_field") == "settings-port",
                           d.state().get("theme"))
                d.type_text("57")
                st = d.state()
                lay = d.layout()
                cb = lay.get("control_bounds") or {}
                port7 = cb.get("field-settings-port")
                row7 = cb.get("settings-listen-row")
                validation = st["settings"].get("validation_error") or ""
                self.check(prefix + ".seven_digits_visible_validation_preserved",
                           st["settings"]["form"]["listen_port"] == "3899957"
                           and "invalid_listen_port" in validation
                           and "3899957" in validation
                           and bool(port7) and bool(row7)
                           and abs(port7["w"] - 80.0) <= 0.5
                           and abs(port7["h"] - 35.5) <= 0.5
                           and abs(row7["h"] - row_h) <= 0.5,
                           {"form": st["settings"]["form"],
                            "validation_error": validation,
                            "port": port7, "row": row7,
                            "baseline_row_h": row_h})
                shot_path = self.out / "screenshots" / "settings" / (
                    "%dx800-port-seven-digits.png" % W)
                shot_path.parent.mkdir(parents=True, exist_ok=True)
                shot = d.shot(str(shot_path))
                self.check(prefix + ".seven_digits_screenshot_dims",
                           shot.get("dims") == [W * 2, H * 2], shot)
                self.artifacts.setdefault("settings_screenshots", []).append(
                    shot_path.name)
                d.cmd("key backspace")
                d.cmd("key backspace")
                self.check(prefix + ".port_restored_after_seven_digit_test",
                           d.state()["settings"]["form"]["listen_port"] == "38999",
                           {"form": d.state()["settings"]["form"]})

                self.scroll_workspace_to_control(d, "net-mode-vpn", W, H)
                self.click_control(d, "net-mode-vpn", W, H,
                                   prefix + ".mode_vpn")
                form = d.state()["settings"]["form"]
                self.check(prefix + ".vpn_mode_ready_for_ipv6",
                           form["network_mode"] == "vpn"
                           and form["listen_host"] == "0.0.0.0"
                           and form["listen_host_mode"] == "preset"
                           and form["listen_port"] == "38999",
                           {"form": form})

                # Measure the shaped width of seven 12px digits via the custom
                # host input (same inherited font/style as the shared port
                # text field) and compare against the port content width.
                hb = self.scroll_workspace_to_control(d, "field-settings-host", W, H)
                d.click((hb["x0"] + hb["x1"]) / 2.0,
                        (hb["y0"] + hb["y1"]) / 2.0)
                self.click_recorded(d, "settings-host-custom",
                                    prefix + ".choose_custom", W, H)
                d.type_text("1234567")
                st = d.state()
                lay = d.layout()
                hi7 = lay.get("host_input") or {}
                cb7 = lay.get("control_bounds") or {}
                port7b = cb7.get("field-settings-port")
                seven_w = hi7.get("text_width", 0.0)
                port_content_w = (port7b or {}).get("w", 0.0) - 22.0
                self.check(prefix + ".seven_digits_fit_port_content_width",
                           hi7.get("text") == "1234567"
                           and st["settings"]["form"]["listen_host"] == "1234567"
                           and 40.0 <= seven_w <= 60.0
                           and bool(port7b)
                           and abs(port7b["w"] - 80.0) <= 0.5
                           and port_content_w >= seven_w + 8.0,
                           {"seven_digit_text_width": seven_w,
                            "port_width": (port7b or {}).get("w"),
                            "port_content_width": port_content_w,
                            "host_input": hi7})

                for _ in range(7):
                    d.cmd("key backspace")
                d.type_text(FULL)
                st = d.state()
                lay = d.layout()
                cb = lay.get("control_bounds") or {}
                hi = lay.get("host_input") or {}
                host_b = cb.get("field-settings-host")
                inp_b = cb.get("settings-host-custom-input")
                port_b = cb.get("field-settings-port")
                ext_b = cb.get("field-settings-external-url")
                row_b = cb.get("settings-listen-row")
                heights = [b["h"] for b in (host_b, inp_b, port_b, ext_b) if b]
                long_ok = (
                    st["settings"]["form"]["listen_host"] == FULL
                    and st["settings"]["form"]["listen_host_mode"] == "custom"
                    and st["settings"]["form"]["host_cursor"] == len(FULL)
                    and st["settings"].get("validation_error") is None
                    and len(heights) == 4
                    and max(heights) - min(heights) <= 0.5
                    and abs(inp_b["h"] - 35.5) <= 0.5
                    and bool(port_b) and abs(port_b["w"] - 80.0) <= 0.5
                    and abs(host_b["y0"] - port_b["y0"]) <= 0.5
                    and hi.get("text") == FULL
                    and hi.get("cursor") == len(FULL)
                    and abs(hi.get("content_h", 0.0) - 19.5) <= 0.5
                    and hi.get("text_width", 0.0) >= 200.0
                    and 0.0 <= hi.get("caret_visible_x", -1.0)
                    <= hi.get("view_width", 0.0) - 0.5
                )
                if W >= 900:
                    long_ok = (
                        long_ok and row_b is not None and row_b["h"] <= 62.0
                        and abs(ext_b["y0"] - host_b["y0"]) <= 0.5
                        and hi.get("text_width", 0.0)
                        > hi.get("view_width", 0.0) + 50.0
                        and hi.get("scroll_x", 0.0) > 0.0
                    )
                else:
                    long_ok = (
                        long_ok and bool(ext_b)
                        and ext_b["y0"] > host_b["y1"] + 1.0
                        and hi.get("scroll_x", 0.0) == 0.0
                        and hi.get("text_width", 0.0)
                        <= hi.get("view_width", 0.0) - 8.0
                    )
                self.check(prefix + ".full_ipv6_single_line_layout_after_narrowing",
                           long_ok,
                           {"row": row_b, "host": host_b, "input": inp_b,
                            "port": port_b, "external": ext_b,
                            "host_input": hi, "form": st["settings"]["form"]})

                d.cmd("key left")
                st_l = d.state()
                hi_l = d.layout().get("host_input") or {}
                d.cmd("key home")
                st_h = d.state()
                lay_h = d.layout()
                hi_h = lay_h.get("host_input") or {}
                cb_h = lay_h.get("control_bounds") or {}
                d.cmd("key end")
                st_e = d.state()
                lay_e = d.layout()
                hi_e = lay_e.get("host_input") or {}
                cb_e = lay_e.get("control_bounds") or {}
                self.check(prefix + ".long_ipv6_cursor_and_layout_regression",
                           st_l["settings"]["form"]["listen_host"] == FULL
                           and st_l["settings"]["form"]["host_cursor"] == len(FULL) - 1
                           and st_h["settings"]["form"]["listen_host"] == FULL
                           and st_h["settings"]["form"]["host_cursor"] == 0
                           and hi_h.get("scroll_x") == 0.0
                           and abs(hi_h.get("caret_visible_x", -1.0)) <= 0.5
                           and st_e["settings"]["form"]["listen_host"] == FULL
                           and st_e["settings"]["form"]["host_cursor"] == len(FULL)
                           and 0.0 <= hi_e.get("caret_visible_x", -1.0)
                           <= hi_e.get("view_width", 0.0) - 0.5
                           and abs((cb_h.get("field-settings-port") or {}).get("w", 0.0)
                                   - 80.0) <= 0.5
                           and abs((cb_e.get("field-settings-port") or {}).get("w", 0.0)
                                   - 80.0) <= 0.5
                           and abs((cb_e.get("field-settings-host") or {}).get("y0", -1.0)
                                   - (cb_e.get("field-settings-port") or {}).get("y0", -2.0))
                           <= 0.5,
                           {"left": st_l["settings"]["form"], "left_input": hi_l,
                            "home": st_h["settings"]["form"], "home_input": hi_h,
                            "end": st_e["settings"]["form"], "end_input": hi_e})

                seq_before = d.state()["model_meta"]["next_request_seq"]
                self.click_header_control(d, "settings-save", W, H,
                                          prefix + ".save")
                st = d.state()
                reqs = self.requests_after(st, seq_before)
                update = next((r for r in reqs if r.get("kind") == "SettingsUpdate"), None)
                params = (update or {}).get("params") or {}
                self.check(prefix + ".save_request_full_ipv6_after_narrowing",
                           bool(update)
                           and params.get("listen_host") == FULL
                           and params.get("listen_port") == 38999
                           and params.get("network_mode") == "vpn",
                           {"params": params,
                            "kinds": [r.get("kind") for r in reqs]})
                if update:
                    saved = make_settings(
                        listen_host=FULL, listen_port=38999, network_mode="vpn",
                        external_url="", allowed_hosts=[], allowed_origins=[])
                    d.respond(update["seq"], payload(
                        saved, "http://[%s]:38999/mcp" % FULL,
                        "[%s]:38999" % FULL))
                st = d.state()
                form = st["settings"]["form"]
                lay = d.layout()
                cb_e = lay.get("control_bounds") or {}
                hi_e = lay.get("host_input") or {}
                ehost = cb_e.get("field-settings-host")
                einp = cb_e.get("settings-host-custom-input")
                eport = cb_e.get("field-settings-port")
                eext = cb_e.get("field-settings-external-url")
                eheights = [b["h"] for b in (ehost, einp, eport, eext) if b]
                self.check(prefix + ".save_echo_layout_and_port_width",
                           form["listen_host_mode"] == "custom"
                           and form["listen_host"] == FULL
                           and form["custom_listen_host"] == FULL
                           and form["listen_port"] == "38999"
                           and st["settings"]["current"]["listen_host"] == FULL
                           and st["settings"]["effective_url"] ==
                           "http://[%s]:38999/mcp" % FULL
                           and st["settings"].get("error") is None
                           and len(eheights) == 4
                           and max(eheights) - min(eheights) <= 0.5
                           and bool(eport) and abs(eport["w"] - 80.0) <= 0.5
                           and abs(ehost["y0"] - eport["y0"]) <= 0.5
                           and hi_e.get("text") == FULL
                           and 0.0 <= hi_e.get("caret_visible_x", -1.0)
                           <= hi_e.get("view_width", 0.0) - 0.5,
                           {"form": form, "host": ehost, "input": einp,
                            "port": eport, "external": eext,
                            "host_input": hi_e,
                            "effective_url": st["settings"]["effective_url"]})
            finally:
                d.quit()

    def run_overview_service_cards(self, fixture):
        """PPY-54: dual service cards, compact coloured risk label beside the
        browser check (AA readable in light/dark, no narrow overflow), aligned
        status/metrics dividers for long wrapped copy, FRP disabled/stale
        states, reduced card height, plus nav-return immediate refresh and FRP
        card actions."""
        base = json.loads(Path(fixture).read_text(encoding="utf-8"))
        long_error = (
            "启动失败：listen tcp 127.0.0.1:7000: bind: address already in use；"
            "端口仍被其他进程占用，请停止占用该端口的进程并确认 TLS 强制配置后重试。"
            "错误详情：无法绑定监听端口，frps 未开始监听，客户端接入将失败。"
        )
        risk_cases = {
            "loopback": ("低风险｜本地回环", "Info", "success"),
            "vpn": ("中风险｜VPN/内网明文", "Warning", "warning"),
            "reverse_proxy": ("中风险｜HTTPS 反向代理", "Warning", "warning"),
            "dev_plaintext": ("高风险｜局域网明文", "Danger", "danger"),
        }

        def write_variant(name, mutate):
            fx = json.loads(json.dumps(base))
            mutate(fx)
            path = self.work / ("overview-%s.json" % name)
            path.write_text(json.dumps(fx, ensure_ascii=False), encoding="utf-8")
            return path

        def mutate_wrap(fx):
            fx["status"]["network_mode"] = "dev_plaintext"
            fx["frp"].update({
                "status": "failed",
                "running": False,
                "stale": False,
                "last_error": long_error,
                "proxies": [],
                "clients": [],
                "metrics": {"online_clients": 1, "registered_proxies": 2, "offline_proxies": 0},
            })

        def mutate_disabled(fx):
            fx["frp"].update({
                "status": "disabled",
                "running": False,
                "dirty": False,
                "applied": None,
                "stale": False,
                "snapshot_at": "",
                "snapshot_error": "",
                "last_error": "",
                "proxies": [],
                "clients": [],
                "metrics": {"online_clients": 0, "registered_proxies": 0, "offline_proxies": 0},
            })

        def mutate_stale(fx):
            fx["frp"].update({
                "status": "running",
                "running": True,
                "stale": True,
                "snapshot_at": "2026-12-18T14:32:03Z",
                "snapshot_error": "frp snapshot timeout",
                "metrics": {"online_clients": 1, "registered_proxies": 2, "offline_proxies": 0},
            })
            fx["frp"]["proxies"][0]["conns"] = 1
            fx["frp"]["proxies"][1]["conns"] = 2

        wrap_path = write_variant("wrap", mutate_wrap)
        disabled_path = write_variant("disabled", mutate_disabled)
        stale_path = write_variant("stale", mutate_stale)
        shots_dir = self.out / "screenshots" / "overview"
        shots_dir.mkdir(parents=True, exist_ok=True)

        def check_cards(prefix, cb, W, expect_side_by_side):
            mcp_card = cb.get("overview-service-card-mcp")
            frp_card = cb.get("overview-service-card-frp")
            mcp_div = cb.get("overview-service-mcp-divider")
            frp_div = cb.get("overview-service-frp-divider")
            if not (mcp_card and frp_card and mcp_div and frp_div):
                self.check(prefix + ".service_card_controls_present", False,
                           {"mcp_card": mcp_card, "frp_card": frp_card,
                            "mcp_divider": mcp_div, "frp_divider": frp_div})
                return
            if expect_side_by_side:
                self.check(prefix + ".cards_side_by_side_equal_height",
                           mcp_card["x1"] <= frp_card["x0"] - 8.0
                           and abs(mcp_card["y0"] - frp_card["y0"]) <= 0.5
                           and abs(mcp_card["h"] - frp_card["h"]) <= 0.5,
                           {"mcp": mcp_card, "frp": frp_card})
                self.check(prefix + ".dividers_same_y",
                           abs(mcp_div["y0"] - frp_div["y0"]) <= 0.5
                           and abs(mcp_div["y1"] - frp_div["y1"]) <= 0.5
                           and abs((mcp_card["y1"] - mcp_div["y0"])
                                   - (frp_card["y1"] - frp_div["y0"])) <= 0.5,
                           {"mcp_divider": mcp_div, "frp_divider": frp_div,
                            "mcp_card": mcp_card, "frp_card": frp_card})
                self.check(prefix + ".cards_reduced_height",
                           mcp_card["h"] <= 265.0 and frp_card["h"] <= 265.0,
                           {"mcp_h": mcp_card["h"], "frp_h": frp_card["h"],
                            "baseline_h": 281.0})
            else:
                self.check(prefix + ".cards_stacked",
                           frp_card["y0"] >= mcp_card["y1"] - 0.5
                           and abs(mcp_card["x0"] - frp_card["x0"]) <= 0.5
                           and abs(mcp_card["w"] - frp_card["w"]) <= 0.5,
                           {"mcp": mcp_card, "frp": frp_card})
                self.check(prefix + ".cards_reduced_height",
                           mcp_card["h"] <= 265.0 and frp_card["h"] <= 265.0,
                           {"mcp_h": mcp_card["h"], "frp_h": frp_card["h"],
                            "baseline_mcp_h": 281.0})
            for name, div, card in (("mcp", mcp_div, mcp_card), ("frp", frp_div, frp_card)):
                self.check(prefix + ".%s_divider_inside_card" % name,
                           div["x0"] >= card["x0"] - 0.5 and div["x1"] <= card["x1"] + 0.5
                           and div["y0"] >= card["y0"] and div["y1"] <= card["y1"]
                           and 55.0 <= (card["y1"] - div["y0"]) <= 80.0,
                           {"divider": div, "card": card})

        def check_risk_row(prefix, st, cb, W, H, mode):
            label, level, token = risk_cases[mode]
            sc = (st.get("overview") or {}).get("service_cards") or {}
            palette = (st.get("theme") or {}).get("palette") or {}
            surface = palette.get("surface")
            fg = palette.get(token)
            ratio = (wcag_contrast(fg, surface)
                     if isinstance(fg, int) and isinstance(surface, int) else None)
            card = cb.get("overview-service-card-mcp")
            browser = cb.get("overview-browser-check")
            risk = cb.get("overview-service-mcp-risk")
            divider = cb.get("overview-service-mcp-divider")
            self.check(prefix + ".risk_label_copy_and_level",
                       sc.get("risk_mode") == mode
                       and sc.get("risk_label") == label
                       and sc.get("risk_level") == level,
                       {"risk_mode": sc.get("risk_mode"),
                        "risk_label": sc.get("risk_label"),
                        "risk_level": sc.get("risk_level")})
            self.check(prefix + ".risk_label_contrast_" + token,
                       ratio is not None and ratio >= 4.5,
                       {"level": level, "token": token, "fg": fg,
                        "surface": surface, "ratio": ratio})
            self.check(prefix + ".risk_label_same_row_right_of_browser",
                       bool(card) and bool(browser) and bool(risk) and bool(divider)
                       and risk["w"] > 0.0 and 8.0 <= risk["h"] <= 22.0
                       and browser["x0"] >= card["x0"] + 15.0
                       and risk["x0"] >= browser["x1"] - 0.5
                       and risk["x0"] - browser["x1"] <= 12.0
                       and abs((risk["y0"] + risk["y1"]) / 2.0
                               - (browser["y0"] + browser["y1"]) / 2.0) <= 2.0
                       and risk["x1"] <= card["x1"] - 15.5
                       and risk["x1"] >= card["x1"] - 20.0
                       and risk["x0"] >= card["x0"] + 15.0
                       and risk["y0"] >= card["y0"]
                       and risk["y1"] <= divider["y0"] + 0.5
                       and risk["x1"] <= W - 6.0 + 0.5
                       and risk["y1"] <= H - 6.0 + 0.5,
                       {"risk": risk, "browser": browser, "card": card,
                        "divider": divider, "W": W, "H": H})
            return sc

        # ---- Default running/idle fixture ----
        prefix = "overview.service_cards.default"
        d, _ = self.start_fixture(fixture, "overview", "overview-service-default",
                                  width=1280, height=800)
        try:
            d.theme("light")
            st = d.state()
            cb = d.layout().get("control_bounds") or {}
            sc = (st.get("overview") or {}).get("service_cards") or {}
            self.check(prefix + ".manual_refresh_controls_removed",
                       cb.get("hdr-copy-url") is None and cb.get("hdr-refresh") is None
                       and cb.get("ov-refresh") is None
                       and bool(cb.get("notifications-bell"))
                       and bool(cb.get("ov-copy-url")) and bool(cb.get("ov-doctor"))
                       and bool(cb.get("ov-pause")),
                       {"hdr_copy_url": cb.get("hdr-copy-url"),
                        "hdr_refresh": cb.get("hdr-refresh"),
                        "ov_refresh": cb.get("ov-refresh")})
            self.check(prefix + ".mcp_card_status_and_browser",
                       sc.get("mcp_status") == "运行中"
                       and sc.get("mcp_status_tone") == "Success"
                       and sc.get("browser_label") == "浏览器 · 23:00 检测通过"
                       and sc.get("browser_compatible") is True,
                       {"service_cards": sc})
            self.check(prefix + ".frp_card_running_idle",
                       sc.get("frp_status_label") == "运行中"
                       and sc.get("frp_tone") == "Success"
                       and sc.get("frp_stale") is False
                       and sc.get("frp_dimmed") is False
                       and sc.get("frp_headline") == "代理已注册，当前空闲"
                       and sc.get("frp_detail") == "尚未检测 MCP 入口是否可达"
                       and sc.get("frp_action") == "ViewDetails"
                       and sc.get("frp_action_label") == "查看内网穿透详情 →"
                       and sc.get("frp_online_clients") == 1
                       and sc.get("frp_registered_proxies") == 2
                       and sc.get("frp_current_connections") == 0,
                       {"service_cards": sc})
            check_cards(prefix, cb, 1280, True)
            mcp_card_b = cb.get("overview-service-card-mcp")
            frp_card_b = cb.get("overview-service-card-frp")
            mcp_div_b = cb.get("overview-service-mcp-divider")
            self.check(prefix + ".cards_height_reduced_from_baseline",
                       bool(mcp_card_b) and bool(frp_card_b) and bool(mcp_div_b)
                       and mcp_card_b["h"] <= 230.0 and frp_card_b["h"] <= 230.0
                       and mcp_div_b["y0"] <= 240.0,
                       {"mcp_h": (mcp_card_b or {}).get("h"),
                        "frp_h": (frp_card_b or {}).get("h"),
                        "divider_y": (mcp_div_b or {}).get("y0"),
                        "baseline_h": 281.0, "baseline_divider_y": 292.0})
            check_risk_row(prefix + ".light", st, cb, 1280, 800, "loopback")
            p = shots_dir / "overview-service-cards-1280x800.png"
            r = d.shot(str(p))
            self.check(prefix + ".screenshot_dims", r.get("dims") == [2560, 1600], r)
            self.artifacts.setdefault("overview_service_screenshots", []).append(p.name)

            # Dark theme: same compact label, AA contrast on the dark surface.
            d.theme("dark")
            st_dark = d.state()
            cb_dark = d.layout().get("control_bounds") or {}
            check_cards(prefix + ".dark", cb_dark, 1280, True)
            check_risk_row(prefix + ".dark", st_dark, cb_dark, 1280, 800, "loopback")
            p_dark = shots_dir / "overview-service-cards-dark-1280x800.png"
            r_dark = d.shot(str(p_dark))
            self.check(prefix + ".dark.screenshot_dims",
                       r_dark.get("dims") == [2560, 1600], r_dark)
            self.artifacts.setdefault("overview_service_screenshots", []).append(p_dark.name)
            d.theme("light")

            # Returning to Overview refreshes all visible data immediately.
            seq0 = st["model_meta"]["next_request_seq"]
            d.nav("keys")
            s_keys = d.state()
            self.check(prefix + ".leaving_overview_sends_nothing",
                       s_keys["workspace"] == "Keys"
                       and self.requests_after(s_keys, seq0) == [],
                       {"requests": self.requests_after(s_keys, seq0)})
            d.nav("overview")
            s_back = d.state()
            back_reqs = self.requests_after(s_back, seq0)
            kinds = [r.get("kind") for r in back_reqs]
            expected_kinds = ["OverviewTodayStats", "OverviewYesterdayStats",
                              "OverviewRecent", "FrpGet", "SessionsList",
                              "ApprovalsList"]
            self.check(prefix + ".return_refreshes_everything_immediately",
                       kinds == expected_kinds
                       and all(r.get("origin") == "Background" for r in back_reqs)
                       and sorted(s_back["auto_refresh"]["pending"]) == sorted([
                           "approvals_list", "frp_get", "overview_recent",
                           "overview_today_stats", "overview_yesterday_stats",
                           "sessions_list"]),
                       {"kinds": kinds, "pending": s_back["auto_refresh"]["pending"]})
        finally:
            d.quit()

        # ---- Long wrapped explanation copy + long-risk short label ----
        for W, H in ((1280, 800), (1000, 800), (760, 800), (720, 800)):
            prefix = "overview.service_cards.wrap.%dx%d" % (W, H)
            d, _ = self.start_fixture(wrap_path, "overview", "overview-wrap-%dx%d" % (W, H),
                                      width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                cb = d.layout().get("control_bounds") or {}
                sc = (st.get("overview") or {}).get("service_cards") or {}
                check_cards(prefix, cb, W, W >= 1000)
                check_risk_row(prefix + ".light", st, cb, W, H, "dev_plaintext")
                risk = cb.get("overview-service-mcp-risk")
                frp_body = cb.get("overview-service-frp-body")
                self.check(prefix + ".frp_copy_wraps_and_risk_is_short_label",
                           bool(risk) and bool(frp_body)
                           and 8.0 <= risk["h"] <= 22.0 and frp_body["h"] >= 70.0,
                           {"risk": risk, "frp_body": frp_body})
                self.check(prefix + ".frp_failed_withdraws_numbers",
                           sc.get("frp_status_label") == "启动失败"
                           and sc.get("frp_tone") == "Danger"
                           and (sc.get("frp_detail") or "").startswith("原因：启动失败")
                           and len(sc.get("frp_detail") or "") > 60
                           and sc.get("frp_online_clients") is None
                           and sc.get("frp_registered_proxies") is None
                           and sc.get("frp_current_connections") is None,
                           {"service_cards": sc})
                if W == 1280:
                    p = shots_dir / "overview-service-cards-wrap-1280x800.png"
                    r = d.shot(str(p))
                    self.check(prefix + ".screenshot_dims", r.get("dims") == [2560, 1600], r)
                    self.artifacts.setdefault("overview_service_screenshots", []).append(p.name)
                if W == 760:
                    p = shots_dir / "overview-service-cards-stacked-760x800.png"
                    r = d.shot(str(p))
                    self.check(prefix + ".screenshot_dims", r.get("dims") == [1520, 1600], r)
                    self.artifacts.setdefault("overview_service_screenshots", []).append(p.name)
                # Dark theme at every width: contrast + narrow overflow.
                d.theme("dark")
                st_d = d.state()
                cb_d = d.layout().get("control_bounds") or {}
                check_cards(prefix + ".dark", cb_d, W, W >= 1000)
                check_risk_row(prefix + ".dark", st_d, cb_d, W, H, "dev_plaintext")
                if W == 1280:
                    p_d = shots_dir / "overview-service-cards-wrap-dark-1280x800.png"
                    r_d = d.shot(str(p_d))
                    self.check(prefix + ".dark.screenshot_dims",
                               r_d.get("dims") == [2560, 1600], r_d)
                    self.artifacts.setdefault("overview_service_screenshots", []).append(p_d.name)
                if W == 760:
                    p_d = shots_dir / "overview-service-cards-stacked-dark-760x800.png"
                    r_d = d.shot(str(p_d))
                    self.check(prefix + ".dark.screenshot_dims",
                               r_d.get("dims") == [1520, 1600], r_d)
                    self.artifacts.setdefault("overview_service_screenshots", []).append(p_d.name)
            finally:
                d.quit()

        # ---- VPN and reverse-proxy medium-risk labels (light + dark) ----
        for mode in ("vpn", "reverse_proxy"):
            path = write_variant("risk-" + mode,
                                 lambda fx, mode=mode: fx["status"].__setitem__(
                                     "network_mode", mode))
            prefix = "overview.service_cards.risk.%s" % mode
            d, _ = self.start_fixture(path, "overview", "overview-risk-" + mode,
                                      width=1280, height=800)
            try:
                d.theme("light")
                st = d.state()
                cb = d.layout().get("control_bounds") or {}
                check_cards(prefix + ".light", cb, 1280, True)
                check_risk_row(prefix + ".light", st, cb, 1280, 800, mode)
                d.theme("dark")
                st_d = d.state()
                cb_d = d.layout().get("control_bounds") or {}
                check_cards(prefix + ".dark", cb_d, 1280, True)
                check_risk_row(prefix + ".dark", st_d, cb_d, 1280, 800, mode)
            finally:
                d.quit()

        # ---- FRP disabled ----
        for W, H in ((1280, 800), (1000, 800), (760, 800)):
            prefix = "overview.service_cards.disabled.%dx%d" % (W, H)
            d, _ = self.start_fixture(disabled_path, "overview", "overview-disabled-%dx%d" % (W, H),
                                      width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                cb = d.layout().get("control_bounds") or {}
                sc = (st.get("overview") or {}).get("service_cards") or {}
                check_cards(prefix, cb, W, W >= 1000)
                check_risk_row(prefix + ".light", st, cb, W, H, "loopback")
                self.check(prefix + ".frp_disabled_hides_numbers_with_settings_link",
                           sc.get("frp_status_label") == "未启用"
                           and sc.get("frp_tone") == "Neutral"
                           and sc.get("frp_stale") is False
                           and sc.get("frp_headline") == "启用后可查看 frpc 客户端和代理连接。"
                           and sc.get("frp_action") == "OpenSettings"
                           and sc.get("frp_action_label") == "前往内网穿透设置 →"
                           and sc.get("frp_online_clients") is None
                           and sc.get("frp_registered_proxies") is None
                           and sc.get("frp_current_connections") is None,
                           {"service_cards": sc})
                self.check(prefix + ".mcp_independent_of_frp",
                           sc.get("mcp_status") == "运行中"
                           and sc.get("mcp_status_tone") == "Success"
                           and bool(cb.get("ov-copy-url")) and bool(cb.get("ov-doctor"))
                           and bool(cb.get("ov-pause")),
                           {"service_cards": sc})
                if W == 1280:
                    p = shots_dir / "overview-service-cards-disabled-1280x800.png"
                    r = d.shot(str(p))
                    self.check(prefix + ".screenshot_dims", r.get("dims") == [2560, 1600], r)
                    self.artifacts.setdefault("overview_service_screenshots", []).append(p.name)
                    seq = st["model_meta"]["next_request_seq"]
                    res, _ = self.click_recorded(d, "overview-frp-action", prefix + ".click_action", W, H)
                    s2 = d.state()
                    reqs = self.requests_after(s2, seq)
                    self.check(prefix + ".settings_link_opens_tunnel_config",
                               res is not None and s2["workspace"] == "Tunnel"
                               and s2["frp"]["active_tab"] == "config"
                               and any(r.get("kind") == "FrpGet" for r in reqs),
                               {"workspace": s2["workspace"], "tab": s2["frp"]["active_tab"],
                                "requests": [r.get("kind") for r in reqs]})
            finally:
                d.quit()

        # ---- FRP stale snapshot ----
        for W, H in ((1280, 800), (1000, 800), (760, 800)):
            prefix = "overview.service_cards.stale.%dx%d" % (W, H)
            d, _ = self.start_fixture(stale_path, "overview", "overview-stale-%dx%d" % (W, H),
                                      width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                cb = d.layout().get("control_bounds") or {}
                sc = (st.get("overview") or {}).get("service_cards") or {}
                check_cards(prefix, cb, W, W >= 1000)
                check_risk_row(prefix + ".light", st, cb, W, H, "loopback")
                self.check(prefix + ".frp_stale_keeps_dimmed_values",
                           sc.get("frp_status_label") == "数据已过期"
                           and sc.get("frp_tone") == "Warning"
                           and sc.get("frp_stale") is True
                           and sc.get("frp_dimmed") is True
                           and sc.get("frp_headline") == "上次成功 22:32:03 · 正在重试"
                           and sc.get("frp_detail") == "以下为上次记录，当前状态未知"
                           and sc.get("frp_action") == "ViewDetails"
                           and sc.get("frp_action_label") == "查看内网穿透详情 →"
                           and sc.get("frp_online_clients") == 1
                           and sc.get("frp_registered_proxies") == 2
                           and sc.get("frp_current_connections") == 3,
                           {"service_cards": sc})
                self.check(prefix + ".mcp_remains_fresh",
                           sc.get("mcp_status") == "运行中"
                           and sc.get("mcp_status_tone") == "Success",
                           {"service_cards": sc})
                if W == 1280:
                    p = shots_dir / "overview-service-cards-stale-1280x800.png"
                    r = d.shot(str(p))
                    self.check(prefix + ".screenshot_dims", r.get("dims") == [2560, 1600], r)
                    self.artifacts.setdefault("overview_service_screenshots", []).append(p.name)
                    seq = st["model_meta"]["next_request_seq"]
                    res, _ = self.click_recorded(d, "overview-frp-action", prefix + ".click_action", W, H)
                    s2 = d.state()
                    self.check(prefix + ".details_link_opens_tunnel",
                               res is not None and s2["workspace"] == "Tunnel"
                               and any(r.get("kind") == "FrpGet"
                                       for r in self.requests_after(s2, seq)),
                               {"workspace": s2["workspace"],
                                "requests": [r.get("kind") for r in self.requests_after(s2, seq)]})
            finally:
                d.quit()

    def run_overview_panel_layout(self, fixture):
        """PPY-63: below the two service cards the four overview panels fill the
        remaining viewport height. 活动会话 (1) and 待审批操作 (2) size to their
        content up to half of that area; 最近活动 (3) and 接入端 (4) fill the
        leftover height. Overflow scrolls inside each panel with no page-level
        scrollbar, including empty and error states."""
        base = json.loads(Path(fixture).read_text(encoding="utf-8"))

        def write_variant(name, mutate):
            fx = json.loads(json.dumps(base))
            mutate(fx)
            path = self.work / ("overview-panels-%s.json" % name)
            path.write_text(json.dumps(fx, ensure_ascii=False), encoding="utf-8")
            return path

        def mutate_many(fx):
            sessions = fx["sessions"]["sessions"]
            fx["sessions"]["sessions"] = sessions + [
                dict(sessions[0], id="sess_panel_%02d" % i,
                     key_id="key_panel_%02d" % i, title="额外会话 %02d" % i)
                for i in range(10)]
            approvals = fx["approvals"]["approvals"]
            fx["approvals"]["approvals"] = approvals + [
                dict(approvals[0], id="appr_panel_%02d" % i,
                     reason="补充审批理由 " + ("需要用户确认后继续执行恢复操作。" * 3))
                for i in range(8)]

        def mutate_empty(fx):
            fx["sessions"]["sessions"] = []
            fx["approvals"]["approvals"] = []
            fx["recent"]["items"] = []

        many_path = write_variant("many", mutate_many)
        empty_path = write_variant("empty", mutate_empty)
        shots_dir = self.out / "screenshots" / "overview"
        shots_dir.mkdir(parents=True, exist_ok=True)

        def panel_area(cb, H):
            mcp = cb.get("overview-service-card-mcp")
            frp = cb.get("overview-service-card-frp")
            if not (mcp and frp):
                return None, None
            return max(mcp["y1"], frp["y1"]) + 15.0, H - 18.0

        def first_box(cb, prefix):
            boxes = [b for k, b in cb.items() if k.startswith(prefix)]
            return min(boxes, key=lambda b: b["y0"]) if boxes else None

        def inset_from_panel(box, panel):
            dx0 = box["x0"] - panel["x0"]
            dx1 = panel["x1"] - box["x1"]
            return (15.5 <= dx0 <= 18.5 and 15.5 <= dx1 <= 18.5
                    and abs(dx0 - dx1) <= 0.5)

        def check_fade_geometry(prefix, name, side, fade, panel, first_child):
            dx0 = fade["x0"] - panel["x0"]
            dx1 = panel["x1"] - fade["x1"]
            x_ok = (15.5 <= dx0 <= 18.5 and 15.5 <= dx1 <= 18.5
                    and abs(dx0 - dx1) <= 0.5)
            if side == "bottom":
                edge_ok = abs(fade["y1"] - (panel["y1"] - dx0)) <= 1.0
            else:
                edge_ok = (bool(first_child)
                           and abs(fade["y0"] - first_child["y0"]) <= 1.0)
            self.check(
                prefix + ".%s_%s_fade_geometry" % (name, side),
                x_ok and abs(fade["h"] - 24.0) <= 0.5 and edge_ok
                and fade["y0"] >= panel["y0"] - 0.5
                and fade["y1"] <= panel["y1"] + 0.5,
                {"fade": fade, "panel": panel, "first_child": first_child})

        def check_panels(prefix, cb, W, H, expect_capped):
            top, bottom = panel_area(cb, H)
            panels = {name: cb.get("overview-panel-" + name)
                      for name in ("sessions", "approvals", "recent", "clients")}
            self.check(prefix + ".panels_present",
                       top is not None and all(panels.values()),
                       {"top": top, "bottom": bottom, "panels": panels})
            if top is None or not all(panels.values()):
                return panels, top, bottom
            area_h = bottom - top
            half = area_h / 2.0
            s, a, r, c = (panels["sessions"], panels["approvals"],
                          panels["recent"], panels["clients"])
            self.check(prefix + ".panels_fill_red_box",
                       abs(s["y0"] - top) <= 0.5 and abs(a["y0"] - top) <= 0.5
                       and abs(r["y1"] - bottom) <= 0.5
                       and abs(c["y1"] - bottom) <= 0.5
                       and abs(s["x0"] - r["x0"]) <= 0.5
                       and abs(s["x1"] - r["x1"]) <= 0.5
                       and abs(a["x0"] - c["x0"]) <= 0.5
                       and abs(a["x1"] - c["x1"]) <= 0.5
                       and s["x1"] <= a["x0"] - 8.0,
                       {"panels": panels, "area": [top, bottom]})
            self.check(prefix + ".top_panels_capped_at_half_and_bottom_fills",
                       s["h"] > 0.0 and a["h"] > 0.0
                       and s["h"] <= half + 0.5 and a["h"] <= half + 0.5
                       and abs(r["y0"] - (s["y1"] + 15.0)) <= 0.5
                       and abs(c["y0"] - (a["y1"] + 15.0)) <= 0.5
                       and abs(r["h"] - (bottom - s["y1"] - 15.0)) <= 0.5
                       and abs(c["h"] - (bottom - a["y1"] - 15.0)) <= 0.5,
                       {"half": half, "sessions": s, "approvals": a,
                        "recent": r, "clients": c})
            if expect_capped:
                self.check(prefix + ".overflowing_top_panels_hit_half",
                           abs(s["h"] - half) <= 0.5 and abs(a["h"] - half) <= 0.5,
                           {"half": half, "sessions_h": s["h"],
                            "approvals_h": a["h"]})
            out = {}
            for k, b in cb.items():
                scroll_child = is_overview_scroll_child(k)
                x_bad = b["x1"] > W + 0.5 or b["x0"] < -0.5
                y_bad = (not scroll_child) and (b["y1"] > H + 0.5 or b["y0"] < -0.5)
                if x_bad or y_bad:
                    out[k] = b
            self.check(prefix + ".no_cropped_recorded_controls", not out,
                       {"out_of_window": out})
            return panels, top, bottom

        # ---- Default content at desktop widths ----
        for W, H in ((1280, 800), (1100, 720), (1000, 800), (925, 720)):
            prefix = "overview.panels.default.%dx%d" % (W, H)
            d, _ = self.start_fixture(
                fixture, "overview", "overview-panels-default-%dx%d" % (W, H),
                width=W, height=H)
            try:
                d.theme("light")
                layout = d.layout()
                cb = layout.get("control_bounds") or {}
                scroll = layout.get("scroll") or {}
                self.check(prefix + ".no_page_scroll",
                           bool(scroll) and abs(scroll.get("max_y", 0)) < 0.5
                           and abs(scroll.get("height", 0) - (H - 66.0)) <= 0.5,
                           {"scroll": scroll})
                panels, top, bottom = check_panels(prefix, cb, W, H, False)
                if all(panels.values()):
                    # PPY-63 fix 1: the sessions card keeps its 16px inner
                    # padding so title, action link, rows and dividers never
                    # touch the rounded card edge.
                    sp = panels["sessions"]
                    hdr = cb.get("overview-sessions-header")
                    srow = first_box(cb, "overview-session-row-")
                    self.check(prefix + ".sessions_header_inset",
                               bool(hdr) and inset_from_panel(hdr, sp)
                               and hdr["y0"] >= sp["y0"] + 15.5
                               and hdr["y1"] <= sp["y1"] - 15.5,
                               {"header": hdr, "panel": sp})
                    self.check(prefix + ".sessions_rows_inset",
                               bool(srow) and inset_from_panel(srow, sp),
                               {"row": srow, "panel": sp})
                    # PPY-63 fix 4: recent activity titles keep a readable
                    # width instead of collapsing to a single glyph.
                    titles = {k: b for k, b in cb.items()
                              if k.startswith("overview-recent-title-")}
                    rp = panels["recent"]
                    self.check(prefix + ".recent_titles_readable",
                               len(titles) == 5
                               and all(b["w"] >= 120.0 for b in titles.values())
                               and all(b["x0"] >= rp["x0"] + 15.5
                                       and b["x1"] <= rp["x1"] - 15.5
                                       for b in titles.values()),
                               {"titles": titles, "recent_panel": rp})
                    # PPY-63 fix 2: fades appear only where the panel body
                    # actually overflows and hug the padded inner edge.
                    expected_bottom = {
                        (1280, 800): {"approvals"},
                        (1100, 720): {"sessions", "approvals", "recent"},
                        (1000, 800): {"approvals", "recent"},
                        (925, 720): {"sessions", "approvals", "recent"},
                    }[(W, H)]
                    tops = [n for n in ("sessions", "approvals", "recent",
                                        "clients")
                            if "overview-%s-fade-top" % n in cb]
                    bottoms = {n for n in ("sessions", "approvals", "recent",
                                           "clients")
                               if "overview-%s-fade-bottom" % n in cb}
                    self.check(prefix + ".scroll_fades_only_on_overflow",
                               not tops and bottoms == expected_bottom,
                               {"top": tops, "bottom": sorted(bottoms),
                                "expected": sorted(expected_bottom)})
                    first_children = {
                        "sessions": first_box(cb, "overview-session-row-"),
                        "approvals": cb.get("overview-approval-card-0"),
                        "recent": first_box(cb, "overview-recent-row-"),
                        "clients": cb.get("overview-client-row-0"),
                    }
                    for n in sorted(bottoms):
                        check_fade_geometry(
                            prefix, n, "bottom",
                            cb["overview-%s-fade-bottom" % n], panels[n],
                            first_children[n])
                    if (W, H) == (925, 720):
                        # PPY-63 fix 3: in short windows the service cards
                        # stay side by side so the four panels keep a usable
                        # height and show real content.
                        mcp = cb.get("overview-service-card-mcp")
                        frp = cb.get("overview-service-card-frp")
                        area_h = bottom - top
                        self.check(
                            prefix + ".short_window_service_cards_side_by_side",
                            bool(mcp) and bool(frp)
                            and mcp["x1"] <= frp["x0"] - 8.0
                            and abs(mcp["y0"] - frp["y0"]) <= 0.5
                            and abs(mcp["h"] - frp["h"]) <= 0.5,
                            {"mcp": mcp, "frp": frp})
                        self.check(
                            prefix + ".short_window_panels_keep_usable_height",
                            area_h >= 330.0
                            and panels["sessions"]["h"] >= 160.0
                            and panels["approvals"]["h"] >= 160.0
                            and panels["recent"]["h"] >= 145.0
                            and panels["clients"]["h"] >= 145.0,
                            {"area_h": area_h, "panels": panels})
                        approval0 = cb.get("overview-approval-card-0")
                        recent0 = first_box(cb, "overview-recent-row-")
                        self.check(
                            prefix + ".short_window_panels_show_content",
                            bool(srow) and bool(recent0) and bool(approval0)
                            and srow["y0"] <= panels["sessions"]["y1"] - 40.0
                            and recent0["y0"] <= panels["recent"]["y1"] - 40.0
                            and approval0["y0"] <= panels["approvals"]["y1"] - 80.0,
                            {"session_row": srow, "recent_row": recent0,
                             "approval_card": approval0, "panels": panels})
                    if W == 1280:
                        # PPY-63 fix 2: at 1280x800 all five recent rows fit
                        # inside the padded card with no clipped divider/fade.
                        recent_rows = [b for k, b in cb.items()
                                       if k.startswith("overview-recent-row-")]
                        self.check(
                            prefix + ".recent_rows_fit_without_clipping",
                            len(recent_rows) == 5
                            and all(inset_from_panel(b, rp)
                                    and b["y0"] >= rp["y0"] + 15.5
                                    and b["y1"] <= rp["y1"] - 15.5
                                    for b in recent_rows)
                            and "overview-recent-fade-top" not in cb
                            and "overview-recent-fade-bottom" not in cb,
                            {"rows": recent_rows, "panel": rp})
                if top is not None and all(panels.values()) and W == 1280:
                    half = (bottom - top) / 2.0
                    self.check(prefix + ".sessions_size_to_content",
                               panels["sessions"]["h"] < half - 0.5
                               and panels["approvals"]["h"] <= half + 0.5,
                               {"sessions": panels["sessions"],
                                "approvals": panels["approvals"], "half": half})
                    p = shots_dir / "overview-panels-1280x800.png"
                    r = d.shot(str(p))
                    self.check(prefix + ".screenshot_dims",
                               r.get("dims") == [W * 2, H * 2], r)
                    self.artifacts.setdefault("overview_screenshots", []).append(p.name)
                    # Scrolling the capped approvals panel to its end swaps
                    # the bottom fade for the top fade over the clipped card.
                    ap = panels["approvals"]
                    d.scroll((ap["x0"] + ap["x1"]) / 2.0,
                             (ap["y0"] + ap["y1"]) / 2.0, -200.0)
                    d.tick(60)
                    scb = d.layout().get("control_bounds") or {}
                    self.check(
                        prefix + ".approvals_scroll_swaps_fades",
                        "overview-approvals-fade-top" in scb
                        and "overview-approvals-fade-bottom" not in scb
                        and abs((d.layout().get("scroll") or {}).get("max_y", 0)) < 0.5,
                        {"top": scb.get("overview-approvals-fade-top"),
                         "bottom": scb.get("overview-approvals-fade-bottom"),
                         "page_scroll": d.layout().get("scroll")})
                    if "overview-approvals-fade-top" in scb:
                        check_fade_geometry(
                            prefix, "approvals", "top",
                            scb["overview-approvals-fade-top"], ap,
                            cb.get("overview-approval-card-0"))
            finally:
                d.quit()

        # ---- Recent activity breakpoint widths (PPY-63) ----
        # From 1160px up the single-line row must never wrap: duration stays
        # on the time/status line, normal row height stays ~27.5px, titles
        # keep >=140px, and nothing overflows horizontally or scrolls the page.
        recent_ids = [r["id"] for r in base["recent"]["items"]]
        recent_error_ids = {
            r["id"] for r in base["recent"]["items"]
            if r.get("decision") == "deny"
            or r.get("result_status") in ("error", "denied", "timeout",
                                          "interrupted_unknown")
        }
        for W in (1160, 1200, 1259, 1260, 1280):
            H = 800
            prefix = "overview.panels.recent-breakpoint.%dx%d" % (W, H)
            d, _ = self.start_fixture(
                fixture, "overview", "overview-panels-recent-%dx%d" % (W, H),
                width=W, height=H)
            try:
                d.theme("light")
                layout = d.layout()
                cb = layout.get("control_bounds") or {}
                scroll = layout.get("scroll") or {}
                rp = cb.get("overview-panel-recent")
                self.check(prefix + ".no_page_scroll",
                           bool(scroll) and abs(scroll.get("max_y", 0)) < 0.5
                           and abs(scroll.get("height", 0) - (H - 66.0)) <= 0.5,
                           {"scroll": scroll})
                rows = {rid: cb.get("overview-recent-row-" + rid)
                        for rid in recent_ids}
                titles = {rid: cb.get("overview-recent-title-" + rid)
                          for rid in recent_ids}
                times = {rid: cb.get("overview-recent-time-" + rid)
                         for rid in recent_ids}
                statuses = {rid: cb.get("overview-recent-status-" + rid)
                            for rid in recent_ids}
                durations = {rid: cb.get("overview-recent-duration-" + rid)
                             for rid in recent_ids}
                self.check(
                    prefix + ".controls_recorded",
                    bool(rp) and all(rows.values())
                    and all(titles.values()) and all(times.values())
                    and all(statuses.values()) and all(durations.values()),
                    {"panel": rp, "rows": rows})
                if not (rp and all(rows.values()) and all(titles.values())
                        and all(times.values()) and all(statuses.values())
                        and all(durations.values())):
                    continue
                normal_heights = [rows[rid]["h"] for rid in recent_ids
                                  if rid not in recent_error_ids]
                error_heights = [rows[rid]["h"] for rid in recent_ids
                                 if rid in recent_error_ids]
                self.check(
                    prefix + ".rows_single_line_stable_height",
                    bool(normal_heights)
                    and all(25.5 <= h <= 29.0 for h in normal_heights)
                    and max(normal_heights) - min(normal_heights) <= 1.5
                    and all(44.0 <= h <= 49.0 for h in error_heights),
                    {"normal_heights": normal_heights,
                     "error_heights": error_heights})

                def center_y(box):
                    return (box["y0"] + box["y1"]) / 2.0

                same_line = all(
                    abs(center_y(durations[rid]) - center_y(times[rid])) <= 1.5
                    and abs(center_y(durations[rid]) - center_y(statuses[rid])) <= 1.5
                    and durations[rid]["x0"] >= statuses[rid]["x1"] - 0.5
                    and statuses[rid]["x0"] >= titles[rid]["x1"] - 0.5
                    for rid in recent_ids
                )
                self.check(
                    prefix + ".time_status_duration_same_line",
                    same_line,
                    {rid: {"time": times[rid], "status": statuses[rid],
                           "duration": durations[rid],
                           "title": titles[rid]}
                     for rid in recent_ids})
                self.check(
                    prefix + ".titles_keep_min_width",
                    all(titles[rid]["w"] >= 140.0 for rid in recent_ids),
                    {rid: round(titles[rid]["w"], 1) for rid in recent_ids})
                recent_boxes = [rows[rid] for rid in recent_ids] + [
                    titles[rid] for rid in recent_ids] + [
                    times[rid] for rid in recent_ids] + [
                    statuses[rid] for rid in recent_ids] + [
                    durations[rid] for rid in recent_ids]
                self.check(
                    prefix + ".no_horizontal_overflow",
                    all(box["x0"] >= rp["x0"] + 15.5
                        and box["x1"] <= rp["x1"] - 15.5
                        for box in recent_boxes),
                    {"panel": rp,
                     "min_x0": min(box["x0"] for box in recent_boxes),
                     "max_x1": max(box["x1"] for box in recent_boxes)})
                self.check(
                    prefix + ".all_rows_fit_without_fade",
                    len(rows) == 5
                    and all(rows[rid]["y0"] >= rp["y0"] + 15.5
                            and rows[rid]["y1"] <= rp["y1"] - 15.5
                            for rid in recent_ids)
                    and "overview-recent-fade-top" not in cb
                    and "overview-recent-fade-bottom" not in cb,
                    {"panel": rp, "rows": rows,
                     "fades": sorted(k for k in cb if "recent-fade" in k)})
            finally:
                d.quit()

        # ---- Content overflow: capped top panels scroll internally ----
        for W, H in ((1280, 800), (1100, 720)):
            prefix = "overview.panels.many.%dx%d" % (W, H)
            d, _ = self.start_fixture(
                many_path, "overview", "overview-panels-many-%dx%d" % (W, H),
                width=W, height=H)
            try:
                d.theme("light")
                cb0 = d.layout().get("control_bounds") or {}
                panels, _, _ = check_panels(prefix, cb0, W, H, True)
                if all(panels.values()):
                    layer_first = {
                        "sessions": first_box(cb0, "overview-session-row-"),
                        "approvals": cb0.get("overview-approval-card-0"),
                        "recent": first_box(cb0, "overview-recent-row-"),
                        "clients": cb0.get("overview-client-row-0"),
                    }
                    self.check(
                        prefix + ".overflowing_panels_have_bottom_fade",
                        all("overview-%s-fade-bottom" % n in cb0 for n in panels)
                        and not any("overview-%s-fade-top" % n in cb0 for n in panels),
                        {"fades": sorted(k for k in cb0 if "-fade-" in k)})
                    for n in panels:
                        f = cb0.get("overview-%s-fade-bottom" % n)
                        if f:
                            check_fade_geometry(prefix, n, "bottom", f,
                                                panels[n], layer_first[n])
                    before = d.shot(str(shots_dir / (
                        "overview-panels-many-%dx%d-before.png" % (W, H))))
                    for name in ("sessions", "approvals", "recent", "clients"):
                        box = panels[name]
                        d.scroll((box["x0"] + box["x1"]) / 2.0,
                                 (box["y0"] + box["y1"]) / 2.0 + 10.0,
                                 -4000.0)
                        d.tick(40)
                    d.tick(60)
                    after = d.shot(str(shots_dir / (
                        "overview-panels-many-%dx%d-after.png" % (W, H))))
                    self.check(prefix + ".internal_scroll_keeps_page_fixed",
                               Path(before["path"]).read_bytes()
                               != Path(after["path"]).read_bytes()
                               and abs((d.layout().get("scroll") or {}).get("max_y", 0)) < 0.5,
                               {"before": before.get("path"), "after": after.get("path"),
                                "page_scroll": d.layout().get("scroll")})
                    cb1 = d.layout().get("control_bounds") or {}
                    self.check(
                        prefix + ".scrolling_to_end_swaps_fades",
                        all("overview-%s-fade-top" % n in cb1
                            and "overview-%s-fade-bottom" % n not in cb1
                            for n in panels),
                        {"fades": sorted(k for k in cb1 if "-fade-" in k)})
                    for n in panels:
                        f = cb1.get("overview-%s-fade-top" % n)
                        if f:
                            check_fade_geometry(prefix, n, "top", f,
                                                panels[n], layer_first[n])
            finally:
                d.quit()

        # ---- Empty state: top panels shrink, bottom panels still fill ----
        prefix = "overview.panels.empty.1280x800"
        d, _ = self.start_fixture(empty_path, "overview", "overview-panels-empty",
                                  width=1280, height=800)
        try:
            d.theme("light")
            panels, top, bottom = check_panels(
                prefix, d.layout().get("control_bounds") or {}, 1280, 800, False)
            if top is not None and all(panels.values()):
                half = (bottom - top) / 2.0
                self.check(prefix + ".empty_top_panels_shrink_to_content",
                           panels["sessions"]["h"] < half - 40.0
                           and panels["approvals"]["h"] < half - 40.0
                           and abs(panels["recent"]["y1"] - bottom) <= 0.5
                           and abs(panels["clients"]["y1"] - bottom) <= 0.5,
                           {"panels": panels, "half": half})
            self.check(prefix + ".no_page_scroll",
                       abs((d.layout().get("scroll") or {}).get("max_y", 0)) < 0.5,
                       {"scroll": d.layout().get("scroll")})
        finally:
            d.quit()

        # ---- Error state: banner is capped and panels still fit ----
        long_error = ("操作失败：" + "无法连接本地 egomcp 服务，请检查进程状态并重试。" * 12)
        for W, H in ((1280, 800), (720, 720)):
            prefix = "overview.panels.error.%dx%d" % (W, H)
            d, _ = self.start_fixture(
                fixture, "overview", "overview-panels-error-%dx%d" % (W, H),
                width=W, height=H)
            try:
                d.theme("light")
                seq0 = d.state()["model_meta"]["next_request_seq"]
                res, _ = self.click_control(
                    d, "ov-pause", W, H, prefix + ".click_pause")
                st = d.state()
                pause = next((r for r in self.requests_after(st, seq0)
                              if r.get("kind") == "Pause"), None)
                if pause:
                    d.respond_error(pause["seq"], "internal", long_error)
                    d.tick(120)
                st = d.state()
                cb = d.layout().get("control_bounds") or {}
                mcp = cb.get("overview-service-card-mcp")
                self.check(prefix + ".error_banner_capped",
                           res is not None and bool(pause)
                           and bool((st.get("overview") or {}).get("error"))
                           and bool(mcp)
                           and 0.0 < mcp["y0"] - 84.0 - 15.0 <= 72.5,
                           {"error": (st.get("overview") or {}).get("error"),
                            "mcp_card": mcp})
                self.check(prefix + ".no_page_scroll",
                           abs((d.layout().get("scroll") or {}).get("max_y", 0)) < 0.5,
                           {"scroll": d.layout().get("scroll")})
                if W >= 925:
                    check_panels(prefix, cb, W, H, False)
                else:
                    out = {}
                    for k, b in cb.items():
                        scroll_child = is_overview_scroll_child(k)
                        x_bad = b["x1"] > W + 0.5 or b["x0"] < -0.5
                        y_bad = (not scroll_child) and (
                            b["y1"] > H + 0.5 or b["y0"] < -0.5)
                        if x_bad or y_bad:
                            out[k] = b
                    self.check(prefix + ".no_cropped_recorded_controls", not out,
                               {"out_of_window": out})
            finally:
                d.quit()

        # ---- Narrow layout scrolls inside the workspace, never the page ----
        for W, H in ((720, 800), (760, 720)):
            prefix = "overview.panels.narrow.%dx%d" % (W, H)
            d, _ = self.start_fixture(
                fixture, "overview", "overview-panels-narrow-%dx%d" % (W, H),
                width=W, height=H)
            try:
                d.theme("light")
                layout = d.layout()
                scroll = layout.get("scroll") or {}
                self.check(prefix + ".no_page_scroll",
                           bool(scroll) and abs(scroll.get("max_y", 0)) < 0.5
                           and abs(scroll.get("height", 0) - (H - 66.0)) <= 0.5,
                           {"scroll": scroll})
                cb = layout.get("control_bounds") or {}
                titles = {k: b for k, b in cb.items()
                          if k.startswith("overview-recent-title-")}
                self.check(prefix + ".recent_titles_readable",
                           len(titles) == 5
                           and all(b["w"] >= 120.0
                                   and b["x1"] <= W - 24.0
                                   for b in titles.values()),
                           {"titles": titles})
                before = d.shot(str(shots_dir / (
                    "overview-panels-narrow-%dx%d-before.png" % (W, H))))
                d.scroll(W - 80.0, H - 60.0, -300.0)
                d.tick(60)
                after = d.shot(str(shots_dir / (
                    "overview-panels-narrow-%dx%d-after.png" % (W, H))))
                self.check(prefix + ".workspace_scrolls_internally",
                           Path(before["path"]).read_bytes()
                           != Path(after["path"]).read_bytes()
                           and abs((d.layout().get("scroll") or {}).get("max_y", 0)) < 0.5,
                           {"page_scroll": d.layout().get("scroll")})
            finally:
                d.quit()

    def run_overview_icon_actions(self, fixture):
        """Overview MCP card compact icon-only actions: inline copy next to
        the URL, doctor/pause group in the card header with tooltips/aria
        hints, pause/resume icon hint switching, and no manual refresh icon."""
        fix = json.loads(Path(fixture).read_text(encoding="utf-8"))
        expected = {
            "ov-copy-url": "复制接入地址",
            "ov-doctor": "运行 Doctor 诊断",
            "ov-pause": "暂停服务",
        }
        for W, H in [(1280, 800), (720, 800), (760, 800), (800, 800)]:
            tag = "overview-actions-%dx%d" % (W, H)
            d, _ = self.start_fixture(fixture, "overview", tag, width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                layout = d.layout()
                cb = layout.get("control_bounds") or {}
                hints = (st.get("theme") or {}).get("icon_hints") or {}
                prefix = "overview.actions.%dx%d" % (W, H)
                for ctrl, label in expected.items():
                    b = cb.get(ctrl)
                    self.check(prefix + ".icon_button." + ctrl,
                               bool(b) and 20.0 <= b["w"] <= 32.0 and 20.0 <= b["h"] <= 32.0
                               and b["x0"] >= 208.0 and b["x1"] <= W - 6.0 + 0.5
                               and b["y0"] >= 66.0 and b["y1"] <= H - 6.0 + 0.5
                               and hints.get(ctrl) == label,
                               {"bounds": b, "hint": hints.get(ctrl)})
                url_b = cb.get("overview-url")
                copy_b = cb.get("ov-copy-url")
                self.check(prefix + ".copy_inline_right_of_url",
                           bool(url_b) and bool(copy_b)
                           and copy_b["x0"] >= url_b["x1"] - 0.5
                           and copy_b["x0"] - url_b["x1"] <= 8.5
                           and url_b["w"] < 400.0
                           and abs((copy_b["y0"] + copy_b["y1"]) / 2.0
                                   - (url_b["y0"] + url_b["y1"]) / 2.0) <= 10.0,
                           {"url": url_b, "copy": copy_b})
                if (W, H) == (1280, 800):
                    shots_dir = self.out / "screenshots" / "overview"
                    shots_dir.mkdir(parents=True, exist_ok=True)
                    p = shots_dir / "1280x800-copy-inline.png"
                    r = d.shot(str(p))
                    self.check(prefix + ".copy_inline_screenshot_dims",
                               r.get("dims") == [W * 2, H * 2], r)
                    self.artifacts.setdefault("overview_screenshots", []).append(p.name)
                self.check(prefix + ".refresh_icon_removed",
                           cb.get("ov-refresh") is None
                           and hints.get("ov-refresh") is None,
                           {"bounds": cb.get("ov-refresh"),
                            "hint": hints.get("ov-refresh")})
                action_bounds = [cb.get(k) for k in ("ov-doctor", "ov-pause")]
                mcp_card = cb.get("overview-service-card-mcp")
                self.check(prefix + ".action_group_in_mcp_card_header",
                           all(action_bounds) and bool(mcp_card)
                           and abs(action_bounds[0]["y0"] - action_bounds[1]["y0"]) <= 0.5
                           and action_bounds[0]["x1"] <= action_bounds[1]["x0"]
                           and action_bounds[0]["x0"] >= mcp_card["x0"]
                           and action_bounds[0]["y0"] >= mcp_card["y0"]
                           and action_bounds[1]["x1"] <= mcp_card["x1"] - 16.0 + 0.5
                           and action_bounds[1]["x1"] >= mcp_card["x1"] - 16.0 - 30.0,
                           {"actions": action_bounds, "mcp_card": mcp_card})
                # Doctor click stays functional (manual refresh is automatic).
                before = d.state()["model_meta"]["next_request_seq"]
                res, _ = self.click_recorded(d, "ov-doctor", prefix + ".click_ov-doctor", W, H)
                after = d.state()
                reqs = self.requests_after(after, before)
                self.check(prefix + ".click_ov-doctor_sends_request",
                           res is not None and any(r.get("kind") == "Doctor" for r in reqs),
                           {"requests": [r.get("kind") for r in reqs]})
                # Pause click switches icon hint to resume; resume switches back.
                before = d.state()["model_meta"]["next_request_seq"]
                self.click_recorded(d, "ov-pause", prefix + ".click_pause", W, H)
                st = d.state()
                pause_req = next((r for r in self.requests_after(st, before)
                                  if r.get("kind") == "Pause"), None)
                self.check(prefix + ".pause_click_request",
                           bool(pause_req) and (pause_req.get("params") or {}).get("paused") is True,
                           {"request": pause_req})
                if pause_req:
                    status = json.loads(json.dumps(fix["status"]))
                    status["paused"] = True
                    d.respond(pause_req["seq"], status)
                    d.tick(9000)
                    st = d.state()
                    hints = (st.get("theme") or {}).get("icon_hints") or {}
                    self.check(prefix + ".pause_hint_switches_to_resume",
                               hints.get("ov-pause") == "恢复服务",
                               {"hints": hints})
                    before2 = st["model_meta"]["next_request_seq"]
                    self.click_recorded(d, "ov-pause", prefix + ".click_resume", W, H)
                    st2 = d.state()
                    resume_req = next((r for r in self.requests_after(st2, before2)
                                       if r.get("kind") == "Pause"), None)
                    self.check(prefix + ".resume_click_request",
                               bool(resume_req) and (resume_req.get("params") or {}).get("paused") is False,
                               {"request": resume_req})
                    if resume_req:
                        status2 = json.loads(json.dumps(fix["status"]))
                        status2["paused"] = False
                        d.respond(resume_req["seq"], status2)
                        d.tick(9000)
                        st3 = d.state()
                        hints3 = (st3.get("theme") or {}).get("icon_hints") or {}
                        self.check(prefix + ".resume_hint_switches_back_to_pause",
                                   hints3.get("ov-pause") == "暂停服务",
                                   {"hints": hints3})
                # Copy inline icon keeps existing clipboard + notice behavior.
                d.tick(9000)
                before3 = d.state()["model_meta"]["next_request_seq"]
                self.click_recorded(d, "ov-copy-url", prefix + ".click_copy", W, H)
                st = d.state()
                url = fix["settings"]["url"]
                self.check(prefix + ".copy_click_behavior_unchanged",
                           st.get("clipboard") == url
                           and st.get("clipboard_notice") == "已复制接入 URL：" + url
                           and st["model_meta"]["next_request_seq"] == before3,
                           {"clipboard": st.get("clipboard"),
                            "notice": st.get("clipboard_notice"),
                            "seq": st["model_meta"]["next_request_seq"]})
            finally:
                d.quit()

        # Long URL (stress fixture) must truncate before the inline copy
        # button while keeping the copy icon visible inside narrow windows.
        stress_path = Path(self.args.stress_fixture).resolve()
        if stress_path.is_file():
            for W, H in [(1280, 800), (720, 800)]:
                tag = "overview-actions-stress-%dx%d" % (W, H)
                d, _ = self.start_fixture(stress_path, "overview", tag, width=W, height=H)
                try:
                    d.theme("light")
                    cb = d.layout().get("control_bounds") or {}
                    url_b = cb.get("overview-url")
                    copy_b = cb.get("ov-copy-url")
                    self.check("overview.actions.stress.%dx%d.copy_inline_truncated_url" % (W, H),
                               bool(url_b) and bool(copy_b)
                               and copy_b["x0"] >= url_b["x1"] - 0.5
                               and copy_b["x0"] - url_b["x1"] <= 8.5
                               and copy_b["x1"] <= W - 6.0 + 0.5
                               and abs((copy_b["y0"] + copy_b["y1"]) / 2.0
                                       - (url_b["y0"] + url_b["y1"]) / 2.0) <= 10.0,
                               {"url": url_b, "copy": copy_b})
                finally:
                    d.quit()

    def run_ppy44_features(self, fixture):
        """PPY-44 feature coverage: notification center/TTL/persistence,
        drawer overlay occlusion, listen-mode linkage/external_url, multi-select
        audit filters/500 limit, and audit.updated realtime refresh."""
        # ---- Notifications: TTL, cap, persistence, drawer, occlusion ----
        d, env = self.start_fixture(fixture, "overview", "ppy44-notifications")
        try:
            d.theme("light")
            s0 = d.state()
            self.check("ppy44.notifications.empty_initially",
                       not s0["notifications"]["items"] and s0["notifications"]["unread"] == 0,
                       s0["notifications"])
            for seq in (1, 2, 3, 4):
                status = "success" if seq % 2 == 1 else "error"
                d.push_event("audit.updated", seq, {
                    "id": "req_%d" % seq, "tool": "browser.open",
                    "mcp_method": "tools/call", "result_status": status,
                })
            d.push_event("audit.updated", 4, {
                "id": "dup", "tool": "browser.open",
                "mcp_method": "tools/call", "result_status": "success",
            })
            s = d.state()
            ids = [n["id"] for n in s["notifications"]["items"]]
            self.check("ppy44.notifications.push_dedup_and_three_toast_cap",
                       len(ids) == 4 and len(set(ids)) == 4
                       and len(s["notifications"]["toasts"]) == 3
                       and s["notifications"]["toasts"] == ids[:3]
                       and s["notifications"]["unread"] == 4,
                       {"ids": ids, "toasts": s["notifications"]["toasts"],
                        "unread": s["notifications"]["unread"]})
            d.layout()
            persisted = Path(env["EGOMCP_DATA_DIR"]) / "desktop-notifications.json"
            saved = {}
            if persisted.is_file():
                try:
                    saved = json.loads(persisted.read_text(encoding="utf-8"))
                except Exception:
                    saved = {}
            self.check("ppy44.notifications.persisted_to_disk",
                       len(saved.get("items") or []) == 4,
                       {"path": str(persisted), "saved_items": len(saved.get("items") or [])})
            d.tick(4100)
            s = d.state()
            toasts_4s = [n["id"] for n in s["notifications"]["items"]
                         if n["id"] in s["notifications"]["toasts"]]
            self.check("ppy44.notifications.success_info_ttl_4s",
                       len(s["notifications"]["toasts"]) == 2
                       and all(s["notifications"]["items"][ids.index(t)]["level"] == "error"
                               for t in s["notifications"]["toasts"]),
                       {"toasts": s["notifications"]["toasts"], "levels": [(n["id"], n["level"]) for n in s["notifications"]["items"]]})
            d.tick(4100)
            s = d.state()
            self.check("ppy44.notifications.warning_error_ttl_8s",
                       s["notifications"]["toasts"] == [] and len(s["notifications"]["items"]) == 4,
                       {"toasts": s["notifications"]["toasts"], "items": len(s["notifications"]["items"])})
            seq_before = s["model_meta"]["next_request_seq"]
            self.click_header_control(d, "notifications-bell", 1280, 800,
                                      "ppy44.notifications.open_drawer")
            s = d.state()
            self.check("ppy44.notifications.drawer_opens",
                       (s.get("theme") or {}).get("notifications_open") is True,
                       {"theme": s.get("theme")})
            cb = d.layout().get("control_bounds") or {}
            hints = (s.get("theme") or {}).get("icon_hints") or {}
            title_btns = {k: cb.get(k) for k in
                          ("notifications-mark-all-read", "notifications-clear",
                           "notifications-close")}
            self.check("ppy44.notifications.titlebar_icon_buttons",
                       all(bool(b) and 20.0 <= b["w"] <= 32.0 and 20.0 <= b["h"] <= 32.0
                           for b in title_btns.values())
                       and abs(title_btns["notifications-mark-all-read"]["y0"]
                               - title_btns["notifications-clear"]["y0"]) <= 0.5
                       and abs(title_btns["notifications-clear"]["y0"]
                               - title_btns["notifications-close"]["y0"]) <= 0.5
                       and title_btns["notifications-mark-all-read"]["x1"]
                       <= title_btns["notifications-clear"]["x0"]
                       and title_btns["notifications-clear"]["x1"]
                       <= title_btns["notifications-close"]["x0"]
                       and title_btns["notifications-close"]["x1"] >= 1280 - 16 - 2
                       and hints.get("notifications-mark-all-read") == "全部标记已读"
                       and hints.get("notifications-clear") == "清空历史",
                       {"buttons": title_btns, "hints": hints})
            chips = {k: cb.get("notifications-filter-" + k) for k in
                     ("all", "success", "info", "warning", "error")}
            self.check("ppy44.notifications.filter_row_right_aligned",
                       all(bool(b) and b["y0"] >= title_btns["notifications-close"]["y1"]
                           and b["x0"] >= 1280 - 380 + 16
                           and b["x1"] <= 1280 - 16 + 0.5
                           for b in chips.values())
                       and all(abs(chips[k]["y0"] - chips["all"]["y0"]) <= 0.5
                               for k in chips)
                       and chips["all"]["x0"] <= chips["success"]["x0"] <= chips["info"]["x0"]
                       <= chips["warning"]["x0"] <= chips["error"]["x0"]
                       and chips["error"]["x1"] >= 1280 - 16 - 2,
                       {"chips": chips, "close": title_btns["notifications-close"]})
            self.click_recorded(d, "notifications-filter-error",
                                "ppy44.notifications.filter_error_chip")
            s = d.state()
            self.check("ppy44.notifications.drawer_overlay_blocks_underlying_click",
                       (s.get("theme") or {}).get("notification_filter") == "error"
                       and s["model_meta"]["next_request_seq"] == seq_before,
                       {"filter": (s.get("theme") or {}).get("notification_filter"),
                        "seq_before": seq_before,
                        "seq_after": s["model_meta"]["next_request_seq"]})
            self.click_recorded(d, "notifications-mark-all-read",
                                "ppy44.notifications.mark_all_read")
            s = d.state()
            self.check("ppy44.notifications.mark_all_read",
                       s["notifications"]["unread"] == 0, s["notifications"])
            self.click_recorded(d, "notifications-clear", "ppy44.notifications.clear")
            s = d.state()
            self.check("ppy44.notifications.clear_history",
                       s["notifications"]["items"] == [] and s["notifications"]["unread"] == 0,
                       s["notifications"])
            self.click_recorded(d, "notifications-close", "ppy44.notifications.close_drawer")
            s = d.state()
            self.check("ppy44.notifications.drawer_closes",
                       (s.get("theme") or {}).get("notifications_open") is False,
                       {"theme": s.get("theme")})
            # Manual toast dismiss after a new realtime event.
            d.push_event("audit.updated", 5, {
                "id": "req_5", "tool": "browser.click",
                "mcp_method": "tools/call", "result_status": "success",
            })
            s = d.state()
            toast_ids = s["notifications"]["toasts"]
            self.check("ppy44.notifications.new_toast_visible", len(toast_ids) == 1,
                       {"toasts": toast_ids})
            if toast_ids:
                self.click_recorded(d, "toast-dismiss-%d" % toast_ids[0],
                                    "ppy44.notifications.dismiss_toast")
                s = d.state()
                self.check("ppy44.notifications.dismiss_removes_toast_keeps_history",
                           s["notifications"]["toasts"] == []
                           and len(s["notifications"]["items"]) == 1
                           and s["notifications"]["items"][0]["dismissed"] is True,
                           s["notifications"])
        finally:
            d.quit()

        # ---- Notification drawer layout at narrow widths ----
        for W, H in ((720, 800), (760, 800)):
            d, _ = self.start_fixture(fixture, "overview", "ppy44-drawer-%dx%d" % (W, H),
                                      width=W, height=H)
            try:
                d.theme("light")
                self.click_header_control(d, "notifications-bell", W, H,
                                          "ppy44.notifications.narrow_%dx%d.bell" % (W, H))
                st = d.state()
                cb = d.layout().get("control_bounds") or {}
                prefix = "ppy44.notifications.narrow_%dx%d" % (W, H)
                self.check(prefix + ".drawer_open",
                           (st.get("theme") or {}).get("notifications_open") is True,
                           {"theme": st.get("theme")})
                for ctrl in ("notifications-mark-all-read", "notifications-clear",
                             "notifications-close"):
                    b = cb.get(ctrl)
                    self.check(prefix + ".titlebar_button." + ctrl,
                               bool(b) and 20.0 <= b["w"] <= 32.0 and 20.0 <= b["h"] <= 32.0
                               and b["x0"] >= W - 380 and b["x1"] <= W - 6 + 0.5,
                               {"bounds": b})
                chips = {k: cb.get("notifications-filter-" + k) for k in
                         ("all", "success", "info", "warning", "error")}
                self.check(prefix + ".filter_row_right_aligned",
                           all(bool(b) and b["x0"] >= W - 380 + 16 - 0.5
                               and b["x1"] <= W - 16 + 0.5 for b in chips.values())
                           and chips["error"]["x1"] >= W - 16 - 2,
                           {"chips": chips})
            finally:
                d.quit()

        # ---- Settings: mode linkage, external_url, chain placeholder ----
        d, _ = self.start_fixture(fixture, "settings", "ppy44-settings")
        try:
            d.theme("light")
            s0 = d.state()
            self.check("ppy44.settings.initial_preview",
                       s0["settings"]["preview"]["pending"] is False
                       and s0["settings"]["preview"]["local_url"] == "http://127.0.0.1:38999/mcp",
                       s0["settings"].get("preview"))
            self.click_control(d, "net-mode-reverse_proxy", 1280, 800,
                               "ppy44.settings.select_reverse_proxy")
            s = d.state()
            form = s["settings"]["form"]
            self.check("ppy44.settings.reverse_proxy_linkage",
                       form["network_mode"] == "reverse_proxy"
                       and form["listen_host"] == "127.0.0.1"
                       and form["external_url"] == ""
                       and form["allowed_hosts"] == ""
                       and form["allowed_origins"] == ""
                       and s["settings"]["preview"]["pending"] is True
                       and s["settings"]["preview"]["access_url"] == ""
                       and "external_url_required" in (s["settings"].get("validation_error") or ""),
                       {"form": form, "preview": s["settings"].get("preview"),
                        "validation_error": s["settings"].get("validation_error")})
            chain = s["settings"].get("chain_preview") or ""
            self.check("ppy44.settings.chain_preview_short_empty_placeholder",
                       "外部接入 URL 待配置" in chain
                       and "未设置可复制的外部接入 URL" not in chain,
                       {"chain_preview": chain})
            d.cmd("focus settings-external-url")
            d.type_text("https://mcp.example.test/mcp")
            s = d.state()
            self.check("ppy44.settings.external_url_preview_updates",
                       s["settings"]["form"]["external_url"] == "https://mcp.example.test/mcp"
                       and s["settings"]["preview"]["access_url"] == "https://mcp.example.test/mcp"
                       and s["settings"]["preview"]["host_suggestion"] == "mcp.example.test"
                       and s["settings"]["preview"]["origin_suggestion"] == "https://mcp.example.test"
                       and s["settings"].get("validation_error") is None,
                       {"form": s["settings"]["form"], "preview": s["settings"].get("preview"),
                        "validation_error": s["settings"].get("validation_error")})
            # Re-clicking the already-selected card must not wipe draft edits.
            self.click_control(d, "net-mode-reverse_proxy", 1280, 800,
                               "ppy44.settings.reclick_selected_mode")
            s = d.state()
            self.check("ppy44.settings.reclick_keeps_manual_edits",
                       s["settings"]["form"]["external_url"] == "https://mcp.example.test/mcp",
                       s["settings"]["form"])
            # The settings page scrolls; bring the suggestion button into view.
            for _ in range(8):
                b = ((d.layout().get("control_bounds") or {})
                     .get("settings-apply-url-suggestions"))
                if b and b["y0"] >= 66 and b["y1"] <= 800 - 6:
                    break
                d.scroll(1200, 600, -200)
            self.click_control(d, "settings-apply-url-suggestions", 1280, 800,
                               "ppy44.settings.apply_url_suggestions")
            s = d.state()
            self.check("ppy44.settings.url_suggestions_merge_into_whitelists",
                       s["settings"]["form"]["allowed_hosts"] == "mcp.example.test"
                       and s["settings"]["form"]["allowed_origins"] == "https://mcp.example.test",
                       s["settings"]["form"])
            seq_before = s["model_meta"]["next_request_seq"]
            self.click_header_control(d, "settings-save", 1280, 800, "ppy44.settings.save")
            s = d.state()
            reqs = self.requests_after(s, seq_before)
            update = next((r for r in reqs if r.get("kind") == "SettingsUpdate"), None)
            params = (update or {}).get("params") or {}
            self.check("ppy44.settings.save_payload_links_external_url_and_whitelists",
                       bool(update)
                       and params.get("network_mode") == "reverse_proxy"
                       and params.get("external_url") == "https://mcp.example.test/mcp"
                       and params.get("allowed_hosts") == ["mcp.example.test"]
                       and params.get("allowed_origins") == ["https://mcp.example.test"],
                       {"params": params})
            # Let the toasts from apply/save expire so they no longer overlay
            # the top-right mode card.
            d.tick(9000)
            # Scroll back to the top for the mode cards.
            for _ in range(8):
                b = ((d.layout().get("control_bounds") or {}).get("net-mode-vpn"))
                if b and b["y0"] >= 66 and b["y1"] <= 800 - 6:
                    break
                d.scroll(1200, 600, 250)
            self.click_control(d, "net-mode-vpn", 1280, 800, "ppy44.settings.select_vpn")
            s = d.state()
            form = s["settings"]["form"]
            self.check("ppy44.settings.vpn_linkage",
                       form["listen_host"] == "0.0.0.0"
                       and form["external_url"] == ""
                       and form["allowed_hosts"] == ""
                       and form["allowed_origins"] == ""
                       and s["settings"]["preview"]["pending"] is True
                       and s["settings"].get("validation_error") is None,
                       {"form": form, "preview": s["settings"].get("preview"),
                        "validation_error": s["settings"].get("validation_error")})
            self.click_control(d, "net-mode-dev_plaintext", 1280, 800,
                               "ppy44.settings.select_dev_plaintext")
            s = d.state()
            self.check("ppy44.settings.dev_plaintext_confirms_remote",
                       s["settings"]["form"]["dev_allow_plaintext_remote"] is True
                       and s["settings"]["form"]["listen_host"] == "0.0.0.0",
                       s["settings"]["form"])
            self.click_control(d, "net-mode-loopback", 1280, 800,
                               "ppy44.settings.select_loopback")
            s = d.state()
            form = s["settings"]["form"]
            self.check("ppy44.settings.loopback_linkage",
                       form["listen_host"] == "127.0.0.1"
                       and form["dev_allow_plaintext_remote"] is False
                       and form["allowed_hosts"] == "localhost:38999, 127.0.0.1:38999, [::1]:38999"
                       and form["allowed_origins"] == "http://localhost:38999, http://127.0.0.1:38999, http://[::1]:38999",
                       form)
        finally:
            d.quit()

        # ---- Approval dialog control bounds (N-01) ----
        d, _ = self.start_fixture(fixture, "approval-dialog", "ppy44-approval-controls")
        try:
            d.theme("light")
            cb = d.layout().get("control_bounds") or {}
            for ctrl in ("approval-reject", "approval-cancel", "approval-approve"):
                b = cb.get(ctrl)
                self.check("ppy44.approval." + ctrl + ".bounds_recorded",
                           bool(b) and b["w"] > 0 and b["h"] > 0
                           and b["x0"] >= 0 and b["x1"] <= 1280.5
                           and b["y0"] >= 0 and b["y1"] <= 800.5,
                           {"bounds": b})
        finally:
            d.quit()

        # ---- Audit: scheme A toolbar, multi-select dropdowns, clear refresh ----
        d, _ = self.start_fixture(fixture, "history", "ppy44-audit")
        try:
            d.theme("light")
            s0 = d.state()
            self.check("ppy44.audit.page_size_500",
                       s0["audit"]["page"]["page_size"] == 500,
                       {"page_size": s0["audit"]["page"]["page_size"]})
            cb0 = d.layout().get("control_bounds") or {}
            time_b = cb0.get("audit-row-time-req_resume_01")
            tool_b = cb0.get("audit-row-tool-req_resume_01")
            self.check("ppy44.history.row_timestamp_single_line",
                       bool(time_b) and time_b["h"] <= 20.0 and time_b["w"] >= 50.0,
                       {"bounds": time_b})
            self.check("ppy44.history.row_tool_column_adaptive",
                       bool(tool_b) and tool_b["w"] >= 90.0 and tool_b["h"] <= 28.0,
                       {"bounds": tool_b})
            self.check("ppy44.audit.no_pagination_controls",
                       "audit-next" not in cb0 and "audit-prev" not in cb0,
                       {})
            a_row = ("audit-tool-field", "audit-key-field", "audit-session-field",
                     "audit-status-dropdown", "audit-decision-dropdown",
                     "audit-filter-divider", "audit-query", "audit-clear",
                     "audit-match-count")
            a_bounds = {k: cb0.get(k) for k in a_row}
            centers = [(b["y0"] + b["y1"]) / 2.0 for b in a_bounds.values() if b]
            ordered = all(
                a_bounds[a] and a_bounds[b]
                and a_bounds[a]["x1"] <= a_bounds[b]["x0"] + 0.5
                for a, b in zip(a_row, a_row[1:])
            )
            self.check("ppy44.audit.scheme_a_single_row_layout",
                       all(bool(b) and b["w"] > 0 and b["h"] > 0
                           for b in a_bounds.values())
                       and len(centers) == len(a_row)
                       and max(centers) - min(centers) <= 3.0
                       and ordered
                       and "audit-filter-toggle" not in cb0
                       and a_bounds["audit-tool-field"]["w"] >= 110.0
                       and a_bounds["audit-key-field"]["w"] >= 110.0
                       and a_bounds["audit-session-field"]["w"] >= 110.0,
                       {"bounds": a_bounds, "centers": centers, "ordered": ordered})
            labels0 = s0["audit"].get("labels") or {}
            self.check("ppy44.audit.scheme_a_default_labels",
                       labels0.get("status") == "全部状态"
                       and labels0.get("decision") == "全部决策"
                       and labels0.get("match_count") == "9",
                       {"labels": labels0})
            self.click_control(d, "audit-status-dropdown", 1280, 800,
                               "ppy44.audit.open_status_dropdown")
            self.click_control(d, "audit-status-select-all", 1280, 800,
                               "ppy44.audit.status_select_all")
            s = d.state()
            self.check("ppy44.audit.status_select_all_sets_four",
                       s["audit"]["filter_form"]["statuses"] ==
                       ["success", "error", "denied", "timeout"]
                       and (s["audit"].get("labels") or {}).get("status") == "状态 · 4",
                       {"form": s["audit"]["filter_form"],
                        "labels": s["audit"].get("labels")})
            self.click_control(d, "audit-status-clear-selection", 1280, 800,
                               "ppy44.audit.status_clear_selection")
            s = d.state()
            self.check("ppy44.audit.status_clear_selection_empties",
                       s["audit"]["filter_form"]["statuses"] == []
                       and (s["audit"].get("labels") or {}).get("status") == "全部状态",
                       {"form": s["audit"]["filter_form"],
                        "labels": s["audit"].get("labels")})
            self.click_control(d, "audit-status-option-success", 1280, 800,
                               "ppy44.audit.toggle_status_success")
            self.click_control(d, "audit-status-option-error", 1280, 800,
                               "ppy44.audit.toggle_status_error")
            self.click_control(d, "audit-decision-dropdown", 1280, 800,
                               "ppy44.audit.open_decision_dropdown")
            self.click_control(d, "audit-decision-option-allow", 1280, 800,
                               "ppy44.audit.toggle_decision_allow")
            s = d.state()
            self.check("ppy44.audit.multi_select_form_state",
                       s["audit"]["filter_form"]["statuses"] == ["success", "error"]
                       and s["audit"]["filter_form"]["decisions"] == ["allow"]
                       and (s["audit"].get("labels") or {}).get("status") == "状态 · 2"
                       and (s["audit"].get("labels") or {}).get("decision") == "决策 · 1",
                       {"form": s["audit"]["filter_form"],
                        "labels": s["audit"].get("labels")})
            seq_before = s["model_meta"]["next_request_seq"]
            self.click_control(d, "audit-query", 1280, 800, "ppy44.audit.query")
            s = d.state()
            reqs = self.requests_after(s, seq_before)
            query = next((r for r in reqs if r.get("kind") == "AuditQuery"), None)
            params = (query or {}).get("params") or {}
            self.check("ppy44.audit.query_sends_arrays_and_limit_500",
                       bool(query)
                       and params.get("statuses") == ["success", "error"]
                       and params.get("decisions") == ["allow"]
                       and params.get("limit") == 500
                       and "cursor" not in params,
                       {"params": params})
            seq_clear = s["model_meta"]["next_request_seq"]
            self.click_control(d, "audit-clear", 1280, 800, "ppy44.audit.clear")
            s = d.state()
            clear_reqs = self.requests_after(s, seq_clear)
            clear_query = next((r for r in clear_reqs if r.get("kind") == "AuditQuery"), None)
            clear_params = (clear_query or {}).get("params") or {}
            self.check("ppy44.audit.clear_resets_and_refreshes_unfiltered",
                       s["audit"]["filter_form"]["statuses"] == []
                       and s["audit"]["filter_form"]["decisions"] == []
                       and s["audit"]["filter_form"]["tool"] == ""
                       and s["audit"]["filter"]["statuses"] == []
                       and s["audit"]["filter"]["decisions"] == []
                       and bool(clear_query)
                       and clear_params.get("limit") == 500
                       and "statuses" not in clear_params
                       and "decisions" not in clear_params
                       and "tool" not in clear_params
                       and any(r.get("kind") == "AuditStats" for r in clear_reqs)
                       and (s["audit"].get("labels") or {}).get("status") == "全部状态"
                       and (s["audit"].get("labels") or {}).get("decision") == "全部决策",
                       {"form": s["audit"]["filter_form"],
                        "filter": s["audit"]["filter"],
                        "params": clear_params,
                        "kinds": [r.get("kind") for r in clear_reqs]})
            # Unsubmitted draft edits must survive realtime refresh; refresh
            # uses the applied (cleared/unfiltered) filter.
            d.cmd("focus audit-tool")
            d.type_text("draft_keep")
            s = d.state()
            self.check("ppy44.audit.draft_edit_recorded",
                       s["audit"]["filter_form"]["tool"] == "draft_keep",
                       {"form": s["audit"]["filter_form"]})
            seq_before = s["model_meta"]["next_request_seq"]
            payload = {"type": "push_event_refresh", "event": "audit.updated", "seq": 50,
                       "data": {"id": "req_new", "tool": "browser.open",
                                "mcp_method": "tools/call", "result_status": "success"}}
            d.cmd("message " + json.dumps(payload, ensure_ascii=False))
            s = d.state()
            reqs = self.requests_after(s, seq_before)
            kinds = [r.get("kind") for r in reqs]
            refresh = next((r for r in reqs if r.get("kind") == "AuditRefresh"), None)
            refresh_params = (refresh or {}).get("params") or {}
            self.check("ppy44.audit.audit_updated_triggers_background_refresh",
                       bool(refresh)
                       and refresh.get("origin") == "Background"
                       and refresh_params.get("limit") == 500
                       and "statuses" not in refresh_params
                       and "decisions" not in refresh_params
                       and "tool" not in refresh_params
                       and "AuditStats" in kinds
                       and "OverviewRecent" in kinds,
                       {"kinds": kinds, "params": refresh_params})
            self.check("ppy44.audit.audit_updated_preserves_draft",
                       s["audit"]["filter_form"]["tool"] == "draft_keep"
                       and s["audit"]["filter"]["tool"] == "",
                       {"form": s["audit"]["filter_form"],
                        "filter": s["audit"]["filter"]})
            self.check("ppy44.audit.audit_updated_realtime_notification",
                       any(n.get("source") == "实时请求" for n in s["notifications"]["items"]),
                       s["notifications"]["items"][:3])
        finally:
            d.quit()

    def run_audit_filter_toolbar(self, fixture):
        """Filter toolbar optimization: scheme A (desktop single-row compact
        bar) at >=1120px, scheme B (summary bar + overlay filter panel) below;
        multi-select select-all/clear; clear refreshes unfiltered immediately;
        500+ match-count cap and screenshots."""
        shots_dir = self.out / "screenshots" / "history"
        shots_dir.mkdir(parents=True, exist_ok=True)
        fixture_data = json.loads(Path(fixture).read_text(encoding="utf-8"))

        # ---- Scheme A: desktop single-row compact toolbar + 500+ count ----
        d, _ = self.start_fixture(fixture, "history", "filter-toolbar-a")
        try:
            d.theme("light")
            s0 = d.state()
            layout = d.layout()
            cb = layout.get("control_bounds") or {}
            keys = ("audit-tool-field", "audit-key-field", "audit-session-field",
                    "audit-status-dropdown", "audit-decision-dropdown",
                    "audit-filter-divider", "audit-query", "audit-clear",
                    "audit-match-count")
            b = {k: cb.get(k) for k in keys}
            centers = [(x["y0"] + x["y1"]) / 2.0 for x in b.values() if x]
            self.check("filter_toolbar.a_single_row_with_divider_grouping",
                       all(bool(x) and x["w"] > 0 and x["h"] > 0 for x in b.values())
                       and len(centers) == len(keys)
                       and max(centers) - min(centers) <= 3.0
                       and all(b[a]["x1"] <= b[z]["x0"] + 0.5
                               for a, z in zip(keys, keys[1:]))
                       and b["audit-decision-dropdown"]["x1"] < b["audit-filter-divider"]["x0"]
                       and b["audit-filter-divider"]["x1"] < b["audit-query"]["x0"]
                       and b["audit-query"]["x1"] < b["audit-clear"]["x0"]
                       and b["audit-clear"]["x1"] < b["audit-match-count"]["x0"],
                       {"bounds": b, "centers": centers})
            path = shots_dir / "1280x800-scheme-a-filter-toolbar.png"
            shot = d.shot(str(path))
            self.check("filter_toolbar.a_screenshot_dims",
                       shot.get("dims") == [2560, 1600], shot)
            self.artifacts.setdefault("filter_toolbar_screenshots", []).append(path.name)
            # Esc closes scheme-A multi-select dropdowns (and any other menu).
            self.click_control(d, "audit-status-dropdown", 1280, 800,
                               "filter_toolbar.a.open_status_for_escape")
            s_open = d.state()
            d.cmd("key escape")
            s_esc = d.state()
            cb_esc = d.layout().get("control_bounds") or {}
            self.check("filter_toolbar.a.escape_closes_status_dropdown",
                       (s_open.get("theme") or {}).get("audit_status_menu_open") is True
                       and (s_esc.get("theme") or {}).get("audit_status_menu_open") is False
                       and (s_esc.get("theme") or {}).get("audit_decision_menu_open") is False
                       and "audit-status-option-success" not in cb_esc
                       and "audit-status-select-all" not in cb_esc,
                       {"open_theme": s_open.get("theme"), "esc_theme": s_esc.get("theme")})
            self.click_control(d, "audit-decision-dropdown", 1280, 800,
                               "filter_toolbar.a.open_decision_for_escape")
            s_open = d.state()
            d.cmd("key escape")
            s_esc = d.state()
            cb_esc = d.layout().get("control_bounds") or {}
            self.check("filter_toolbar.a.escape_closes_decision_dropdown",
                       (s_open.get("theme") or {}).get("audit_decision_menu_open") is True
                       and (s_esc.get("theme") or {}).get("audit_decision_menu_open") is False
                       and (s_esc.get("theme") or {}).get("audit_status_menu_open") is False
                       and "audit-decision-option-allow" not in cb_esc,
                       {"open_theme": s_open.get("theme"), "esc_theme": s_esc.get("theme")})
            seq_before = s0["model_meta"]["next_request_seq"]
            self.click_control(d, "audit-query", 1280, 800, "filter_toolbar.a.query")
            s = d.state()
            q = next((r for r in self.requests_after(s, seq_before)
                      if r.get("kind") == "AuditQuery"), None)
            self.check("filter_toolbar.a.query_issued",
                       bool(q) and (q.get("params") or {}).get("limit") == 500,
                       {"request": q})
            if q:
                d.respond(q["seq"], {"items": [], "total": 650})
            s2 = d.state()
            labels = s2["audit"].get("labels") or {}
            cb2 = d.layout().get("control_bounds") or {}
            self.check("filter_toolbar.a.match_count_caps_at_500_plus",
                       s2["audit"]["page"]["total"] == 650
                       and labels.get("match_count") == "500+"
                       and bool(cb2.get("audit-match-count")),
                       {"total": s2["audit"]["page"]["total"],
                        "labels": labels,
                        "count_bounds": cb2.get("audit-match-count")})
        finally:
            d.quit()

        # ---- Scheme B: 720x720 summary bar + overlay filter panel ----
        W, H = 720, 720
        d, _ = self.start_fixture(fixture, "history", "filter-toolbar-b",
                                  width=W, height=H)
        try:
            d.theme("light")
            s0 = d.state()
            layout0 = d.layout()
            cb0 = layout0.get("control_bounds") or {}
            summary_keys = ("audit-filter-toggle", "audit-summary",
                            "audit-filter-divider", "audit-query",
                            "audit-clear", "audit-match-count")
            sb = {k: cb0.get(k) for k in summary_keys}
            self.check("filter_toolbar.b_summary_controls_visible",
                       all(bool(x) and x["x0"] >= 208.0 - 0.5
                           and x["x1"] <= W - 6.0 + 0.5
                           and x["y0"] >= 66.0 - 0.5
                           and x["y1"] <= H - 6.0 + 0.5
                           for x in sb.values())
                       and "audit-tool-field" not in cb0
                       and s0["audit"]["filter_form"]["tool"] == "navigate"
                       and "audit-filter-summary-empty" not in cb0
                       and sb["audit-filter-toggle"]["x1"] <= sb["audit-summary"]["x0"] + 0.5
                       and sb["audit-summary"]["x1"] <= sb["audit-filter-divider"]["x0"] + 0.5
                       and sb["audit-filter-divider"]["x1"] <= sb["audit-query"]["x0"] + 0.5
                       and sb["audit-query"]["x1"] <= sb["audit-clear"]["x0"] + 0.5
                       and sb["audit-clear"]["x1"] <= sb["audit-match-count"]["x0"] + 0.5,
                       {"bounds": sb, "form": s0["audit"]["filter_form"]})
            list_h0 = (layout0.get("audit_scroll") or {}).get("height", 0)
            self.click_control(d, "audit-filter-toggle", W, H,
                               "filter_toolbar.b.open_panel")
            s = d.state()
            layout1 = d.layout()
            cb1 = layout1.get("control_bounds") or {}
            self.check("filter_toolbar.b.panel_open_without_crushing_list",
                       (s.get("theme") or {}).get("audit_filter_panel_open") is True
                       and "audit-filter-panel" in cb1
                       and abs((layout1.get("audit_scroll") or {}).get("height", 0)
                               - list_h0) <= 0.5,
                       {"theme": s.get("theme"),
                        "panel": cb1.get("audit-filter-panel"),
                        "list_h_before": list_h0,
                        "list_h_open": (layout1.get("audit_scroll") or {}).get("height")})
            path_panel = shots_dir / "720x720-scheme-b-filter-panel.png"
            shot = d.shot(str(path_panel))
            self.check("filter_toolbar.b_panel_screenshot_dims",
                       shot.get("dims") == [1440, 1440], shot)
            self.artifacts.setdefault("filter_toolbar_screenshots", []).append(
                path_panel.name)
            # single-column fields
            tf = cb1.get("audit-tool-field")
            kf = cb1.get("audit-key-field")
            sf = cb1.get("audit-session-field")
            self.check("filter_toolbar.b.panel_single_column",
                       all(bool(x) for x in (tf, kf, sf))
                       and abs(tf["x0"] - kf["x0"]) <= 0.5
                       and kf["y0"] >= tf["y1"] - 0.5
                       and sf["y0"] >= kf["y1"] - 0.5,
                       {"tool": tf, "key": kf, "session": sf})
            # Esc closes the scheme-B panel alone, then panel + open dropdown
            # together (no stale dropdown left behind).
            d.cmd("key escape")
            s_esc = d.state()
            cb_esc = d.layout().get("control_bounds") or {}
            self.check("filter_toolbar.b.escape_closes_panel",
                       (s_esc.get("theme") or {}).get("audit_filter_panel_open") is False
                       and (s_esc.get("theme") or {}).get("audit_status_menu_open") is False
                       and "audit-filter-panel" not in cb_esc
                       and "audit-tool-field" not in cb_esc,
                       {"esc_theme": s_esc.get("theme")})
            self.click_control(d, "audit-filter-toggle", W, H,
                               "filter_toolbar.b.reopen_for_escape")
            self.click_control(d, "audit-status-dropdown", W, H,
                               "filter_toolbar.b.open_status_for_escape")
            s_open = d.state()
            d.cmd("key escape")
            s_esc2 = d.state()
            cb_esc2 = d.layout().get("control_bounds") or {}
            self.check("filter_toolbar.b.escape_closes_panel_and_dropdown",
                       (s_open.get("theme") or {}).get("audit_filter_panel_open") is True
                       and (s_open.get("theme") or {}).get("audit_status_menu_open") is True
                       and (s_esc2.get("theme") or {}).get("audit_filter_panel_open") is False
                       and (s_esc2.get("theme") or {}).get("audit_status_menu_open") is False
                       and (s_esc2.get("theme") or {}).get("audit_decision_menu_open") is False
                       and "audit-filter-panel" not in cb_esc2
                       and "audit-status-option-success" not in cb_esc2,
                       {"open_theme": s_open.get("theme"), "esc_theme": s_esc2.get("theme")})
            self.click_control(d, "audit-filter-toggle", W, H,
                               "filter_toolbar.b.reopen_after_escape")
            # status multi-select: select all / clear / toggle options
            self.click_control(d, "audit-status-dropdown", W, H,
                               "filter_toolbar.b.open_status_menu")
            self.click_control(d, "audit-status-select-all", W, H,
                               "filter_toolbar.b.status_select_all")
            s = d.state()
            self.check("filter_toolbar.b.status_select_all",
                       s["audit"]["filter_form"]["statuses"] ==
                       ["success", "error", "denied", "timeout"]
                       and (s["audit"].get("labels") or {}).get("status") == "状态 · 4",
                       {"form": s["audit"]["filter_form"],
                        "labels": s["audit"].get("labels")})
            self.click_control(d, "audit-status-clear-selection", W, H,
                               "filter_toolbar.b.status_clear_selection")
            self.click_control(d, "audit-status-option-success", W, H,
                               "filter_toolbar.b.toggle_status_success")
            self.click_control(d, "audit-status-option-error", W, H,
                               "filter_toolbar.b.toggle_status_error")
            self.click_control(d, "audit-decision-dropdown", W, H,
                               "filter_toolbar.b.open_decision_menu")
            self.click_control(d, "audit-decision-select-all", W, H,
                               "filter_toolbar.b.decision_select_all")
            s = d.state()
            self.check("filter_toolbar.b.decision_select_all",
                       s["audit"]["filter_form"]["decisions"] == ["allow", "deny"]
                       and (s["audit"].get("labels") or {}).get("decision") == "决策 · 2",
                       {"form": s["audit"]["filter_form"],
                        "labels": s["audit"].get("labels")})
            self.click_control(d, "audit-decision-clear-selection", W, H,
                               "filter_toolbar.b.decision_clear_selection")
            self.click_control(d, "audit-decision-option-allow", W, H,
                               "filter_toolbar.b.toggle_decision_allow")
            s = d.state()
            self.check("filter_toolbar.b.multi_select_labels",
                       s["audit"]["filter_form"]["statuses"] == ["success", "error"]
                       and s["audit"]["filter_form"]["decisions"] == ["allow"]
                       and (s["audit"].get("labels") or {}).get("status") == "状态 · 2"
                       and (s["audit"].get("labels") or {}).get("decision") == "决策 · 1",
                       {"form": s["audit"]["filter_form"],
                        "labels": s["audit"].get("labels")})
            seq_query = s["model_meta"]["next_request_seq"]
            self.click_control(d, "audit-query", W, H, "filter_toolbar.b.query")
            s = d.state()
            reqs = self.requests_after(s, seq_query)
            q = next((r for r in reqs if r.get("kind") == "AuditQuery"), None)
            stats_req = next((r for r in reqs if r.get("kind") == "AuditStats"), None)
            params = (q or {}).get("params") or {}
            if q:
                d.respond(q["seq"], {"items": fixture_data["audit_page"]["items"],
                                     "total": fixture_data["audit_page"]["total"]})
            if stats_req:
                d.respond(stats_req["seq"], fixture_data["audit_stats"])
            # Query/stats success toasts reserve space above the workspace;
            # dismiss them before comparing the restored list height.
            self.dismiss_toasts(d, W, H)
            s = d.state()
            layout2 = d.layout()
            cb2 = layout2.get("control_bounds") or {}
            self.check("filter_toolbar.b.query_applies_draft_and_closes_panel",
                       bool(q)
                       and params.get("tool") == "navigate"
                       and params.get("statuses") == ["success", "error"]
                       and params.get("decisions") == ["allow"]
                       and params.get("limit") == 500
                       and (s.get("theme") or {}).get("audit_filter_panel_open") is False
                       and "audit-filter-panel" not in cb2
                       and "audit-filter-summary-empty" not in cb2
                       and abs((layout2.get("audit_scroll") or {}).get("height", 0)
                               - list_h0) <= 0.5,
                       {"params": params, "theme": s.get("theme"),
                        "list_h": (layout2.get("audit_scroll") or {}).get("height"),
                        "error": s["audit"].get("error")})
            s_after = cb2
            sum_b = s_after.get("audit-summary")
            self.check("filter_toolbar.b.summary_chips_fit_window",
                       bool(sum_b) and sum_b["x0"] >= 208.0 - 0.5
                       and sum_b["x1"] <= W - 6.0 + 0.5
                       and sum_b["y0"] >= 66.0 - 0.5
                       and sum_b["y1"] <= H - 6.0 + 0.5
                       and s_after["audit-filter-toggle"]["x1"] <= sum_b["x0"] + 0.5
                       and sum_b["x1"] <= s_after["audit-filter-divider"]["x0"] + 0.5,
                       {"summary": sum_b, "toggle": s_after.get("audit-filter-toggle"),
                        "divider": s_after.get("audit-filter-divider")})
            path_summary = shots_dir / "720x720-scheme-b-summary-active.png"
            shot = d.shot(str(path_summary))
            self.artifacts.setdefault("filter_toolbar_screenshots", []).append(
                path_summary.name)
            # clear: resets draft+applied and refreshes unfiltered immediately
            seq_clear = s["model_meta"]["next_request_seq"]
            self.click_control(d, "audit-clear", W, H, "filter_toolbar.b.clear")
            s3 = d.state()
            clear_reqs = self.requests_after(s3, seq_clear)
            clear_q = next((r for r in clear_reqs if r.get("kind") == "AuditQuery"), None)
            clear_params = (clear_q or {}).get("params") or {}
            layout3 = d.layout()
            cb3 = layout3.get("control_bounds") or {}
            self.check("filter_toolbar.b.clear_refreshes_unfiltered",
                       s3["audit"]["filter_form"]["statuses"] == []
                       and s3["audit"]["filter_form"]["decisions"] == []
                       and s3["audit"]["filter"]["statuses"] == []
                       and s3["audit"]["filter"]["decisions"] == []
                       and bool(clear_q)
                       and clear_params.get("limit") == 500
                       and "statuses" not in clear_params
                       and "decisions" not in clear_params
                       and any(r.get("kind") == "AuditStats" for r in clear_reqs)
                       and "audit-filter-summary-empty" in cb3
                       and (s3["audit"].get("labels") or {}).get("status") == "全部状态"
                       and (s3["audit"].get("labels") or {}).get("decision") == "全部决策",
                       {"params": clear_params,
                        "kinds": [r.get("kind") for r in clear_reqs],
                        "labels": s3["audit"].get("labels")})
        finally:
            d.quit()

    def run_row_and_detail_redesign(self, fixture):
        """Request record row two-line layout + inline detail, and the
        redesigned fixed-viewport session detail page (header/action bar/
        tabs/fixed right column/narrow overlays/confirmations)."""
        shots_dir = self.out / "screenshots" / "history"
        shots_dir.mkdir(parents=True, exist_ok=True)
        fixture_data = json.loads(Path(fixture).read_text(encoding="utf-8"))

        # ---- Request record rows (collapsed 2-line + inline detail) ----
        for W, H in [(1280, 800), (720, 720)]:
            tag = "row-redesign-%dx%d" % (W, H)
            d, _ = self.start_fixture(fixture, "history", tag, width=W, height=H)
            try:
                d.theme("light")
                # Collapse the fixture's preselected row so every row starts folded.
                d.cmd("key escape")
                s0 = d.state()
                layout0 = d.layout()
                cb0 = layout0.get("control_bounds") or {}
                prefix = "row_redesign.%dx%d" % (W, H)
                card = cb0.get("audit-row-card-req_resume_01")
                tool = cb0.get("audit-row-tool-req_resume_01")
                status = cb0.get("audit-row-status-req_resume_01")
                dur = cb0.get("audit-row-duration-req_resume_01")
                time_b = cb0.get("audit-row-time-req_resume_01")
                proto = cb0.get("audit-row-proto-req_resume_01")
                chev = cb0.get("audit-row-chevron-req_resume_01")
                self.check(prefix + ".collapsed_row_two_lines_64px",
                           s0["audit"]["selected_id"] != "req_resume_01"
                           and bool(card) and 58.0 <= card["h"] <= 72.0
                           and bool(tool) and tool["h"] <= 28.0
                           and bool(status) and status["x0"] < tool["x0"]
                           and bool(dur) and dur["x0"] > tool["x1"]
                           and bool(time_b) and time_b["h"] <= 20.0
                           and time_b["y0"] >= tool["y1"] - 0.5
                           and bool(proto) and proto["y0"] >= tool["y1"] - 0.5
                           and bool(chev) and chev["x0"] > dur["x0"],
                           {"card": card, "status": status, "tool": tool,
                            "duration": dur, "time": time_b, "proto": proto,
                            "chevron": chev})
                self.check(prefix + ".page_fixed_only_list_scrolls",
                           abs(layout0["scroll"]["max_y"]) < 0.5
                           and layout0["audit_scroll"]["max_y"] > 0,
                           {"page_scroll": layout0["scroll"],
                            "audit_scroll": layout0["audit_scroll"]})
                self.artifacts.setdefault("row_redesign_screenshots", [])
                if (W, H) == (720, 720):
                    p0 = shots_dir / "720x720-record-row-collapsed.png"
                    r0 = d.shot(str(p0))
                    self.check(prefix + ".collapsed_screenshot_dims",
                               r0.get("dims") == [W * 2, H * 2], r0)
                    self.artifacts["row_redesign_screenshots"].append(p0.name)

                # Click to select and expand inside the list item.
                self.click_control(d, "audit-row-card-req_resume_01", W, H,
                                   prefix + ".click_select")
                s1 = d.state()
                layout1 = d.layout()
                cb1 = layout1.get("control_bounds") or {}
                card_sel = cb1.get("audit-row-card-req_resume_01")
                stripe = cb1.get("audit-row-stripe-req_resume_01")
                detail_b = cb1.get("audit-detail-req_resume_01")
                toggle_b = cb1.get("audit-detail-toggle-req_resume_01-params")
                scroll1 = layout1["audit_scroll"]
                self.check(prefix + ".selected_row_expands_inline_with_stripe",
                           s1["audit"]["selected_id"] == "req_resume_01"
                           and bool(card_sel) and bool(card)
                           and card_sel["h"] >= card["h"] + 100.0
                           and bool(stripe) and abs(stripe["w"] - 3.0) <= 0.5
                           and stripe["h"] >= card_sel["h"] - 4.0
                           and bool(detail_b)
                           and abs(detail_b["x0"] - (stripe["x1"] + 0.5)) <= 1.5
                           and bool(toggle_b)
                           and "audit-detail-req_handoff_01" not in cb1,
                           {"card": card_sel, "stripe": stripe,
                            "detail": detail_b, "toggle": toggle_b})
                self.check(prefix + ".expand_keeps_scroll_container_responsibility",
                           abs(layout1["scroll"]["max_y"]) < 0.5
                           and abs(scroll1["height"] - layout0["audit_scroll"]["height"]) <= 0.5
                           and scroll1["max_y"] > 0,
                           {"page_scroll": layout1["scroll"],
                            "list_before": layout0["audit_scroll"],
                            "list_after": scroll1})
                hints = (s1.get("theme") or {}).get("icon_hints") or {}
                kv_keys = ("request_id", "remote", "key_session", "time",
                           "method_decision", "protocol", "profile", "status")
                kv_bounds = {k: cb1.get("audit-detail-kv-req_resume_01-" + k)
                             for k in kv_keys}
                first_y = kv_bounds["request_id"]["y0"] if kv_bounds.get("request_id") else None
                first_row = [b for b in kv_bounds.values()
                             if b and first_y is not None
                             and abs(b["y0"] - first_y) <= 2.0]
                expected_cols = 4 if W >= 1200 else 2
                self.check(prefix + ".detail_toggle_content_width_and_kv_responsive",
                           bool(detail_b) and bool(toggle_b)
                           and toggle_b["w"] <= 120.0
                           and toggle_b["w"] <= detail_b["w"] * 0.5
                           and all(bool(b) for b in kv_bounds.values())
                           and len(first_row) == expected_cols
                           and all(b["x0"] >= detail_b["x0"] - 0.5
                                   and b["x1"] <= detail_b["x1"] + 0.5
                                   for b in kv_bounds.values())
                           and "Claude Code (key_7f3a91c2e4b89c2e)" in
                           (hints.get("audit-detail-kv-hint-req_resume_01-key_session") or "")
                           and "sess_8043670578c7c15" in
                           (hints.get("audit-detail-kv-hint-req_resume_01-key_session") or "")
                           and hints.get("audit-detail-kv-hint-req_resume_01-remote")
                           == "127.0.0.1:51111 · HTTP",
                           {"toggle": toggle_b, "detail": detail_b,
                            "first_row_cols": len(first_row),
                            "expected_cols": expected_cols,
                            "kv": kv_bounds,
                            "hint_key_session": hints.get("audit-detail-kv-hint-req_resume_01-key_session"),
                            "hint_remote": hints.get("audit-detail-kv-hint-req_resume_01-remote")})
                # Clicking read-only detail content must not collapse the row.
                self.click_control(d, "audit-detail-kv-req_resume_01-remote", W, H,
                                   prefix + ".click_readonly_kv")
                s_kv = d.state()
                self.check(prefix + ".readonly_kv_click_keeps_row_expanded",
                           s_kv["audit"]["selected_id"] == "req_resume_01",
                           {"selected": s_kv["audit"]["selected_id"]})
                self.scroll_into_list_view(
                    d, "audit-detail-text-req_resume_01-params")
                self.click_control(d, "audit-detail-text-req_resume_01-params", W, H,
                                   prefix + ".click_readonly_params_text")
                s_txt = d.state()
                self.check(prefix + ".readonly_text_click_keeps_row_expanded",
                           s_txt["audit"]["selected_id"] == "req_resume_01",
                           {"selected": s_txt["audit"]["selected_id"]})
                # Long text collapses by default and toggles expanded.
                self.scroll_into_list_view(
                    d, "audit-detail-toggle-req_resume_01-params")
                self.check(prefix + ".long_text_collapsed_by_default",
                           (s1.get("theme") or {}).get("audit_detail_expanded") == []
                           and bool(toggle_b),
                           {"expanded": (s1.get("theme") or {}).get("audit_detail_expanded")})
                self.click_control(d, "audit-detail-toggle-req_resume_01-params", W, H,
                                   prefix + ".toggle_params_expand")
                s2 = d.state()
                self.check(prefix + ".long_text_expands_and_collapses",
                           "req_resume_01:params" in
                           ((s2.get("theme") or {}).get("audit_detail_expanded") or [])
                           and s2["audit"]["selected_id"] == "req_resume_01",
                           {"expanded": (s2.get("theme") or {}).get("audit_detail_expanded"),
                            "selected": s2["audit"]["selected_id"]})
                self.click_control(d, "audit-detail-toggle-req_resume_01-params", W, H,
                                   prefix + ".toggle_params_collapse")
                s3 = d.state()
                self.check(prefix + ".long_text_collapsed_again",
                           ((s3.get("theme") or {}).get("audit_detail_expanded") or []) == [],
                           {"expanded": (s3.get("theme") or {}).get("audit_detail_expanded")})
                if (W, H) == (1280, 800):
                    p1 = shots_dir / "1280x800-record-row-selected.png"
                    r1 = d.shot(str(p1))
                    self.check(prefix + ".selected_screenshot_dims",
                               r1.get("dims") == [W * 2, H * 2], r1)
                    self.artifacts["row_redesign_screenshots"].append(p1.name)
                    # Selecting another row collapses the previous detail.
                    self.click_control(d, "audit-row-card-req_handoff_01", W, H,
                                       prefix + ".select_other_row")
                    s4 = d.state()
                    cb4 = d.layout().get("control_bounds") or {}
                    details = [k for k in cb4
                               if k.startswith("audit-detail-")
                               and k.count("-") == 2]
                    self.check(prefix + ".single_expanded_row_only",
                               s4["audit"]["selected_id"] == "req_handoff_01"
                               and details == ["audit-detail-req_handoff_01"],
                               {"selected": s4["audit"]["selected_id"],
                                "details": details})
                # Return the list to the top so the collapsed row is visible for
                # keyboard focus checks at narrow/short windows.
                for _ in range(6):
                    lay = d.layout()
                    sc = lay["audit_scroll"]
                    if sc["y"] >= -0.5:
                        break
                    d.scroll(300, (sc["top"] + sc["bottom"]) / 2.0, 220)
                d.cmd("key escape")
                # Keyboard: Enter/Space toggle, Esc collapses (row focused by click).
                self.click_control(d, "audit-row-card-req_resume_01", W, H,
                                   prefix + ".focus_row_for_keys")
                d.cmd("key enter")
                skeys = d.state()
                self.check(prefix + ".keyboard_enter_collapses",
                           skeys["audit"]["selected_id"] is None,
                           {"selected": skeys["audit"]["selected_id"]})
                d.cmd("key space")
                skeys = d.state()
                self.check(prefix + ".keyboard_space_expands",
                           skeys["audit"]["selected_id"] == "req_resume_01",
                           {"selected": skeys["audit"]["selected_id"]})
                d.cmd("key escape")
                skeys = d.state()
                self.check(prefix + ".keyboard_escape_collapses",
                           skeys["audit"]["selected_id"] is None,
                           {"selected": skeys["audit"]["selected_id"]})
            finally:
                d.quit()

        # ---- Session detail redesign (760..1000px matrix + narrow) ----
        stress_fixture = Path(self.args.stress_fixture).resolve()
        detail_cases = [
            (1280, 800, fixture, "normal", 300),
            (1100, 720, fixture, "normal", 300),
            (1000, 800, fixture, "normal", 300),
            (999, 800, fixture, "normal", 240),
            (900, 800, fixture, "normal", 240),
            (800, 800, fixture, "normal", 240),
            (760, 800, fixture, "normal", 240),
            (900, 800, stress_fixture, "stress", 240),
            (800, 800, stress_fixture, "stress", 240),
            (760, 800, stress_fixture, "stress", 240),
            (720, 720, fixture, "normal", 0),
        ]
        for W, H, fx, kind, expected_right in detail_cases:
            if not Path(fx).is_file():
                continue
            tag = "detail-redesign-%s-%dx%d" % (kind, W, H)
            d, _ = self.start_fixture(fx, "session-detail", tag,
                                      width=W, height=H)
            try:
                d.theme("light")
                s0 = d.state()
                layout0 = d.layout()
                cb0 = layout0.get("control_bounds") or {}
                prefix = "detail_redesign.%s.%dx%d" % (kind, W, H)
                header = cb0.get("session-detail-header")
                action = cb0.get("session-action-bar")
                tabs = cb0.get("session-tabs")
                back = cb0.get("session-back")
                refresh = cb0.get("session-refresh")
                right = cb0.get("session-right-panel")
                info = cb0.get("session-info-card")
                preview = cb0.get("session-preview-card")
                self.check(prefix + ".fixed_viewport_compact_chrome",
                           s0["sessions"].get("detail_open") is True
                           and abs(layout0["scroll"]["max_y"]) < 0.5
                           and layout0["detail_scroll"]["max_y"] > 0
                           and layout0["detail_scroll"]["height"] > 100
                           and bool(header) and abs(header["h"] - 56.0) <= 2.0
                           and bool(action) and abs(action["h"] - 44.0) <= 2.0
                           and bool(tabs) and abs(tabs["h"] - 44.0) <= 2.0
                           and bool(back) and bool(refresh)
                           and back["y0"] >= header["y0"] - 0.5
                           and back["y1"] <= header["y1"] + 0.5
                           and refresh["y0"] >= header["y0"] - 0.5
                           and refresh["y1"] <= header["y1"] + 0.5,
                           {"page_scroll": layout0["scroll"],
                            "detail_scroll": layout0["detail_scroll"],
                            "header": header, "action_bar": action,
                            "tabs": tabs, "back": back, "refresh": refresh})
                # Four equal-width tabs with active underline and count badges.
                tab_bounds = [cb0.get("session-tab-" + tid) for tid in
                              ("timeline", "tools", "pages", "audit")]
                under_tl = cb0.get("session-tab-underline-timeline")
                badges = [cb0.get("session-tab-badge-" + tid) for tid in
                          ("tools", "pages")]
                self.check(prefix + ".four_equal_tabs_underline_badges",
                           all(tab_bounds)
                           and max(b["w"] for b in tab_bounds) - min(b["w"] for b in tab_bounds) <= 1.0
                           and all(abs(b["y0"] - tab_bounds[0]["y0"]) <= 0.5 for b in tab_bounds)
                           and bool(under_tl) and abs(under_tl["w"] - tab_bounds[0]["w"]) <= 1.0
                           and under_tl["h"] >= 1.5
                           and all(badges),
                           {"tabs": tab_bounds, "underline": under_tl, "badges": badges})
                # Tab switching works.
                for tab_id in ("tools", "pages", "audit", "timeline"):
                    self.click_control(d, "session-tab-" + tab_id, W, H,
                                       prefix + ".tab_" + tab_id)
                    st_tab = d.state()
                    self.check(prefix + ".tab_switches_" + tab_id,
                               st_tab["sessions"].get("detail_tab") == tab_id,
                               {"detail_tab": st_tab["sessions"].get("detail_tab")})
                # Timeline tool name must stay visible at narrow desktop widths.
                left_b = cb0.get("session-detail-content")
                tool_b = cb0.get("session-audit-tool-req_resume_01")
                self.check(prefix + ".timeline_tool_name_visible",
                           bool(tool_b) and bool(left_b)
                           and tool_b["w"] >= 90.0
                           and tool_b["x0"] >= left_b["x0"] - 0.5
                           and tool_b["x1"] <= left_b["x1"] + 0.5,
                           {"tool": tool_b, "left": left_b})
                # Screenshots for the new narrow-desktop / stress widths (taken
                # before interactions so no toast overlaps the header).
                self.artifacts.setdefault("detail_redesign_screenshots", [])
                shot_name = None
                if kind == "normal" and (W, H) in ((760, 800), (800, 800)):
                    shot_name = "%dx%d-session-detail-%d.png" % (W, H, W)
                elif kind == "stress" and (W, H) == (760, 800):
                    shot_name = "760x800-session-detail-stress.png"
                elif kind == "normal" and (W, H) == (1280, 800):
                    shot_name = "1280x800-session-detail-redesigned-light.png"
                if shot_name:
                    p_shot = shots_dir / shot_name
                    r_shot = d.shot(str(p_shot))
                    self.check(prefix + ".redesign_screenshot_dims",
                               r_shot.get("dims") == [W * 2, H * 2], r_shot)
                    self.artifacts["detail_redesign_screenshots"].append(p_shot.name)
                    if (W, H) == (1280, 800):
                        d.theme("dark")
                        p_dark = shots_dir / "1280x800-session-detail-redesigned-dark.png"
                        r_dark = d.shot(str(p_dark))
                        self.check(prefix + ".redesign_dark_screenshot_dims",
                                   r_dark.get("dims") == [W * 2, H * 2], r_dark)
                        self.artifacts["detail_redesign_screenshots"].append(p_dark.name)
                        d.theme("light")
                # Action bar buttons visible/reachable (x + y bounds and clicks).
                cancel_b = cb0.get("session-cancel")
                close_b = cb0.get("session-close")
                in_flight_b = cb0.get("session-in-flight-count")
                approval_b = cb0.get("approval-open-appr_q4_resume")
                ab_ok = (bool(cancel_b) and bool(close_b) and bool(in_flight_b)
                         and "session-recover" not in cb0
                         and cancel_b["y0"] >= action["y0"]
                         and cancel_b["y1"] <= action["y1"] + 0.5
                         and close_b["y0"] >= action["y0"]
                         and close_b["y1"] <= action["y1"] + 0.5
                         and cancel_b["x0"] >= action["x0"] - 0.5
                         and close_b["x1"] <= action["x1"] + 0.5
                         and close_b["x1"] <= W - 6.0 + 0.5
                         and cancel_b["x1"] <= close_b["x0"] + 0.5)
                if approval_b:
                    ab_ok = (ab_ok and approval_b["x0"] >= action["x0"] - 0.5
                             and approval_b["x1"] <= cancel_b["x0"] + 0.5
                             and approval_b["y1"] <= action["y1"] + 0.5)
                self.check(prefix + ".action_bar_buttons_visible_x_bounds",
                           ab_ok,
                           {"action": action, "cancel": cancel_b, "close": close_b,
                            "approval": approval_b, "in_flight": in_flight_b})
                if W >= 760:
                    sid = s0["sessions"]["selected_session_id"]
                    seq_ab = s0["model_meta"]["next_request_seq"]
                    self.click_control(d, "session-close", W, H,
                                       prefix + ".click_close_reachable")
                    s_pc = d.state()
                    cb_pc = d.layout().get("control_bounds") or {}
                    dialog_b = cb_pc.get("session-confirm-dialog")
                    self.check(prefix + ".close_click_opens_confirm_inside_window",
                               (s_pc.get("theme") or {}).get("session_confirm") == "close"
                               and not self.requests_after(s_pc, seq_ab)
                               and bool(dialog_b)
                               and dialog_b["x0"] >= 208.0 - 0.5
                               and dialog_b["x1"] <= W - 6.0 + 0.5
                               and dialog_b["y1"] <= H - 6.0 + 0.5,
                               {"theme": s_pc.get("theme"), "dialog": dialog_b})
                    self.click_control(d, "session-confirm-cancel", W, H,
                                       prefix + ".cancel_close_confirm")
                    self.click_control(d, "session-cancel", W, H,
                                       prefix + ".click_cancel_reachable")
                    s_cc = d.state()
                    cc_req = next((r for r in self.requests_after(s_cc, seq_ab)
                                   if r.get("kind") == "SessionCancel"), None)
                    self.assert_request(prefix + ".cancel_click_sends_request",
                                        cc_req, "sessions.cancel", "SessionCancel",
                                        {"id": sid})
                    if cc_req:
                        d.respond(cc_req["seq"], {"session_id": sid, "canceled": 1})
                if W >= 760:
                    self.check(prefix + ".right_column_fixed_visible",
                               bool(right) and bool(info) and bool(preview)
                               and abs(right["w"] - expected_right) <= 0.5
                               and right["x0"] >= 208.0
                               and right["x1"] <= W - 6.0 + 0.5
                               and info["y1"] <= preview["y0"] + 0.5
                               and preview["y1"] <= H - 6.0 + 0.5
                               and "session-context-summary" not in cb0,
                               {"right": right, "info": info, "preview": preview,
                                "expected_right": expected_right})
                    pre_scroll_layout = d.layout()
                    pre_scroll_cb = pre_scroll_layout.get("control_bounds") or {}
                    pre_scroll_ds = pre_scroll_layout.get("detail_scroll") or {}
                    right_before = pre_scroll_cb.get("session-right-panel")
                    info_before = pre_scroll_cb.get("session-info-card")
                    preview_before = pre_scroll_cb.get("session-preview-card")
                    d.scroll(pre_scroll_ds.get("left", 230.0)
                             + pre_scroll_ds.get("width", 200.0) / 2.0,
                             (pre_scroll_ds.get("top", 0.0)
                              + pre_scroll_ds.get("bottom", float(H))) / 2.0,
                             -160)
                    layout1 = d.layout()
                    cb1 = layout1.get("control_bounds") or {}
                    self.check(prefix + ".left_scrolls_right_stays_fixed",
                               layout1["detail_scroll"]["y"] < -1.0
                               and abs(layout1["scroll"]["max_y"]) < 0.5
                               and bool(right_before) and bool(info_before)
                               and bool(preview_before)
                               and cb1.get("session-right-panel") == right_before
                               and cb1.get("session-info-card") == info_before
                               and cb1.get("session-preview-card") == preview_before,
                               {"detail_scroll": layout1["detail_scroll"],
                                "page_scroll": layout1["scroll"],
                                "right_before": right_before,
                                "right_after": cb1.get("session-right-panel")})
                else:
                    summary_b = cb0.get("session-context-summary")
                    info_open = cb0.get("session-info-open")
                    prev_open = cb0.get("session-preview-open")
                    self.check(prefix + ".narrow_context_summary",
                               bool(summary_b) and bool(info_open) and bool(prev_open)
                               and "session-right-panel" not in cb0
                               and "session-info-card" not in cb0
                               and "session-preview-card" not in cb0
                               and summary_b["x1"] <= W - 6.0 + 0.5,
                               {"summary": summary_b, "info_open": info_open,
                                "preview_open": prev_open})
                    ds_now = d.layout().get("detail_scroll") or {}
                    d.scroll(ds_now.get("left", 230.0)
                             + ds_now.get("width", 200.0) / 2.0,
                             (ds_now.get("top", 0.0)
                              + ds_now.get("bottom", float(H))) / 2.0,
                             -140)
                    layout_pre = d.layout()
                    y_scrolled = layout_pre["detail_scroll"]["y"]
                    self.click_control(d, "session-preview-open", W, H,
                                       prefix + ".open_preview_overlay")
                    s_ov = d.state()
                    cb_ov = d.layout().get("control_bounds") or {}
                    ov_b = cb_ov.get("session-preview-overlay")
                    self.check(prefix + ".preview_overlay_preserves_scroll",
                               (s_ov.get("theme") or {}).get("session_overlay") == "preview"
                               and bool(ov_b)
                               and ov_b["x0"] >= 208.0 - 0.5
                               and ov_b["x1"] <= W - 6.0 + 0.5
                               and ov_b["y0"] >= 66.0 - 0.5
                               and ov_b["y1"] <= H - 6.0 + 0.5
                               and abs(d.layout()["detail_scroll"]["y"] - y_scrolled) <= 0.5,
                               {"overlay": ov_b, "theme": s_ov.get("theme"),
                                "y_scrolled": y_scrolled})
                    if (W, H) == (720, 720):
                        p_ov = shots_dir / "720x720-session-preview-overlay.png"
                        d.shot(str(p_ov))
                        self.artifacts.setdefault("detail_redesign_screenshots", []).append(p_ov.name)
                    self.click_control(d, "session-overlay-close", W, H,
                                       prefix + ".close_preview_overlay")
                    s_cl = d.state()
                    cb_cl = d.layout().get("control_bounds") or {}
                    self.check(prefix + ".overlay_close_restores_content_scroll",
                               (s_cl.get("theme") or {}).get("session_overlay") is None
                               and "session-preview-overlay" not in cb_cl
                               and abs(d.layout()["detail_scroll"]["y"] - y_scrolled) <= 0.5
                               and abs(d.layout()["scroll"]["max_y"]) < 0.5,
                               {"theme": s_cl.get("theme"),
                                "detail_scroll": d.layout()["detail_scroll"]})
                    self.click_control(d, "session-info-open", W, H,
                                       prefix + ".open_info_overlay")
                    s_info = d.state()
                    cb_info = d.layout().get("control_bounds") or {}
                    self.check(prefix + ".info_overlay_opens",
                               (s_info.get("theme") or {}).get("session_overlay") == "info"
                               and "session-info-overlay" in cb_info,
                               {"theme": s_info.get("theme")})
                    self.click_control(d, "session-overlay-close", W, H,
                                       prefix + ".close_info_overlay")
                    if (W, H) == (720, 720):
                        d.theme("light")
                        p_n = shots_dir / "720x720-session-detail-narrow.png"
                        d.shot(str(p_n))
                        self.artifacts["detail_redesign_screenshots"].append(p_n.name)
            finally:
                d.quit()

        # ---- Confirmations + closed-session action states (1280x800) ----
        d, _ = self.start_fixture(fixture, "session-detail", "detail-confirm-1280",
                                  width=1280, height=800)
        try:
            d.theme("light")
            st = d.state()
            sid = st["sessions"]["selected_session_id"]
            seq = st["model_meta"]["next_request_seq"]
            self.click_control(d, "session-close", 1280, 800,
                               "detail_redesign.confirm.close_click")
            s_c = d.state()
            reqs_c = self.requests_after(s_c, seq)
            cb_c = d.layout().get("control_bounds") or {}
            self.check("detail_redesign.confirm.close_requires_confirmation",
                       (s_c.get("theme") or {}).get("session_confirm") == "close"
                       and not reqs_c
                       and bool(cb_c.get("session-confirm-dialog")),
                       {"theme": s_c.get("theme"), "requests": reqs_c,
                        "dialog": cb_c.get("session-confirm-dialog")})
            self.click_control(d, "session-confirm-cancel", 1280, 800,
                               "detail_redesign.confirm.cancel")
            s_c = d.state()
            self.check("detail_redesign.confirm.cancel_no_request",
                       (s_c.get("theme") or {}).get("session_confirm") is None
                       and not self.requests_after(s_c, seq),
                       {"theme": s_c.get("theme")})
            self.click_control(d, "session-close", 1280, 800,
                               "detail_redesign.confirm.close_click2")
            self.click_control(d, "session-close-confirm", 1280, 800,
                               "detail_redesign.confirm.close_confirm")
            s_c = d.state()
            reqs_c = self.requests_after(s_c, seq)
            close_req = next((r for r in reqs_c if r.get("kind") == "SessionClose"), None)
            self.assert_request("detail_redesign.confirm.close_sends_request",
                                close_req, "sessions.close", "SessionClose", {"id": sid})
            closed = json.loads(json.dumps(
                fixture_data["sessions"]["sessions"][0]))
            closed["state"] = "closed"
            closed["closed_at"] = "2026-12-18T14:40:00Z"
            if close_req:
                d.respond(close_req["seq"], {"session": closed})
            s_closed = d.state()
            cb_closed = d.layout().get("control_bounds") or {}
            seq2 = s_closed["model_meta"]["next_request_seq"]
            self.check("detail_redesign.closed_switches_to_recover",
                       s_closed["sessions"]["selected_session"]["state"] == "closed"
                       and "session-recover" in cb_closed
                       and "session-close" not in cb_closed
                       and "session-cancel" in cb_closed,
                       {"state": s_closed["sessions"]["selected_session"]["state"],
                        "recover": cb_closed.get("session-recover"),
                        "close": cb_closed.get("session-close")})
            self.click_control(d, "session-cancel", 1280, 800,
                               "detail_redesign.closed.cancel_disabled_click")
            s_nc = d.state()
            self.check("detail_redesign.closed.cancel_disabled_no_ipc",
                       not self.requests_after(s_nc, seq2),
                       {"requests": self.requests_after(s_nc, seq2)})
            self.click_control(d, "session-recover", 1280, 800,
                               "detail_redesign.confirm.recover_click")
            s_r = d.state()
            self.check("detail_redesign.confirm.recover_requires_confirmation",
                       (s_r.get("theme") or {}).get("session_confirm") == "recover"
                       and not self.requests_after(s_r, seq2),
                       {"theme": s_r.get("theme")})
            self.click_control(d, "session-recover-confirm", 1280, 800,
                               "detail_redesign.confirm.recover_confirm")
            s_r = d.state()
            rec_req = next((r for r in self.requests_after(s_r, seq2)
                            if r.get("kind") == "SessionRecover"), None)
            self.assert_request("detail_redesign.confirm.recover_sends_request",
                                rec_req, "sessions.recover", "SessionRecover", {"id": sid})
        finally:
            d.quit()

        # ---- Closed-state recover button visibility/click at 760px (R-08) ----
        d, _ = self.start_fixture(fixture, "session-detail", "detail-confirm-760",
                                  width=760, height=800)
        try:
            d.theme("light")
            st = d.state()
            sid = st["sessions"]["selected_session_id"]
            seq = st["model_meta"]["next_request_seq"]
            self.click_control(d, "session-close", 760, 800,
                               "detail_redesign.760.confirm.close_click")
            self.click_control(d, "session-close-confirm", 760, 800,
                               "detail_redesign.760.confirm.close_confirm")
            s_c = d.state()
            close_req = next((r for r in self.requests_after(s_c, seq)
                              if r.get("kind") == "SessionClose"), None)
            self.assert_request("detail_redesign.760.confirm.close_sends_request",
                                close_req, "sessions.close", "SessionClose", {"id": sid})
            closed = json.loads(json.dumps(fixture_data["sessions"]["sessions"][0]))
            closed["state"] = "closed"
            closed["closed_at"] = "2026-12-18T14:40:00Z"
            if close_req:
                d.respond(close_req["seq"], {"session": closed})
            s_cl = d.state()
            lay = d.layout()
            cb_cl = lay.get("control_bounds") or {}
            action_b = cb_cl.get("session-action-bar")
            rec_b = cb_cl.get("session-recover")
            self.check("detail_redesign.760.closed_recover_visible_and_in_bounds",
                       s_cl["sessions"]["selected_session"]["state"] == "closed"
                       and bool(action_b) and bool(rec_b)
                       and "session-close" not in cb_cl
                       and rec_b["x0"] >= action_b["x0"] - 0.5
                       and rec_b["x1"] <= action_b["x1"] + 0.5
                       and rec_b["x1"] <= 760.0 - 6.0 + 0.5
                       and rec_b["y0"] >= action_b["y0"] - 0.5
                       and rec_b["y1"] <= action_b["y1"] + 0.5,
                       {"action": action_b, "recover": rec_b})
            self.click_control(d, "session-recover", 760, 800,
                               "detail_redesign.760.closed.recover_click")
            s_r = d.state()
            cb_r = d.layout().get("control_bounds") or {}
            dlg_b = cb_r.get("session-confirm-dialog")
            self.check("detail_redesign.760.closed_recover_clickable",
                       (s_r.get("theme") or {}).get("session_confirm") == "recover"
                       and bool(dlg_b)
                       and dlg_b["x0"] >= 208.0 - 0.5
                       and dlg_b["x1"] <= 760.0 - 6.0 + 0.5,
                       {"theme": s_r.get("theme"), "dialog": dlg_b})
            self.click_control(d, "session-confirm-cancel", 760, 800,
                               "detail_redesign.760.closed.cancel_confirm")
        finally:
            d.quit()

    def run_responsive_layouts(self, fixture, stress):
        """Responsive history layout across 720..1000px widths: scheme A below
        760px, scheme B at/above 760px; no horizontal clipping and all session/
        approval/toolbar controls reachable inside the window."""
        cases = [
            (720, 800, fixture, "normal"),
            (720, 720, fixture, "normal"),
            (759, 800, fixture, "normal"),
            (760, 800, fixture, "normal"),
            (900, 800, fixture, "normal"),
            (1000, 800, fixture, "normal"),
            (1119, 800, fixture, "normal"),
            (1120, 800, fixture, "normal"),
            (720, 800, stress, "stress"),
            (720, 720, stress, "stress"),
            (760, 800, stress, "stress"),
        ]
        for W, H, fx, kind in cases:
            tag = "responsive-%s-%dx%d" % (kind, W, H)
            d, _ = self.start_fixture(fx, "history", tag, width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                layout = d.layout()
                controls = layout.get("control_bounds") or {}
                audit = layout.get("audit_scroll") or {}
                prefix = "responsive.%s.%dx%d" % (kind, W, H)
                self.check(prefix + ".window_size_honored",
                           st.get("window_size") == {"width": W, "height": H},
                           {"window_size": st.get("window_size")})
                page_scroll = layout.get("scroll") or {}
                self.check(prefix + ".fixed_page_only_audit_list_scrolls",
                           abs(page_scroll.get("max_y", 0)) < 0.5
                           and audit.get("max_y", 0) > 0
                           and audit.get("height", 0) > 20,
                           {"page_scroll": page_scroll, "audit_scroll": audit})
                sessions = st["sessions"]["sessions"]
                session_bounds = {}
                for sess in sessions:
                    key = "session-row-" + sess["id"]
                    b = controls.get(key)
                    session_bounds[sess["id"]] = b
                    self.check(prefix + ".session_row_in_window." + sess["id"],
                               bool(b) and b["x0"] >= 208.0 - 0.5
                               and b["x1"] <= W - 6.0 + 0.5
                               and b["y0"] >= 66.0 - 0.5
                               and b["y1"] <= H - 6.0 + 0.5,
                               {"bounds": b})
                for ap in st["sessions"]["pending"]:
                    key = "approval-open-" + ap["id"]
                    b = controls.get(key)
                    self.check(prefix + ".approval_action_in_window." + ap["id"],
                               bool(b) and b["x0"] >= 208.0 - 0.5
                               and b["x1"] <= W - 6.0 + 0.5
                               and b["y0"] >= 66.0 - 0.5
                               and b["y1"] <= H - 6.0 + 0.5,
                               {"bounds": b})
                for ctrl in ("audit-query", "audit-clear", "audit-match-count",
                             "audit-filter-divider"):
                    b = controls.get(ctrl)
                    self.check(prefix + ".control_in_window." + ctrl,
                               bool(b) and b["x0"] >= 208.0 - 0.5
                               and b["x1"] <= W - 6.0 + 0.5
                               and b["y0"] >= 66.0 - 0.5
                               and b["y1"] <= H - 6.0 + 0.5,
                               {"bounds": b})
                self.check(prefix + ".manual_refresh_controls_removed",
                           all(k not in controls for k in
                               ("audit-refresh", "audit-stats-refresh", "sessions-refresh")),
                           {k: controls.get(k) for k in
                            ("audit-refresh", "audit-stats-refresh", "sessions-refresh")})
                if W >= 1120:
                    a_fields = {k: controls.get(k) for k in
                                ("audit-tool-field", "audit-key-field",
                                 "audit-session-field", "audit-status-dropdown",
                                 "audit-decision-dropdown")}
                    self.check(prefix + ".filter_toolbar_scheme_a",
                               "audit-filter-toggle" not in controls
                               and all(bool(b) and b["x0"] >= 208.0 - 0.5
                                       and b["x1"] <= W - 6.0 + 0.5
                                       and b["y0"] >= 66.0 - 0.5
                                       and b["y1"] <= H - 6.0 + 0.5
                                       for b in a_fields.values())
                               and len({round((b["y0"] + b["y1"]) / 2.0)
                                        for b in a_fields.values() if b}) == 1,
                               {"bounds": a_fields})
                else:
                    toggle_b = controls.get("audit-filter-toggle")
                    summary_b = controls.get("audit-summary")
                    self.check(prefix + ".filter_toolbar_scheme_b_summary",
                               bool(toggle_b) and bool(summary_b)
                               and toggle_b["x0"] >= 208.0 - 0.5
                               and toggle_b["x1"] <= W - 6.0 + 0.5
                               and toggle_b["y0"] >= 66.0 - 0.5
                               and toggle_b["y1"] <= H - 6.0 + 0.5
                               and summary_b["x0"] >= toggle_b["x1"] - 0.5
                               and "audit-tool-field" not in controls
                               and "audit-status-dropdown" not in controls,
                               {"toggle": toggle_b, "summary": summary_b,
                                "form": st["audit"]["filter_form"]})
                    list_h_before = (layout.get("audit_scroll") or {}).get("height", 0)
                    self.click_control(d, "audit-filter-toggle", W, H,
                                       prefix + ".open_filter_panel")
                    st_open = d.state()
                    layout_open = d.layout()
                    controls_open = layout_open.get("control_bounds") or {}
                    self.check(prefix + ".filter_panel_opens_overlay",
                               (st_open.get("theme") or {}).get("audit_filter_panel_open") is True
                               and "audit-filter-panel" in controls_open
                               and abs((layout_open.get("audit_scroll") or {}).get("height", 0)
                                       - list_h_before) <= 0.5,
                               {"theme": st_open.get("theme"),
                                "panel": controls_open.get("audit-filter-panel"),
                                "list_h_before": list_h_before,
                                "list_h_open": (layout_open.get("audit_scroll") or {}).get("height")})
                    panel_controls = {k: controls_open.get(k) for k in
                                      ("audit-filter-panel", "audit-tool-field",
                                       "audit-key-field", "audit-session-field",
                                       "audit-status-dropdown", "audit-decision-dropdown")}
                    self.check(prefix + ".filter_panel_controls_in_window",
                               all(bool(b) and b["x0"] >= 208.0 - 0.5
                                   and b["x1"] <= W - 6.0 + 0.5
                                   and b["y0"] >= 66.0 - 0.5
                                   and b["y1"] <= H - 6.0 + 0.5
                                   for b in panel_controls.values()),
                               {"bounds": panel_controls})
                    if all(panel_controls.values()):
                        t = panel_controls["audit-tool-field"]
                        k = panel_controls["audit-key-field"]
                        se = panel_controls["audit-session-field"]
                        st_b = panel_controls["audit-status-dropdown"]
                        dc = panel_controls["audit-decision-dropdown"]
                        if W < 760:
                            self.check(prefix + ".filter_panel_single_column",
                                       abs(t["x0"] - k["x0"]) <= 0.5
                                       and k["y0"] >= t["y1"] - 0.5
                                       and se["y0"] >= k["y1"] - 0.5
                                       and st_b["y0"] >= se["y1"] - 0.5
                                       and dc["y0"] >= st_b["y1"] - 0.5,
                                       {"tool": t, "key": k, "session": se,
                                        "status": st_b, "decision": dc})
                        else:
                            self.check(prefix + ".filter_panel_two_columns",
                                       abs((t["y0"] + t["y1"]) / 2.0
                                           - (k["y0"] + k["y1"]) / 2.0) <= 1.0
                                       and k["x0"] >= t["x1"] - 0.5
                                       and abs((se["y0"] + se["y1"]) / 2.0
                                               - (st_b["y0"] + st_b["y1"]) / 2.0) <= 1.0
                                       and st_b["x0"] >= se["x1"] - 0.5
                                       and dc["y0"] >= se["y1"] - 0.5,
                                       {"tool": t, "key": k, "session": se,
                                        "status": st_b, "decision": dc})
                    self.click_control(d, "audit-filter-toggle", W, H,
                                       prefix + ".close_filter_panel")
                    st_closed = d.state()
                    layout = d.layout()
                    controls = layout.get("control_bounds") or {}
                    self.check(prefix + ".filter_panel_closes",
                               (st_closed.get("theme") or {}).get("audit_filter_panel_open") is False
                               and "audit-filter-panel" not in controls,
                               {"theme": st_closed.get("theme")})
                al = controls.get("audit-list")
                self.check(prefix + ".audit_list_bounds_recorded_and_visible",
                           bool(al) and al["x0"] >= 208.0 - 0.5
                           and al["x1"] <= W - 6.0 + 0.5
                           and al["y0"] >= 66.0 - 0.5
                           and al["y1"] <= H - 6.0 + 0.5
                           and al["w"] >= 80.0 and al["h"] >= 20.0,
                           {"bounds": al})
                first_bound = session_bounds.get(sessions[0]["id"])
                if W >= 760:
                    self.check(prefix + ".scheme_b_sessions_right_of_records",
                               bool(first_bound) and bool(al)
                               and first_bound["x0"] >= W - 22.0 - 300.0 - 2.0
                               and first_bound["x0"] >= al["x0"] + al["w"] - 0.5
                               and al["w"] >= 150.0,
                               {"session_row": first_bound, "audit_list": al})
                else:
                    self.check(prefix + ".scheme_a_sessions_below_records",
                               bool(first_bound) and bool(al)
                               and first_bound["y0"] >= al["y0"] + al["h"] - 0.5,
                               {"session_row": first_bound, "audit_list": al})
                out = {}
                for k, b in controls.items():
                    # Row time/tool cells live inside the scrolling request
                    # list: they may be below the viewport (scrollable) but
                    # must stay inside the window horizontally.
                    scroll_child = (k.startswith("audit-row-")
                                    or k.startswith("audit-detail-"))
                    x_bad = b["x1"] > W + 0.5 or b["x0"] < -0.5
                    y_bad = (not scroll_child) and (b["y1"] > H + 0.5 or b["y0"] < -0.5)
                    if x_bad or y_bad:
                        out[k] = b
                self.check(prefix + ".no_cropped_recorded_controls", not out,
                           {"out_of_window": out})
            finally:
                d.quit()

    def run_notification_layout_regression(self, fixture):
        """F-02 regression: transient notifications use the old floating
        top-right toast style (340px wide, 74px from the top, 18px from the
        right edge) overlaying the workspace instead of reserving layout
        space, while the bell, unread badge and message center keep working."""
        base = json.loads(Path(fixture).read_text(encoding="utf-8"))
        fx = json.loads(json.dumps(base))
        cfg = {
            "listen_host": "127.0.0.1",
            "listen_port": 7000,
            "proxy_bind_host": "127.0.0.1",
            "token_configured": True,
            "tls_force": True,
            "allowed_ports": "6000-6100",
            "http_port": 0,
            "https_port": 0,
            "external_addresses": [],
        }
        fx["frp"] = {
            "status": "running",
            "running": True,
            "dirty": False,
            "applied": cfg,
            "draft": cfg,
            "token_configured": True,
            "token_masked": "egofrp_••••••••",
            "version": "0.72.1",
            "started_at": "2026-12-18T14:20:00Z",
            "last_error": "frps 启动失败：listen tcp 127.0.0.1:7000: bind: address already in use",
            "proxies": [],
            "clients": [],
            "metrics": {"online_clients": 2, "registered_proxies": 3, "offline_proxies": 1},
            "events": [],
            "one_time_token": "egofrp_FIXTURE_ONCE_TOKEN_0123456789abcdefghijklmnopqrstuvwxyz",
            "error": "应用配置并重启 frps 失败：frps 启动失败：listen tcp 127.0.0.1:7000: bind: address already in use；已保留草稿，可恢复上次可用配置并启动",
            "error_field": "listen_port",
            "active_tab": "config",
        }
        fx["notifications"] = [
            {"level": "error", "sticky": True, "source": "内网穿透",
             "body": "操作失败：应用配置并重启 frps 失败：listen tcp 127.0.0.1:7000: bind: address already in use；已保留草稿"},
            {"level": "warning", "sticky": True, "source": "监听与权限",
             "body": "配置已保存，重启后已连接的 frpc 客户端与代理会短暂中断，请确认所有接入地址与 Token 均可用。"},
            {"level": "success", "sticky": True, "source": "API Key",
             "body": "已生成 frpc 接入令牌（仅显示一次，已写入配置草稿），请立即复制并妥善保存。"},
        ]
        fx_path = self.work / "frp-notification-layout.json"
        fx_path.write_text(json.dumps(fx, ensure_ascii=False), encoding="utf-8")

        def floating_ok(toasts, W):
            return (bool(toasts) and abs(toasts["w"] - 340.0) <= 0.5
                    and abs(toasts["x0"] - (W - 358.0)) <= 0.5
                    and abs(toasts["x1"] - (W - 18.0)) <= 0.5
                    and abs(toasts["y0"] - 74.0) <= 0.5)

        for W, H in ((720, 800), (1280, 800)):
            tag = "f02-floating-%dx%d" % (W, H)
            d, _ = self.start_fixture(fx_path, "overview", tag, width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                layout = d.layout()
                controls = layout.get("control_bounds") or {}
                scroll = layout.get("scroll") or {}
                prefix = "f02.floating.%dx%d" % (W, H)
                toasts = controls.get("notification-toasts")
                self.check(prefix + ".three_toasts_visible",
                           len(st["notifications"]["toasts"]) == 3
                           and st["notifications"]["unread"] == 3, st["notifications"])
                self.check(prefix + ".top_right_floating_geometry",
                           floating_ok(toasts, W),
                           {"toasts": toasts, "expected": {"x0": W - 358, "x1": W - 18, "w": 340, "y0": 74}})
                self.check(prefix + ".floating_toasts_do_not_reserve_layout_space",
                           bool(scroll) and abs(scroll.get("top", 0) - 66.0) <= 0.5
                           and abs(scroll.get("height", 0) - (H - 66.0)) <= 0.5
                           and bool(toasts) and toasts["y1"] > scroll["top"],
                           {"scroll": scroll, "toasts": toasts, "window_height": H})
                bell = controls.get("notifications-bell")
                badge = controls.get("notifications-bell-badge")
                self.check(prefix + ".floating_toasts_below_header_keep_bell_and_badge",
                           bool(bell) and bool(badge)
                           and 25.0 <= bell["w"] <= 27.0 and 25.0 <= bell["h"] <= 27.0
                           and bell["y1"] <= 66.0
                           and bool(toasts) and toasts["y0"] >= 66.5,
                           {"bell": bell, "badge": badge, "toasts": toasts})
                dismiss_bounds = [controls.get("toast-dismiss-%d" % i)
                                  for i in st["notifications"]["toasts"]]
                self.check(prefix + ".toasts_stack_vertically_inside_floating_stack",
                           len(dismiss_bounds) == 3
                           and all(bool(b) and bool(toasts)
                                   and b["x0"] >= toasts["x0"] - 0.5
                                   and b["x1"] <= toasts["x1"] + 0.5
                                   for b in dismiss_bounds)
                           and all(dismiss_bounds[i]["y1"] < dismiss_bounds[i + 1]["y0"]
                                   for i in range(len(dismiss_bounds) - 1)),
                           {"dismiss": dismiss_bounds, "toasts": toasts})
                # Scrolling the workspace must not move the floating stack.
                before_scroll = controls.get("notification-toasts")
                d.scroll(300, (scroll["top"] + scroll["bottom"]) / 2.0, 220)
                after_scroll = (d.layout().get("control_bounds") or {}).get("notification-toasts")
                self.check(prefix + ".toasts_stay_floating_while_workspace_scrolls",
                           bool(before_scroll) and bool(after_scroll)
                           and abs(before_scroll["x0"] - after_scroll["x0"]) <= 0.5
                           and abs(before_scroll["y0"] - after_scroll["y0"]) <= 0.5,
                           {"before": before_scroll, "after": after_scroll})
                d.scroll(300, (scroll["top"] + scroll["bottom"]) / 2.0, -220)
                if W == 720:
                    shot = self.out / "screenshots" / "f02-floating-toasts-720x800.png"
                    shot.parent.mkdir(parents=True, exist_ok=True)
                    d.shot(str(shot))
                    self.artifacts.setdefault("f02_screenshots", []).append(shot.name)

                # Bell opens the existing message center; marking all read
                # clears the badge but keeps toasts and history.
                result, _ = self.click_header_control(
                    d, "notifications-bell", W, H, prefix + ".open_message_center")
                st = d.state()
                self.check(prefix + ".message_center_opens_over_toasts",
                           result is not None
                           and (st.get("theme") or {}).get("notifications_open") is True
                           and st["notifications"]["toasts"] == [3, 2, 1]
                           and len(st["notifications"]["items"]) == 3,
                           {"theme": st.get("theme"), "toasts": st["notifications"]["toasts"]})
                self.click_recorded(d, "notifications-mark-all-read", prefix + ".mark_all_read")
                st = d.state()
                controls_after_read = d.layout().get("control_bounds") or {}
                self.check(prefix + ".mark_all_read_clears_badge_keeps_toasts_and_history",
                           st["notifications"]["unread"] == 0
                           and controls_after_read.get("notifications-bell-badge") is None
                           and st["notifications"]["toasts"] == [3, 2, 1]
                           and len(st["notifications"]["items"]) == 3,
                           {"notifications": st["notifications"],
                            "badge": controls_after_read.get("notifications-bell-badge")})
                self.click_recorded(d, "notifications-close", prefix + ".close_message_center")
                st = d.state()
                self.check(prefix + ".message_center_closes",
                           (st.get("theme") or {}).get("notifications_open") is False,
                           {"theme": st.get("theme")})
                self.click_recorded(d, "toast-dismiss-3", prefix + ".dismiss_newest_toast")
                st = d.state()
                controls_dismissed = d.layout().get("control_bounds") or {}
                self.check(prefix + ".toast_dismiss_keeps_history_and_remaining_toasts",
                           st["notifications"]["toasts"] == [2, 1]
                           and len(st["notifications"]["items"]) == 3
                           and st["notifications"]["unread"] == 0
                           and controls_dismissed.get("toast-dismiss-3") is None
                           and ("toast-dismiss-2" in controls_dismissed),
                           {"notifications": st["notifications"],
                            "dismiss3": controls_dismissed.get("toast-dismiss-3")})
                self.click_header_control(
                    d, "notifications-bell", W, H, prefix + ".reopen_message_center")
                st = d.state()
                self.check(prefix + ".dismissed_toast_remains_in_message_center_history",
                           (st.get("theme") or {}).get("notifications_open") is True
                           and len(st["notifications"]["items"]) == 3,
                           {"theme": st.get("theme"), "items": len(st["notifications"]["items"])})
                self.click_recorded(d, "notifications-filter-error", prefix + ".filter_error")
                st = d.state()
                self.check(prefix + ".message_center_filter_works",
                           (st.get("theme") or {}).get("notification_filter") == "error",
                           {"filter": (st.get("theme") or {}).get("notification_filter")})
                self.click_recorded(d, "notifications-close", prefix + ".close_after_filter")

                # Tunnel content stays within the viewport while toasts float
                # above the workspace without shifting its scroll origin.
                d.nav("tunnel")
                layout = d.layout()
                scroll = layout.get("scroll") or {}
                self.check(prefix + ".tunnel_scroll_origin_unchanged_by_toasts",
                           bool(scroll) and abs(scroll.get("top", 0) - 66.0) <= 0.5,
                           {"scroll": scroll})
                for ctrl in ("frp-token-panel", "frp-error-banner",
                             "frp-metric-online-clients", "frp-metric-registered-proxies",
                             "frp-metric-offline-proxies"):
                    b = None
                    for _ in range(8):
                        layout = d.layout()
                        controls = layout.get("control_bounds") or {}
                        scroll = layout.get("scroll") or {}
                        b = controls.get(ctrl)
                        if not b or not scroll or scroll.get("height", 0) <= 0:
                            break
                        if (b["x0"] >= 208.0 - 0.5 and b["x1"] <= W - 6.0 + 0.5
                                and b["y0"] >= scroll["top"] - 0.5
                                and b["y1"] <= scroll["bottom"] + 0.5):
                            break
                        cx = scroll["left"] + scroll["width"] / 2.0
                        cy = (scroll["top"] + scroll["bottom"]) / 2.0
                        if b["y1"] > scroll["bottom"] - 0.5:
                            dy = -min(180.0, max(20.0, b["y1"] - (scroll["bottom"] - 4.0)))
                        elif b["y0"] < scroll["top"] + 0.5:
                            dy = min(180.0, max(20.0, (scroll["top"] + 4.0) - b["y0"]))
                        else:
                            break
                        d.scroll(cx, cy, dy)
                    layout = d.layout()
                    controls = layout.get("control_bounds") or {}
                    scroll = layout.get("scroll") or {}
                    b = controls.get(ctrl)
                    visible = bool(b and scroll and b["w"] > 0 and b["h"] > 0
                                   and b["x0"] >= 208.0 - 0.5 and b["x1"] <= W - 6.0 + 0.5
                                   and b["y0"] >= scroll["top"] - 0.5
                                   and b["y1"] <= scroll["bottom"] + 0.5)
                    self.check(prefix + ".tunnel_readable." + ctrl, visible,
                               {"bounds": b, "scroll": scroll})
                controls_tunnel = d.layout().get("control_bounds") or {}
                self.check(prefix + ".tunnel_toasts_still_floating",
                           floating_ok(controls_tunnel.get("notification-toasts"), W),
                           {"toasts": controls_tunnel.get("notification-toasts")})
                if W == 720:
                    shot = self.out / "screenshots" / "f02-narrow-tunnel-floating.png"
                    shot.parent.mkdir(parents=True, exist_ok=True)
                    d.shot(str(shot))
                    self.artifacts.setdefault("f02_screenshots", []).append(shot.name)
            finally:
                d.quit()

        # History page: floating toasts do not push the avg-duration metric or
        # reserve space above the fixed-viewport workspace.
        tag = "f02-history-720x800"
        d, _ = self.start_fixture(fx_path, "history", tag, width=720, height=800)
        try:
            d.theme("light")
            st = d.state()
            layout = d.layout()
            controls = layout.get("control_bounds") or {}
            scroll = layout.get("scroll") or {}
            toasts = controls.get("notification-toasts")
            avg = controls.get("history-stat-avg")
            self.check("f02.history.720x800.floating_toasts_visible",
                       len(st["notifications"]["toasts"]) == 3
                       and floating_ok(toasts, 720)
                       and "audit-list" in controls,
                       {"toasts": toasts, "scroll": scroll,
                        "controls": sorted(controls.keys()),
                        "notifications": st["notifications"]})
            self.check("f02.history.720x800.avg_metric_visible",
                       bool(avg) and avg["w"] > 0 and avg["h"] > 0
                       and avg["x0"] >= 208.0 - 0.5 and avg["x1"] <= 720.0 - 6.0 + 0.5
                       and avg["y0"] >= 66.0 - 0.5 and avg["y1"] <= 800.0 - 6.0 + 0.5,
                       {"avg": avg})
        finally:
            d.quit()

    def run_history_title_states(self, fixture):
        """PPY-54 D-1: verify the history title row in light/dark across the
        loading, success and failure states. The permanent green '实时' pill is
        removed; first load shows '加载中…', success shows '最近更新 HH:MM:SS',
        and auto-refresh failures keep both the timestamp and the page hint."""
        base = json.loads(Path(fixture).read_text(encoding="utf-8"))
        fx = json.loads(json.dumps(base))
        fx["name"] = "history-title-states"
        fx["audit_loading"] = True
        drafts = fx.setdefault("drafts", {})
        drafts["audit_tool"] = ""
        drafts["audit_selected_id"] = None
        fx_path = self.work / "history-title-states.json"
        fx_path.write_text(json.dumps(fx, ensure_ascii=False), encoding="utf-8")
        items = base["audit_page"]["items"]
        stats = base["audit_stats"]
        sessions_doc = base["sessions"]
        approvals_doc = base["approvals"]
        offset = base.get("utc_offset_seconds", 0)
        local = (base["now_unix"] + offset) % 86400
        expected_time = "%02d:%02d:%02d" % (
            local // 3600, (local % 3600) // 60, local % 60)
        success_label = "最近更新 " + expected_time
        shots_dir = self.out / "screenshots" / "history"
        shots_dir.mkdir(parents=True, exist_ok=True)
        W, H = 1280, 800

        def check_title_row(prefix, state_name, d, mode, st):
            name = prefix + "." + state_name
            cb = d.layout().get("control_bounds") or {}
            title = cb.get("history-header-title")
            meta = cb.get("history-header-meta")
            row = cb.get("history-header-row")
            palette = (st.get("theme") or {}).get("palette") or {}
            layout_ok = (
                bool(title) and bool(meta) and bool(row)
                and title["w"] > 0 and title["h"] > 0
                and meta["w"] > 0 and meta["h"] > 0
                and row["x0"] <= title["x0"] + 0.5
                and row["x1"] >= meta["x1"] - 0.5
                and row["x0"] >= 208.0
                and row["x1"] <= W - 6.0 + 0.5
                and row["y0"] >= 66.0
                and row["y1"] <= H - 6.0 + 0.5
                and meta["x0"] > title["x1"]
                and meta["x0"] - title["x1"] <= 16.0
                and abs((title["y0"] + title["y1"]) / 2.0
                        - (meta["y0"] + meta["y1"]) / 2.0) <= 2.0
            )
            self.check(name + ".header_row_layout",
                       layout_ok,
                       {"title": title, "meta": meta, "row": row,
                        "gap": (meta["x0"] - title["x1"])
                        if title and meta else None})
            has_palette = all(isinstance(palette.get(k), int) for k in
                              ("bg", "text", "text_faint", "success_soft"))
            title_contrast = (wcag_contrast(palette["text"], palette["bg"])
                              if has_palette else None)
            meta_contrast = (wcag_contrast(palette["text_faint"], palette["bg"])
                             if has_palette else None)
            self.check(name + ".theme_mode_and_contrast",
                       (st.get("theme") or {}).get("mode") == mode
                       and has_palette
                       and title_contrast >= 4.5
                       and meta_contrast >= 4.5,
                       {"mode": (st.get("theme") or {}).get("mode"),
                        "title_contrast": round(title_contrast, 2)
                        if title_contrast is not None else None,
                        "meta_contrast": round(meta_contrast, 2)
                        if meta_contrast is not None else None})
            path = shots_dir / ("history-title-%s-%s.png" % (state_name, mode))
            shot = d.shot(str(path))
            self.check(name + ".screenshot",
                       shot.get("dims") == [W * 2, H * 2]
                       and path.exists() and path.stat().st_size > 20000,
                       {"path": path.name, "dims": shot.get("dims"),
                        "bytes": path.stat().st_size if path.exists() else 0})
            im = load_image(path)
            if im["pixel"] is None or not layout_ok or not has_palette:
                self.skip(name + ".no_green_realtime_pill_pixels",
                          "sips/PIL image decoder unavailable or layout/palette missing")
            else:
                scale = im["width"] / float(W)
                x0 = max(0, int((title["x0"] - 2.0) * scale))
                x1 = min(im["width"], int((title["x0"] + 260.0) * scale))
                y0 = max(0, int((row["y0"] - 5.0) * scale))
                y1 = min(im["height"], int((row["y1"] + 5.0) * scale))
                target = rgb_tuple(palette["success_soft"])
                hits = 0
                for yy in range(y0, y1):
                    for xx in range(x0, x1):
                        pixel = im["pixel"](xx, yy)
                        if pixel is not None and close_rgb(pixel, target, 2):
                            hits += 1
                self.check(name + ".no_green_realtime_pill_pixels",
                           hits == 0,
                           {"success_soft": palette["success_soft"], "hits": hits,
                            "region": [x0, y0, x1, y1]})
            self.artifacts.setdefault("history_title_screenshots", []).append(path.name)
            return cb

        for mode in ("light", "dark"):
            prefix = "history_title." + mode
            d, _ = self.start_fixture(fx_path, "history",
                                      "history-title-" + mode,
                                      width=W, height=H)
            try:
                d.theme(mode)
                s_loading = d.state()
                self.check(prefix + ".loading.model",
                           s_loading.get("workspace") == "History"
                           and s_loading["audit"].get("last_refreshed_ms") == 0
                           and s_loading["audit"].get("last_updated_label") == "加载中…"
                           and s_loading["audit"].get("error") is None
                           and s_loading["auto_refresh"].get("history_hint") is None,
                           {"workspace": s_loading.get("workspace"),
                            "last_refreshed_ms": s_loading["audit"].get("last_refreshed_ms"),
                            "last_updated_label": s_loading["audit"].get("last_updated_label"),
                            "error": s_loading["audit"].get("error"),
                            "history_hint": s_loading["auto_refresh"].get("history_hint")})
                check_title_row(prefix, "loading", d, mode, s_loading)

                seq = d.state()["model_meta"]["next_request_seq"]
                result, _ = self.click_control(d, "audit-query", W, H,
                                               prefix + ".query")
                s_click = d.state()
                query_reqs = self.requests_after(s_click, seq)
                self.check(prefix + ".success.query_issue_requests",
                           result is not None
                           and [r.get("kind") for r in query_reqs]
                           == ["AuditQuery", "AuditStats"],
                           {"requests": query_reqs})
                if len(query_reqs) >= 2:
                    d.respond(query_reqs[0]["seq"],
                              {"items": items, "total": len(items)})
                    d.respond(query_reqs[1]["seq"], stats)
                # Let the transient user-action success toast expire so the
                # state screenshots focus on the title row; last_refreshed_ms
                # stays at the fixture's fixed 23:00:00 timestamp.
                d.tick(5000)
                s_ok = d.state()
                self.check(prefix + ".success.model",
                           s_ok["audit"].get("last_refreshed_ms", 0) > 0
                           and s_ok["audit"].get("last_updated_label") == success_label
                           and s_ok["audit"].get("error") is None
                           and s_ok["auto_refresh"].get("history_hint") is None,
                           {"last_refreshed_ms": s_ok["audit"].get("last_refreshed_ms"),
                            "last_updated_label": s_ok["audit"].get("last_updated_label"),
                            "expected": success_label,
                            "error": s_ok["audit"].get("error"),
                            "history_hint": s_ok["auto_refresh"].get("history_hint")})
                check_title_row(prefix, "success", d, mode, s_ok)

                def fail_batch(attempt):
                    for i in range(3):
                        poll = d.poll()
                        self.check("%s.failure%d.quiet_poll_%d"
                                   % (prefix, attempt, i + 1),
                                   poll["requests"] == [] and poll["planned"] == [],
                                   poll)
                    poll = d.poll()
                    reqs = poll["requests"]
                    self.check("%s.failure%d.batch" % (prefix, attempt),
                               [r.get("kind") for r in reqs]
                               == ["AuditRefresh", "AuditStats",
                                   "SessionsList", "ApprovalsList"]
                               and all(r.get("origin") == "Background" for r in reqs),
                               {"poll": poll})
                    for req in reqs:
                        if req["kind"] == "AuditRefresh":
                            d.respond(req["seq"], error={
                                "code": "sidecar_unavailable",
                                "message": "ipc timeout"})
                        elif req["kind"] == "AuditStats":
                            d.respond(req["seq"], stats)
                        elif req["kind"] == "SessionsList":
                            d.respond(req["seq"], sessions_doc)
                        else:
                            d.respond(req["seq"], approvals_doc)

                fail_batch(1)
                s_f1 = d.state()
                cb_f1 = d.layout().get("control_bounds") or {}
                self.check(prefix + ".failure.first_failure_no_hint_keeps_time",
                           s_f1["auto_refresh"].get("history_hint") is None
                           and "history-auto-refresh-hint" not in cb_f1
                           and s_f1["audit"].get("last_refreshed_ms", 0) > 0
                           and s_f1["audit"].get("last_updated_label") == success_label
                           and s_f1["audit"].get("error") is None,
                           {"last_updated_label": s_f1["audit"].get("last_updated_label"),
                            "history_hint": s_f1["auto_refresh"].get("history_hint"),
                            "has_hint_control": "history-auto-refresh-hint" in cb_f1,
                            "error": s_f1["audit"].get("error")})

                fail_batch(2)
                s_fail = d.state()
                hint = s_fail["auto_refresh"].get("history_hint") or ""
                self.check(prefix + ".failure.second_failure_hint_keeps_time",
                           "活动历史自动请求记录刷新连续失败 2 次" in hint
                           and "ipc timeout" in hint
                           and s_fail["audit"].get("last_refreshed_ms", 0) > 0
                           and s_fail["audit"].get("last_updated_label") == success_label
                           and s_fail["audit"].get("error") is None,
                           {"history_hint": hint,
                            "last_updated_label": s_fail["audit"].get("last_updated_label"),
                            "error": s_fail["audit"].get("error")})
                cb_fail = check_title_row(prefix, "failure", d, mode, s_fail)
                hint_b = cb_fail.get("history-auto-refresh-hint")
                title_b = cb_fail.get("history-header-title")
                self.check(prefix + ".failure.hint_visible_above_title",
                           bool(hint_b) and bool(title_b)
                           and hint_b["w"] > 0 and hint_b["h"] > 0
                           and hint_b["x0"] >= 208.0
                           and hint_b["x1"] <= W - 6.0 + 0.5
                           and hint_b["y0"] >= 66.0
                           and hint_b["y1"] <= title_b["y0"] + 0.5,
                           {"hint": hint_b, "title": title_b})
            finally:
                d.quit()

    def run_auto_refresh_and_screenshot(self, fixture):
        """Tunnel/History entry + timer auto refresh, removed manual refresh
        buttons, polling stop on leaving, failure page hints, and screenshot
        history preview (available + missing originals, refresh retention)."""
        base = json.loads(Path(fixture).read_text(encoding="utf-8"))
        fx = json.loads(json.dumps(base))
        cfg = {
            "listen_host": "127.0.0.1",
            "listen_port": 7000,
            "proxy_bind_host": "127.0.0.1",
            "token_configured": True,
            "tls_force": True,
            "allowed_ports": "6000-6100",
            "http_port": 0,
            "https_port": 0,
            "external_addresses": [
                {"id": "addr_1", "label": "公网入口", "host": "frp.example.com",
                 "port": 7000, "enabled": True},
            ],
        }

        def frp_state(proxies=0, clients=0, online=0):
            proxy_rows = [{
                "name": "web-%d" % (i + 1), "type": "tcp",
                "entry": "frp.example.com:%d" % (6000 + i),
                "entry_available": True, "client_id": "c1", "client_key": "c1",
                "client_online": True, "client_known": True, "state": "online",
                "registered": True, "today_traffic_in": 10 + i,
                "today_traffic_out": 20 + i,
            } for i in range(proxies)]
            client_rows = [{
                "key": "c%d" % (i + 1), "name": "office-pc-%d" % (i + 1),
                "client_id": "c%d" % (i + 1), "online": True,
                "registered": 1, "total": 1,
            } for i in range(clients)]
            return {"state": {
                "status": "running",
                "running": True,
                "dirty": False,
                "applied": cfg,
                "draft": cfg,
                "token_configured": True,
                "token_masked": "egofrp_••••••••",
                "version": "0.72.1",
                "started_at": "2026-12-18T14:20:00Z",
                "last_error": "",
                "proxies": proxy_rows,
                "clients": client_rows,
                "metrics": {
                    "online_clients": online,
                    "registered_proxies": proxies,
                    "offline_proxies": 0,
                },
                "events": [],
            }}

        frp_fixture = json.loads(json.dumps(frp_state()["state"]))
        frp_fixture["active_tab"] = "services"
        fx["frp"] = frp_fixture
        snapshot_row = next(r for r in fx["audit_page"]["items"]
                            if r["id"] == "req_snapshot_01")
        missing_row = json.loads(json.dumps(snapshot_row))
        missing_row.update({
            "id": "req_screenshot_missing_01",
            "mcp_request_id": "req_screenshot_missing_01",
            "tool": "screenshot",
            "screenshot_id": "shot_missing_01",
            "ts": 1797604320000,
            "result_summary": "{\"screenshot_id\":\"shot_missing_01\"}",
        })
        fx["audit_page"]["items"].insert(3, missing_row)
        fx["audit_page"]["total"] = len(fx["audit_page"]["items"])
        fx_path = self.work / "auto-refresh-screenshot.json"
        fx_path.write_text(json.dumps(fx, ensure_ascii=False), encoding="utf-8")
        all_items = fx["audit_page"]["items"]
        stats = fx["audit_stats"]
        sessions_doc = fx["sessions"]
        approvals_doc = fx["approvals"]

        def controls(d):
            return d.layout().get("control_bounds") or {}

        def make_stats(total):
            value = json.loads(json.dumps(stats))
            value["total"] = total
            return value

        def respond_batch(d, requests, values):
            for req in requests:
                d.respond(req["seq"], values[req["kind"]])

        # ---- Tunnel entry/poll/dedupe/failure hint + stop on leave ----
        prefix = "auto_refresh.tunnel"
        d, _ = self.start_fixture(fx_path, "overview", "auto-refresh-tunnel",
                                  width=1280, height=800)
        try:
            d.theme("light")
            s0 = d.state()
            seq0 = s0["model_meta"]["next_request_seq"]
            d.nav("tunnel")
            s = d.state()
            enter = self.requests_after(s, seq0)
            self.check(prefix + ".enter_issues_one_background_frp_get",
                       len(enter) == 1
                       and s["auto_refresh"]["pending"] == ["frp_get"],
                       {"requests": enter, "pending": s["auto_refresh"]["pending"]})
            self.assert_request(prefix + ".enter_request", enter[0] if enter else None,
                                "frp.get", "FrpGet", {}, origin="Background")
            cb = controls(d)
            self.check(prefix + ".header_manual_refresh_and_config_removed",
                       cb.get("frp-refresh") is None
                       and cb.get("frp-header-config") is None
                       and "frp-tab-config" in cb,
                       {"refresh": cb.get("frp-refresh"),
                        "header_config": cb.get("frp-header-config"),
                        "in_page_config_tab": cb.get("frp-tab-config")})
            result, _ = self.click_control(d, "frp-tab-config", 1280, 800,
                                           prefix + ".open_config_tab")
            s = d.state()
            self.check(prefix + ".in_page_config_tab_opens",
                       result is not None and s["frp"]["active_tab"] == "config",
                       {"result": result, "tab": s["frp"]["active_tab"]})
            d.cmd("focus frp-http-port")
            d.type_text("8080")
            s = d.state()
            self.check(prefix + ".draft_edit_recorded",
                       s["frp"]["form"]["http_port"] == "8080"
                       and s["frp"]["form_dirty"] is True
                       and (s.get("theme") or {}).get("focused_field") == "frp-http-port",
                       {"form": s["frp"]["form"],
                        "form_dirty": s["frp"]["form_dirty"],
                        "focused": (s.get("theme") or {}).get("focused_field")})
            before = d.state()
            if enter:
                d.respond(enter[0]["seq"], frp_state(proxies=1, clients=1, online=1))
            s = d.state()
            self.check(prefix + ".entry_success_silent_and_updates_services_clients",
                       s["frp"]["running"] is True
                       and s["frp"]["proxies_count"] == 1
                       and s["frp"]["clients_count"] == 1
                       and s["frp"]["metrics"].get("online_clients") == 1
                       and s["auto_refresh"]["pending"] == []
                       and s["notifications"] == before["notifications"]
                       and s["last_action"] == before["last_action"]
                       and s["model_meta"]["last_feedback_seq"]
                       == before["model_meta"]["last_feedback_seq"]
                       and s["frp"].get("error") is None,
                       {"frp": s["frp"], "pending": s["auto_refresh"]["pending"],
                        "notifications_changed": s["notifications"] != before["notifications"],
                        "last_action": s["last_action"],
                        "last_error": s["last_error"]})
            self.check(prefix + ".entry_refresh_preserves_draft_tab_and_focus",
                       s["frp"]["form"]["http_port"] == "8080"
                       and s["frp"]["form_dirty"] is True
                       and s["frp"]["active_tab"] == "config"
                       and (s.get("theme") or {}).get("focused_field") == "frp-http-port",
                       {"form": s["frp"]["form"], "tab": s["frp"]["active_tab"],
                        "focused": (s.get("theme") or {}).get("focused_field")})
            for i in range(3):
                poll = d.poll()
                self.check("%s.quiet_poll_%d" % (prefix, i + 1),
                           poll["requests"] == [] and poll["planned"] == [], poll)
            poll = d.poll()
            poll_reqs = poll["requests"]
            self.check(prefix + ".fourth_poll_issues_background_frp_get",
                       poll["planned"] == ["FrpGet"]
                       and len(poll_reqs) == 1
                       and d.state()["auto_refresh"]["pending"] == ["frp_get"],
                       {"poll": poll, "pending": d.state()["auto_refresh"]["pending"]})
            self.assert_request(prefix + ".poll_request",
                                poll_reqs[0] if poll_reqs else None,
                                "frp.get", "FrpGet", {}, origin="Background")
            s = d.state()
            seq_before_event = s["model_meta"]["next_request_seq"]
            d.push_event_refresh("frp.updated", 10, {"status": "running"})
            s = d.state()
            dup_reqs = self.requests_after(s, seq_before_event)
            self.check(prefix + ".event_refresh_dedupes_pending_poll",
                       dup_reqs == []
                       and s["auto_refresh"]["pending"] == ["frp_get"],
                       {"requests": dup_reqs, "pending": s["auto_refresh"]["pending"]})
            before_resp = d.state()
            if poll_reqs:
                d.respond(poll_reqs[0]["seq"], frp_state(proxies=2, clients=2, online=3))
            s = d.state()
            self.check(prefix + ".poll_success_updates_silently",
                       s["frp"]["proxies_count"] == 2
                       and s["frp"]["clients_count"] == 2
                       and s["frp"]["metrics"].get("online_clients") == 3
                       and s["auto_refresh"]["pending"] == []
                       and s["auto_refresh"]["tunnel_hint"] is None
                       and s["notifications"] == before_resp["notifications"]
                       and s["last_action"] == before_resp["last_action"]
                       and s["model_meta"]["last_feedback_seq"]
                       == before_resp["model_meta"]["last_feedback_seq"]
                       and s["frp"].get("error") is None,
                       {"frp": s["frp"], "pending": s["auto_refresh"]["pending"],
                        "hint": s["auto_refresh"]["tunnel_hint"]})
            self.check(prefix + ".poll_refresh_preserves_draft_tab_and_focus",
                       s["frp"]["form"]["http_port"] == "8080"
                       and s["frp"]["form_dirty"] is True
                       and s["frp"]["active_tab"] == "config"
                       and (s.get("theme") or {}).get("focused_field") == "frp-http-port",
                       {"form": s["frp"]["form"], "tab": s["frp"]["active_tab"],
                        "focused": (s.get("theme") or {}).get("focused_field")})

            # Two consecutive background failures surface a page hint only.
            for attempt, event_seq in ((1, 11), (2, 12)):
                before_event = d.state()
                seq_ev = before_event["model_meta"]["next_request_seq"]
                d.push_event_refresh("frp.updated", event_seq, {"status": "error"})
                mid = d.state()
                fail_reqs = self.requests_after(mid, seq_ev)
                self.check("%s.failure_event_%d_issues_frp_get" % (prefix, attempt),
                           len(fail_reqs) == 1
                           and fail_reqs[0]["kind"] == "FrpGet"
                           and fail_reqs[0]["origin"] == "Background"
                           and mid["auto_refresh"]["pending"] == ["frp_get"],
                           {"requests": fail_reqs,
                            "pending": mid["auto_refresh"]["pending"]})
                if fail_reqs:
                    d.respond(fail_reqs[0]["seq"],
                              error={"code": "sidecar_unavailable",
                                     "message": "frp ipc timeout"})
                after = d.state()
                failures = (after["auto_refresh"].get("failures") or {}).get("tunnel") or {}
                if attempt == 1:
                    self.check(prefix + ".first_failure_no_hint",
                               failures.get("consecutive_failures") == 1
                               and after["auto_refresh"]["tunnel_hint"] is None
                               and "frp-auto-refresh-hint" not in controls(d)
                               and after["frp"].get("error") is None
                               and after["notifications"] == before_event["notifications"]
                               and after["last_action"] == before_event["last_action"],
                               {"failures": after["auto_refresh"].get("failures"),
                                "hint": after["auto_refresh"]["tunnel_hint"],
                                "frp_error": after["frp"].get("error"),
                                "notifications_changed":
                                    after["notifications"] != before_event["notifications"]})
                else:
                    hint = after["auto_refresh"]["tunnel_hint"] or ""
                    self.check(prefix + ".second_failure_shows_page_hint_without_toast",
                               failures.get("consecutive_failures") == 2
                               and "内网穿透自动状态刷新连续失败 2 次" in hint
                               and "frp ipc timeout" in hint
                               and "frp-auto-refresh-hint" in controls(d)
                               and after["frp"].get("error") is None
                               and after["notifications"] == before_event["notifications"]
                               and after["last_action"] == before_event["last_action"]
                               and after["model_meta"]["last_feedback_seq"]
                               == before_event["model_meta"]["last_feedback_seq"],
                               {"failures": after["auto_refresh"].get("failures"),
                                "hint": hint,
                                "controls": list(controls(d).keys()),
                                "frp_error": after["frp"].get("error"),
                                "notifications_changed":
                                    after["notifications"] != before_event["notifications"]})
            before_success = d.state()
            seq_ev = before_success["model_meta"]["next_request_seq"]
            d.push_event_refresh("frp.updated", 13, {"status": "running"})
            mid = d.state()
            ok_reqs = self.requests_after(mid, seq_ev)
            if ok_reqs:
                d.respond(ok_reqs[0]["seq"], frp_state(proxies=3, clients=3, online=5))
            s = d.state()
            self.check(prefix + ".success_clears_hint_and_keeps_draft",
                       s["auto_refresh"]["tunnel_hint"] is None
                       and "frp-auto-refresh-hint" not in controls(d)
                       and "tunnel" not in (s["auto_refresh"].get("failures") or {})
                       and s["frp"]["proxies_count"] == 3
                       and s["frp"]["clients_count"] == 3
                       and s["frp"]["metrics"].get("online_clients") == 5
                       and s["frp"]["form"]["http_port"] == "8080"
                       and s["notifications"] == before_success["notifications"]
                       and s["last_action"] == before_success["last_action"],
                       {"hint": s["auto_refresh"]["tunnel_hint"],
                        "failures": s["auto_refresh"].get("failures"),
                        "frp": s["frp"]})
            seq_leave = d.state()["model_meta"]["next_request_seq"]
            d.nav("keys")
            s = d.state()
            self.check(prefix + ".leaving_page_stops_polling",
                       s["workspace"] == "Keys"
                       and self.requests_after(s, seq_leave) == []
                       and s["auto_refresh"]["pending"] == []
                       and s["auto_refresh"]["tunnel_hint"] is None,
                       {"workspace": s["workspace"],
                        "requests": self.requests_after(s, seq_leave),
                        "pending": s["auto_refresh"]["pending"]})
            for i in range(4):
                poll = d.poll()
                self.check("%s.keys_poll_%d_no_tunnel_refresh" % (prefix, i + 1),
                           poll["requests"] == [] and poll["planned"] == [], poll)
        finally:
            d.quit()

        # ---- History entry/poll/dedupe/failure hint + state retention ----
        prefix = "auto_refresh.history"
        d, _ = self.start_fixture(fx_path, "overview", "auto-refresh-history",
                                  width=1280, height=800)
        try:
            d.theme("light")
            s0 = d.state()
            seq0 = s0["model_meta"]["next_request_seq"]
            d.nav("history")
            s = d.state()
            enter = self.requests_after(s, seq0)
            kinds = [r.get("kind") for r in enter]
            self.check(prefix + ".enter_issues_four_background_requests",
                       kinds == ["AuditRefresh", "AuditStats", "SessionsList",
                                 "ApprovalsList"]
                       and all(r.get("origin") == "Background" for r in enter)
                       and s["auto_refresh"]["pending"] == [
                           "approvals_list", "audit_refresh", "audit_stats",
                           "sessions_list"],
                       {"kinds": kinds, "requests": enter,
                        "pending": s["auto_refresh"]["pending"]})
            self.assert_request(prefix + ".enter_audit_refresh", enter[0] if enter else None,
                                "audit.query", "AuditRefresh", {"limit": 500},
                                origin="Background")
            self.assert_request(prefix + ".enter_audit_stats",
                                enter[1] if len(enter) > 1 else None,
                                "audit.stats", "AuditStats", {}, origin="Background")
            self.assert_request(prefix + ".enter_sessions_list",
                                enter[2] if len(enter) > 2 else None,
                                "sessions.list", "SessionsList", {},
                                origin="Background")
            self.assert_request(prefix + ".enter_approvals_list",
                                enter[3] if len(enter) > 3 else None,
                                "approvals.list", "ApprovalsList", {},
                                origin="Background")
            cb = controls(d)
            self.check(prefix + ".header_and_record_refresh_buttons_removed",
                       all(cb.get(k) is None for k in
                           ("sessions-refresh", "audit-refresh",
                            "audit-stats-refresh"))
                       and "audit-query" in cb,
                       {"sessions_refresh": cb.get("sessions-refresh"),
                        "audit_refresh": cb.get("audit-refresh"),
                        "audit_stats_refresh": cb.get("audit-stats-refresh"),
                        "audit_query": cb.get("audit-query")})
            before = d.state()
            respond_batch(d, enter, {
                "AuditRefresh": {"items": all_items, "total": len(all_items)},
                "AuditStats": stats,
                "SessionsList": sessions_doc,
                "ApprovalsList": approvals_doc,
            })
            s = d.state()
            self.check(prefix + ".enter_responses_apply_silently",
                       s["auto_refresh"]["pending"] == []
                       and len(s["audit"]["page"]["items"]) == len(all_items)
                       and s["audit"]["page"]["total"] == len(all_items)
                       and s["audit"]["stats"]["total"] == stats["total"]
                       and s["notifications"] == before["notifications"]
                       and s["last_action"] == before["last_action"]
                       and s["model_meta"]["last_feedback_seq"]
                       == before["model_meta"]["last_feedback_seq"]
                       and s["audit"].get("error") is None,
                       {"pending": s["auto_refresh"]["pending"],
                        "items": len(s["audit"]["page"]["items"]),
                        "stats": s["audit"]["stats"],
                        "notifications_changed":
                            s["notifications"] != before["notifications"]})

            # Change session selection through the detail page and return,
            # then expand a record and apply a non-empty filter.
            sid2 = "sess_a1b2c3d4e5f60718"
            session2 = next(x for x in sessions_doc["sessions"] if x["id"] == sid2)
            seq_open = d.state()["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-select-" + sid2, 1280, 800,
                                           prefix + ".select_second_session")
            s = d.state()
            open_reqs = self.requests_after(s, seq_open)
            self.check(prefix + ".session_selection_changes",
                       result is not None
                       and s["sessions"].get("detail_open") is True
                       and s["sessions"].get("selected_session_id") == sid2
                       and len(open_reqs) == 2,
                       {"result": result, "sessions": s["sessions"],
                        "requests": open_reqs})
            if len(open_reqs) == 2:
                self.assert_request(prefix + ".open_session_detail_request",
                                    open_reqs[0], "sessions.get", "SessionDetail",
                                    {"id": sid2})
                self.assert_request(prefix + ".open_session_audit_request",
                                    open_reqs[1], "audit.session", "SessionAudit",
                                    {"session_id": sid2, "limit": 50},
                                    origin="Background")
                d.respond(open_reqs[0]["seq"], {"session": session2})
                d.respond(open_reqs[1]["seq"], {"items": all_items,
                                                "total": len(all_items)})
            result, _ = self.click_control(d, "session-back", 1280, 800,
                                           prefix + ".back_to_history_list")
            s = d.state()
            self.check(prefix + ".session_selection_survives_back",
                       result is not None
                       and s["sessions"].get("detail_open") is False
                       and s["sessions"].get("selected_session_id") == sid2,
                       {"sessions": s["sessions"]})
            self.scroll_into_list_view(d, "audit-row-card-req_resume_01")
            result, _ = self.click_control(d, "audit-row-card-req_resume_01",
                                           1280, 800,
                                           prefix + ".select_expand_row")
            s = d.state()
            self.scroll_into_list_view(
                d, "audit-detail-toggle-req_resume_01-params")
            result2, _ = self.click_control(
                d, "audit-detail-toggle-req_resume_01-params", 1280, 800,
                prefix + ".expand_long_detail")
            s = d.state()
            self.check(prefix + ".row_expanded_before_refresh",
                       result is not None and result2 is not None
                       and s["audit"].get("selected_id") == "req_resume_01"
                       and "req_resume_01:params" in
                       ((s.get("theme") or {}).get("audit_detail_expanded") or []),
                       {"selected": s["audit"].get("selected_id"),
                        "expanded": (s.get("theme") or {}).get(
                            "audit_detail_expanded")})
            seq_clear = s["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "audit-clear", 1280, 800,
                                           prefix + ".clear_filters")
            s = d.state()
            clear_reqs = self.requests_after(s, seq_clear)
            self.check(prefix + ".clear_issues_query_and_stats",
                       result is not None
                       and [r.get("kind") for r in clear_reqs]
                       == ["AuditQuery", "AuditStats"]
                       and clear_reqs[0].get("params") == {"limit": 500}
                       and clear_reqs[1].get("origin") == "Background",
                       {"requests": clear_reqs})
            if len(clear_reqs) == 2:
                d.respond(clear_reqs[0]["seq"],
                          {"items": all_items, "total": len(all_items)})
                d.respond(clear_reqs[1]["seq"], stats)
            s = d.state()
            self.check(prefix + ".clear_preserves_selection_and_expanded",
                       s["audit"].get("selected_id") == "req_resume_01"
                       and "req_resume_01:params" in
                       ((s.get("theme") or {}).get("audit_detail_expanded") or []),
                       {"selected": s["audit"].get("selected_id"),
                        "expanded": (s.get("theme") or {}).get(
                            "audit_detail_expanded")})
            d.cmd("focus audit-tool")
            d.type_text("resume_request")
            s = d.state()
            self.check(prefix + ".filter_draft_typed",
                       s["audit"]["filter_form"]["tool"] == "resume_request"
                       and s["audit"]["filter"]["tool"] == "",
                       {"form": s["audit"]["filter_form"],
                        "filter": s["audit"]["filter"]})
            seq_query = s["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "audit-query", 1280, 800,
                                           prefix + ".apply_filter_query")
            s = d.state()
            filter_reqs = self.requests_after(s, seq_query)
            self.check(prefix + ".filter_query_requests",
                       result is not None
                       and [r.get("kind") for r in filter_reqs]
                       == ["AuditQuery", "AuditStats"]
                       and filter_reqs[0].get("params")
                       == {"limit": 500, "tool": "resume_request"}
                       and filter_reqs[1].get("params")
                       == {"tool": "resume_request"},
                       {"requests": filter_reqs})
            filtered_items = [r for r in all_items
                              if r.get("tool") == "resume_request"]
            stats_129 = make_stats(129)
            if len(filter_reqs) == 2:
                d.respond(filter_reqs[0]["seq"],
                          {"items": filtered_items,
                           "total": len(filtered_items)})
                d.respond(filter_reqs[1]["seq"], stats_129)
            s = d.state()
            self.check(prefix + ".applied_filter_and_stats_updated",
                       s["audit"]["filter"]["tool"] == "resume_request"
                       and s["audit"]["filter"]["key_id"] == ""
                       and s["audit"]["page"]["total"] == len(filtered_items)
                       and s["audit"]["stats"]["total"] == 129
                       and s["audit"].get("selected_id") == "req_resume_01"
                       and "req_resume_01:params" in
                       ((s.get("theme") or {}).get("audit_detail_expanded") or []),
                       {"filter": s["audit"]["filter"], "page": s["audit"]["page"],
                        "stats": s["audit"]["stats"],
                        "selected": s["audit"].get("selected_id"),
                        "expanded": (s.get("theme") or {}).get(
                            "audit_detail_expanded")})
            d.cmd("focus audit-key-id")
            d.type_text("draft-key-7f")
            s = d.state()
            self.check(prefix + ".unsubmitted_draft_recorded",
                       s["audit"]["filter_form"]["key_id"] == "draft-key-7f"
                       and s["audit"]["filter"]["key_id"] == "",
                       {"form": s["audit"]["filter_form"],
                        "filter": s["audit"]["filter"]})
            base_notif = s["notifications"]
            base_action = s["last_action"]
            base_feedback = s["model_meta"]["last_feedback_seq"]
            base_error = s["audit"].get("error")
            for i in range(3):
                poll = d.poll()
                self.check("%s.quiet_poll_%d" % (prefix, i + 1),
                           poll["requests"] == [] and poll["planned"] == [], poll)
            poll = d.poll()
            poll_reqs = poll["requests"]
            self.check(prefix + ".fourth_poll_issues_full_batch_with_applied_filter",
                       poll["planned"] == ["AuditRefresh", "AuditStats",
                                           "SessionsList", "ApprovalsList"]
                       and [r.get("kind") for r in poll_reqs]
                       == ["AuditRefresh", "AuditStats", "SessionsList",
                           "ApprovalsList"]
                       and all(r.get("origin") == "Background" for r in poll_reqs)
                       and d.state()["auto_refresh"]["pending"] == [
                           "approvals_list", "audit_refresh", "audit_stats",
                           "sessions_list"],
                       {"poll": poll,
                        "pending": d.state()["auto_refresh"]["pending"]})
            self.assert_request(prefix + ".poll_audit_refresh",
                                poll_reqs[0] if poll_reqs else None,
                                "audit.query", "AuditRefresh",
                                {"limit": 500, "tool": "resume_request"},
                                origin="Background")
            self.assert_request(prefix + ".poll_audit_stats",
                                poll_reqs[1] if len(poll_reqs) > 1 else None,
                                "audit.stats", "AuditStats",
                                {"tool": "resume_request"},
                                origin="Background")
            self.assert_request(prefix + ".poll_sessions_list",
                                poll_reqs[2] if len(poll_reqs) > 2 else None,
                                "sessions.list", "SessionsList", {},
                                origin="Background")
            self.assert_request(prefix + ".poll_approvals_list",
                                poll_reqs[3] if len(poll_reqs) > 3 else None,
                                "approvals.list", "ApprovalsList", {},
                                origin="Background")
            s = d.state()
            seq_before_event = s["model_meta"]["next_request_seq"]
            d.push_event_refresh("audit.updated", 20, {
                "id": "req_event_dedupe", "tool": "navigate",
                "mcp_method": "tools/call", "result_status": "success",
            })
            s = d.state()
            dup_reqs = self.requests_after(s, seq_before_event)
            dup_kinds = [r.get("kind") for r in dup_reqs]
            self.check(prefix + ".event_refresh_dedupes_pending_batch",
                       not any(k in dup_kinds for k in
                               ("AuditRefresh", "AuditStats", "SessionsList",
                                "ApprovalsList"))
                       and any(k.startswith("Overview") for k in dup_kinds)
                       and s["auto_refresh"]["pending"] == [
                           "approvals_list", "audit_refresh", "audit_stats",
                           "sessions_list"],
                       {"requests": dup_reqs,
                        "pending": s["auto_refresh"]["pending"]})
            before_resp = d.state()
            new_row = json.loads(json.dumps(
                next(r for r in all_items if r["id"] == "req_resume_01")))
            new_row.update({"id": "req_resume_auto",
                            "mcp_request_id": "req_resume_auto",
                            "ts": 1797604340000})
            updated_rows = [new_row] + filtered_items
            stats_130 = make_stats(130)
            sessions_update = json.loads(json.dumps(sessions_doc))
            for sess in sessions_update["sessions"]:
                if sess["id"] == sid2:
                    sess["title"] = "自动刷新后的会话"
            approvals_update = json.loads(json.dumps(approvals_doc))
            extra_approval = json.loads(json.dumps(approvals_update["approvals"][0]))
            extra_approval.update({"id": "appr_auto_refresh",
                                   "status": "approved",
                                   "decided_at": "2026-12-18T14:33:00Z"})
            approvals_update["approvals"].append(extra_approval)
            respond_batch(d, poll_reqs, {
                "AuditRefresh": {"items": updated_rows,
                                 "total": len(updated_rows)},
                "AuditStats": stats_130,
                "SessionsList": sessions_update,
                "ApprovalsList": approvals_update,
            })
            s = d.state()
            approval_ids = [a.get("id") for a in s["sessions"]["approvals"]]
            self.check(prefix + ".background_success_updates_all_silently",
                       s["audit"]["page"]["total"] == len(updated_rows)
                       and any(r.get("id") == "req_resume_auto"
                               for r in s["audit"]["page"]["items"])
                       and s["audit"]["stats"]["total"] == 130
                       and "appr_auto_refresh" in approval_ids
                       and s["auto_refresh"]["pending"] == []
                       and s["notifications"] == before_resp["notifications"]
                       and s["last_action"] == before_resp["last_action"]
                       and s["model_meta"]["last_feedback_seq"]
                       == before_resp["model_meta"]["last_feedback_seq"]
                       and s["audit"].get("error") is None,
                       {"page_total": s["audit"]["page"]["total"],
                        "stats": s["audit"]["stats"],
                        "approvals": approval_ids,
                        "pending": s["auto_refresh"]["pending"],
                        "notifications_changed":
                            s["notifications"] != before_resp["notifications"]})
            self.check(prefix + ".background_refresh_keeps_expansion_session_filter_and_draft",
                       s["audit"].get("selected_id") == "req_resume_01"
                       and "req_resume_01:params" in
                       ((s.get("theme") or {}).get("audit_detail_expanded") or [])
                       and s["sessions"].get("selected_session_id") == sid2
                       and (s["sessions"].get("selected_session") or {}).get("title")
                       == "自动刷新后的会话"
                       and s["sessions"]["sessions"][1].get("title")
                       == "自动刷新后的会话"
                       and s["audit"]["filter"]["tool"] == "resume_request"
                       and s["audit"]["filter"]["key_id"] == ""
                       and s["audit"]["filter_form"]["key_id"] == "draft-key-7f",
                       {"selected": s["audit"].get("selected_id"),
                        "expanded": (s.get("theme") or {}).get(
                            "audit_detail_expanded"),
                        "selected_session": s["sessions"].get(
                            "selected_session_id"),
                        "session": s["sessions"].get("selected_session"),
                        "filter": s["audit"]["filter"],
                        "form": s["audit"]["filter_form"]})

            # Two consecutive AuditRefresh failures show a page hint, no toast.
            def fail_history_batch(attempt):
                for i in range(3):
                    p = d.poll()
                    self.check("%s.failure_%d_quiet_poll_%d"
                               % (prefix, attempt, i + 1),
                               p["requests"] == [] and p["planned"] == [], p)
                p = d.poll()
                reqs = p["requests"]
                self.check("%s.failure_%d_batch" % (prefix, attempt),
                           len(reqs) == 4 and d.state()["auto_refresh"]["pending"]
                           == ["approvals_list", "audit_refresh", "audit_stats",
                               "sessions_list"],
                           {"poll": p})
                pre = d.state()
                for req in reqs:
                    if req["kind"] == "AuditRefresh":
                        d.respond(req["seq"], error={
                            "code": "sidecar_unavailable",
                            "message": "ipc timeout"})
                    elif req["kind"] == "AuditStats":
                        d.respond(req["seq"], stats_130)
                    elif req["kind"] == "SessionsList":
                        d.respond(req["seq"], sessions_update)
                    else:
                        d.respond(req["seq"], approvals_update)
                return pre, d.state()

            pre1, after1 = fail_history_batch(1)
            failures1 = after1["auto_refresh"].get("failures") or {}
            self.check(prefix + ".first_failure_no_hint",
                       (failures1.get("history.records") or {}).get(
                           "consecutive_failures") == 1
                       and after1["auto_refresh"]["history_hint"] is None
                       and "history-auto-refresh-hint" not in controls(d)
                       and after1["audit"].get("error") is None
                       and after1["notifications"] == pre1["notifications"]
                       and after1["last_action"] == pre1["last_action"],
                       {"failures": failures1,
                        "hint": after1["auto_refresh"]["history_hint"],
                        "audit_error": after1["audit"].get("error")})
            pre2, after2 = fail_history_batch(2)
            hint2 = after2["auto_refresh"]["history_hint"] or ""
            self.check(prefix + ".second_failure_shows_page_hint_without_toast",
                       ((after2["auto_refresh"].get("failures") or {}).get(
                           "history.records") or {}).get("consecutive_failures") == 2
                       and "活动历史自动请求记录刷新连续失败 2 次" in hint2
                       and "ipc timeout" in hint2
                       and "history-auto-refresh-hint" in controls(d)
                       and after2["audit"].get("error") is None
                       and after2["notifications"] == pre2["notifications"]
                       and after2["last_action"] == pre2["last_action"]
                       and after2["model_meta"]["last_feedback_seq"]
                       == pre2["model_meta"]["last_feedback_seq"],
                       {"failures": after2["auto_refresh"].get("failures"),
                        "hint": hint2,
                        "controls": list(controls(d).keys()),
                        "audit_error": after2["audit"].get("error"),
                        "notifications_changed":
                            after2["notifications"] != pre2["notifications"]})
            for i in range(3):
                p = d.poll()
                self.check("%s.recovery_quiet_poll_%d" % (prefix, i + 1),
                           p["requests"] == [] and p["planned"] == [], p)
            p = d.poll()
            recovery_reqs = p["requests"]
            pre_ok = d.state()
            respond_batch(d, recovery_reqs, {
                "AuditRefresh": {"items": updated_rows,
                                 "total": len(updated_rows)},
                "AuditStats": stats_130,
                "SessionsList": sessions_update,
                "ApprovalsList": approvals_update,
            })
            s = d.state()
            self.check(prefix + ".success_clears_hint",
                       s["auto_refresh"]["history_hint"] is None
                       and "history-auto-refresh-hint" not in controls(d)
                       and s["auto_refresh"]["pending"] == []
                       and s["audit"].get("selected_id") == "req_resume_01"
                       and s["notifications"] == pre_ok["notifications"]
                       and s["last_action"] == pre_ok["last_action"],
                       {"hint": s["auto_refresh"]["history_hint"],
                        "failures": s["auto_refresh"].get("failures"),
                        "controls": list(controls(d).keys())})
            seq_leave = d.state()["model_meta"]["next_request_seq"]
            d.nav("keys")
            s = d.state()
            self.check(prefix + ".leaving_page_stops_polling",
                       s["workspace"] == "Keys"
                       and self.requests_after(s, seq_leave) == []
                       and s["auto_refresh"]["pending"] == []
                       and s["auto_refresh"]["history_hint"] is None,
                       {"workspace": s["workspace"],
                        "requests": self.requests_after(s, seq_leave),
                        "pending": s["auto_refresh"]["pending"]})
            for i in range(4):
                p = d.poll()
                self.check("%s.keys_poll_%d_no_history_refresh" % (prefix, i + 1),
                           p["requests"] == [] and p["planned"] == [], p)
        finally:
            d.quit()

        # ---- Screenshot history preview: available + missing originals ----
        prefix = "screenshot_history"
        png_b64 = ("iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAYAAAAf8/9hAAAAGUlEQVR4nGNQ"
                   "WFDxnxLMMGrAqAGjBgwXAwDE8jcfjRYaDgAAAABJRU5ErkJggg==")
        png = base64.b64decode(png_b64)
        d, _ = self.start_fixture(fx_path, "overview", "screenshot-history",
                                  width=1280, height=800)
        preview_paths = []
        try:
            d.theme("light")
            s0 = d.state()
            seq0 = s0["model_meta"]["next_request_seq"]
            d.nav("history")
            s = d.state()
            enter = self.requests_after(s, seq0)
            respond_batch(d, enter, {
                "AuditRefresh": {"items": all_items, "total": len(all_items)},
                "AuditStats": stats,
                "SessionsList": sessions_doc,
                "ApprovalsList": approvals_doc,
            })
            self.scroll_into_list_view(d, "audit-row-card-req_snapshot_01")
            result, _ = self.click_control(d, "audit-row-card-req_snapshot_01",
                                           1280, 800,
                                           prefix + ".select_existing_record")
            s = d.state()
            self.check(prefix + ".existing_screenshot_record_selected",
                       result is not None
                       and s["audit"].get("selected_id") == "req_snapshot_01",
                       {"result": result, "selected": s["audit"].get("selected_id")})
            self.scroll_into_list_view(d, "audit-load-shot")
            seq_shot = d.state()["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "audit-load-shot", 1280, 800,
                                           prefix + ".load_existing_screenshot")
            s = d.state()
            shot_reqs = self.requests_after(s, seq_shot)
            self.assert_request(prefix + ".available_screenshot_request",
                                shot_reqs[0] if shot_reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_demo_01"})
            if shot_reqs:
                d.respond(shot_reqs[0]["seq"], {
                    "id": "shot_demo_01", "mime": "image/png",
                    "size_bytes": len(png), "data_base64": png_b64,
                })
            s = d.state()
            preview = s["audit"].get("screenshot")
            if preview and preview.get("path"):
                preview_paths.append(Path(preview["path"]))
            exists_ok = bool(preview and preview.get("path")
                             and Path(preview["path"]).is_file()
                             and Path(preview["path"]).read_bytes() == png)
            self.check(prefix + ".available_preview_loads_from_existing_record",
                       isinstance(preview, dict)
                       and preview.get("id") == "shot_demo_01"
                       and preview.get("mime") == "image/png"
                       and preview.get("byte_len") == len(png)
                       and preview.get("size_bytes") == len(png)
                       and exists_ok
                       and s["audit"].get("screenshot_error") is None
                       and s["audit"].get("error") is None,
                       {"preview": preview, "exists_ok": exists_ok,
                        "screenshot_error": s["audit"].get("screenshot_error"),
                        "audit_error": s["audit"].get("error")})
            self.scroll_into_list_view(d, "audit-screenshot-preview")
            cb = controls(d)
            self.check(prefix + ".available_preview_rendered_inline",
                       "audit-screenshot-preview" in cb
                       and "audit-screenshot-error" not in cb,
                       {"preview": cb.get("audit-screenshot-preview"),
                        "error": cb.get("audit-screenshot-error")})
            shot = self.out / "screenshots" / "screenshot-history-available.png"
            shot.parent.mkdir(parents=True, exist_ok=True)
            d.shot(str(shot))
            self.artifacts.setdefault("screenshot_history_screenshots", []).append(shot.name)

            # Background page auto refresh must not reset the open preview.
            for i in range(3):
                p = d.poll()
                self.check("%s.quiet_poll_%d" % (prefix, i + 1),
                           p["requests"] == [] and p["planned"] == [], p)
            p = d.poll()
            refresh_reqs = p["requests"]
            before_refresh = d.state()
            respond_batch(d, refresh_reqs, {
                "AuditRefresh": {"items": all_items, "total": len(all_items)},
                "AuditStats": stats,
                "SessionsList": sessions_doc,
                "ApprovalsList": approvals_doc,
            })
            s = d.state()
            preview2 = s["audit"].get("screenshot")
            self.check(prefix + ".auto_refresh_preserves_open_preview",
                       preview2 == preview
                       and s["audit"].get("selected_id") == "req_snapshot_01"
                       and s["notifications"] == before_refresh["notifications"]
                       and s["last_action"] == before_refresh["last_action"]
                       and s["audit"].get("error") is None,
                       {"preview": preview2, "selected": s["audit"].get("selected_id"),
                        "notifications_changed":
                            s["notifications"] != before_refresh["notifications"]})
            cb = controls(d)
            self.check(prefix + ".auto_refresh_keeps_preview_control_visible",
                       "audit-screenshot-preview" in cb
                       and "audit-screenshot-error" not in cb,
                       {"preview": cb.get("audit-screenshot-preview"),
                        "error": cb.get("audit-screenshot-error")})

            # Reloading the already-opened preview after its original was
            # deleted clears that old preview and keeps only the inline error.
            self.scroll_into_list_view(d, "audit-load-shot")
            before_reload = d.state()
            seq_reload = before_reload["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "audit-load-shot", 1280, 800,
                                           prefix + ".reload_deleted_screenshot")
            s = d.state()
            reload_reqs = self.requests_after(s, seq_reload)
            self.assert_request(prefix + ".reload_deleted_request",
                                reload_reqs[0] if reload_reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_demo_01"})
            if reload_reqs:
                d.respond(reload_reqs[0]["seq"], error={
                    "code": "screenshot_not_found",
                    "message": "screenshot not found"})
            s = d.state()
            err = s["audit"].get("screenshot_error")
            notif_text = json.dumps(s["notifications"], ensure_ascii=False)
            self.check(prefix + ".reload_deleted_clears_old_preview_inline_only",
                       result is not None
                       and s["audit"].get("screenshot") is None
                       and isinstance(err, dict)
                       and err.get("id") == "shot_demo_01"
                       and "截图原图已不存在" in (err.get("message") or "")
                       and s["audit"].get("error") is None
                       and s.get("last_error") is None
                       and s["notifications"] == before_reload["notifications"]
                       and "screenshot_not_found" not in notif_text
                       and s.get("last_action") == before_reload["last_action"],
                       {"preview": s["audit"].get("screenshot"),
                        "screenshot_error": err,
                        "audit_error": s["audit"].get("error"),
                        "last_action": s.get("last_action"),
                        "last_error": s.get("last_error"),
                        "notifications_changed":
                            s["notifications"] != before_reload["notifications"]})
            self.scroll_into_list_view(d, "audit-screenshot-error")
            cb = controls(d)
            self.check(prefix + ".reload_deleted_error_inline_and_actions_preserved",
                       bool(cb.get("audit-screenshot-error"))
                       and "audit-screenshot-preview" not in cb
                       and bool(cb.get("audit-load-shot"))
                       and bool(cb.get("audit-row-card-req_snapshot_01")),
                       {"error": cb.get("audit-screenshot-error"),
                        "preview": cb.get("audit-screenshot-preview"),
                        "load_button": cb.get("audit-load-shot"),
                        "row": cb.get("audit-row-card-req_snapshot_01")})
            deleted_shot = self.out / "screenshots" / "screenshot-history-reload-deleted.png"
            deleted_shot.parent.mkdir(parents=True, exist_ok=True)
            d.shot(str(deleted_shot))
            self.artifacts.setdefault("screenshot_history_screenshots", []).append(
                deleted_shot.name)

            # Retry while the original is available again restores the preview
            # and clears the inline missing-original hint.
            self.scroll_into_list_view(d, "audit-load-shot")
            before_retry = d.state()
            seq_retry = before_retry["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "audit-load-shot", 1280, 800,
                                           prefix + ".retry_deleted_screenshot")
            s = d.state()
            retry_reqs = self.requests_after(s, seq_retry)
            self.assert_request(prefix + ".retry_deleted_request",
                                retry_reqs[0] if retry_reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_demo_01"})
            if retry_reqs:
                d.respond(retry_reqs[0]["seq"], {
                    "id": "shot_demo_01", "mime": "image/png",
                    "size_bytes": len(png), "data_base64": png_b64,
                })
            s = d.state()
            preview_retry = s["audit"].get("screenshot")
            if preview_retry and preview_retry.get("path"):
                preview_paths.append(Path(preview_retry["path"]))
            self.check(prefix + ".retry_restores_preview_and_clears_error",
                       result is not None
                       and isinstance(preview_retry, dict)
                       and preview_retry.get("id") == "shot_demo_01"
                       and s["audit"].get("screenshot_error") is None
                       and s["audit"].get("error") is None,
                       {"preview": preview_retry,
                        "screenshot_error": s["audit"].get("screenshot_error"),
                        "audit_error": s["audit"].get("error")})
            cb = controls(d)
            self.check(prefix + ".retry_restores_inline_preview_control",
                       "audit-screenshot-preview" in cb
                       and "audit-screenshot-error" not in cb,
                       {"preview": cb.get("audit-screenshot-preview"),
                        "error": cb.get("audit-screenshot-error")})

            # A late failure for another record must not clear the preview
            # opened for shot_demo_01: issue the missing request first, then a
            # newer request for the open record, resolve the newer one first,
            # and finally deliver the older screenshot_not_found late.
            self.scroll_into_list_view(d, "audit-row-card-req_screenshot_missing_01")
            result, _ = self.click_control(d, "audit-row-card-req_screenshot_missing_01",
                                           1280, 800,
                                           prefix + ".late_select_missing")
            s = d.state()
            self.scroll_into_list_view(d, "audit-load-shot")
            seq_late = d.state()["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "audit-load-shot", 1280, 800,
                                           prefix + ".late_issue_missing_request")
            s = d.state()
            late_reqs = self.requests_after(s, seq_late)
            self.assert_request(prefix + ".late_missing_request",
                                late_reqs[0] if late_reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_missing_01"})
            self.scroll_into_list_view(d, "audit-row-card-req_snapshot_01")
            result2, _ = self.click_control(d, "audit-row-card-req_snapshot_01",
                                            1280, 800,
                                            prefix + ".late_select_available")
            s = d.state()
            self.scroll_into_list_view(d, "audit-load-shot")
            seq_newer = d.state()["model_meta"]["next_request_seq"]
            result3, _ = self.click_control(d, "audit-load-shot", 1280, 800,
                                            prefix + ".late_issue_newer_request")
            s = d.state()
            newer_reqs = self.requests_after(s, seq_newer)
            self.assert_request(prefix + ".late_newer_request",
                                newer_reqs[0] if newer_reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_demo_01"})
            if newer_reqs:
                d.respond(newer_reqs[0]["seq"], {
                    "id": "shot_demo_01", "mime": "image/png",
                    "size_bytes": len(png), "data_base64": png_b64,
                })
            s = d.state()
            preview_late = s["audit"].get("screenshot")
            if preview_late and preview_late.get("path"):
                preview_paths.append(Path(preview_late["path"]))
            before_late_response = d.state()
            if late_reqs:
                d.respond(late_reqs[0]["seq"], error={
                    "code": "screenshot_not_found",
                    "message": "screenshot not found"})
            s = d.state()
            self.check(prefix + ".late_failure_keeps_other_opened_preview",
                       result is not None and result2 is not None and result3 is not None
                       and isinstance(preview_late, dict)
                       and preview_late.get("id") == "shot_demo_01"
                       and s["audit"].get("screenshot") == preview_late
                       and s["audit"].get("screenshot_error") is None
                       and s["audit"].get("error") is None
                       and s.get("last_error") is None
                       and s["notifications"] == before_late_response["notifications"]
                       and s.get("last_action") == before_late_response["last_action"],
                       {"preview_before": preview_late,
                        "preview_after": s["audit"].get("screenshot"),
                        "screenshot_error": s["audit"].get("screenshot_error"),
                        "audit_error": s["audit"].get("error"),
                        "notifications_changed":
                            s["notifications"] != before_late_response["notifications"]})

            # Missing original: explicit inline message in that record only,
            # other row controls remain and no global toast/banner appears.
            missing_id = "req_screenshot_missing_01"
            self.scroll_into_list_view(d, "audit-row-card-" + missing_id)
            result, _ = self.click_control(d, "audit-row-card-" + missing_id,
                                           1280, 800,
                                           prefix + ".select_missing_record")
            s = d.state()
            cb = controls(d)
            self.check(prefix + ".missing_record_selected_without_stale_preview",
                       result is not None
                       and s["audit"].get("selected_id") == missing_id
                       and "audit-screenshot-preview" not in cb
                       and "audit-screenshot-error" not in cb,
                       {"result": result, "selected": s["audit"].get("selected_id"),
                        "controls": list(cb.keys())})
            self.scroll_into_list_view(d, "audit-load-shot")
            before_missing = d.state()
            seq_missing = before_missing["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "audit-load-shot", 1280, 800,
                                           prefix + ".load_missing_screenshot")
            s = d.state()
            missing_reqs = self.requests_after(s, seq_missing)
            self.assert_request(prefix + ".missing_screenshot_request",
                                missing_reqs[0] if missing_reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_missing_01"})
            if missing_reqs:
                d.respond(missing_reqs[0]["seq"], error={
                    "code": "screenshot_not_found",
                    "message": "screenshot not found"})
            s = d.state()
            err = s["audit"].get("screenshot_error")
            notif_text = json.dumps(s["notifications"], ensure_ascii=False)
            self.check(prefix + ".missing_original_shows_inline_only",
                       isinstance(err, dict)
                       and err.get("id") == "shot_missing_01"
                       and "截图原图已不存在" in (err.get("message") or "")
                       and "请确认截图存储设置" in (err.get("message") or "")
                       and s["audit"].get("error") is None
                       and s.get("last_error") is None
                       and s["notifications"] == before_missing["notifications"]
                       and "screenshot_not_found" not in notif_text
                       and s.get("last_action") == before_missing["last_action"],
                       {"screenshot_error": err,
                        "audit_error": s["audit"].get("error"),
                        "last_action": s.get("last_action"),
                        "last_error": s.get("last_error"),
                        "notifications_changed":
                            s["notifications"] != before_missing["notifications"]})
            self.scroll_into_list_view(d, "audit-screenshot-error")
            cb = controls(d)
            row_card = cb.get("audit-row-card-" + missing_id)
            load_btn = cb.get("audit-load-shot")
            detail = cb.get("audit-detail-" + missing_id)
            self.check(prefix + ".missing_error_inline_and_row_actions_preserved",
                       bool(cb.get("audit-screenshot-error"))
                       and "audit-screenshot-preview" not in cb
                       and bool(row_card) and bool(load_btn) and bool(detail),
                       {"error": cb.get("audit-screenshot-error"),
                        "preview": cb.get("audit-screenshot-preview"),
                        "row_card": row_card, "load_button": load_btn,
                        "detail": detail})
            shot = self.out / "screenshots" / "screenshot-history-missing.png"
            shot.parent.mkdir(parents=True, exist_ok=True)
            d.shot(str(shot))
            self.artifacts.setdefault("screenshot_history_screenshots", []).append(shot.name)
            readonly = "audit-detail-text-%s-result" % missing_id
            self.scroll_into_list_view(d, readonly)
            result, _ = self.click_control(d, readonly, 1280, 800,
                                           prefix + ".click_readonly_detail_after_error")
            s = d.state()
            self.check(prefix + ".row_remains_interactive_after_missing_error",
                       result is not None
                       and s["audit"].get("selected_id") == missing_id
                       and s["audit"].get("screenshot_error", {}).get("id")
                       == "shot_missing_01",
                       {"result": result, "selected": s["audit"].get("selected_id"),
                        "screenshot_error": s["audit"].get("screenshot_error")})
        finally:
            d.quit()
            for path in preview_paths:
                try:
                    path.unlink()
                except OSError:
                    pass

        # ---- Session detail shares AuditState screenshot preview/error ----
        prefix = "screenshot_session"
        d, _ = self.start_fixture(fx_path, "session-detail", "screenshot-session",
                                  width=1280, height=800)
        sess_preview_paths = []
        try:
            d.theme("light")
            s = d.state()
            cb = controls(d)
            self.check(prefix + ".detail_starts_with_screenshot_record",
                       s.get("workspace") == "History"
                       and s["sessions"].get("detail_open") is True
                       and any(r.get("screenshot_id") == "shot_demo_01"
                               for r in (s["sessions"].get("audit_rows") or []))
                       and "session-load-shot" in cb
                       and "session-preview-card" in cb,
                       {"workspace": s.get("workspace"),
                        "detail_open": s["sessions"].get("detail_open"),
                        "audit_rows": [r.get("screenshot_id")
                                       for r in (s["sessions"].get("audit_rows") or [])],
                        "controls": sorted(cb.keys())})

            seq_shot = s["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-load-shot", 1280, 800,
                                           prefix + ".load_available_preview")
            s = d.state()
            reqs = self.requests_after(s, seq_shot)
            self.assert_request(prefix + ".available_request",
                                reqs[0] if reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_demo_01"})
            if reqs:
                d.respond(reqs[0]["seq"], {
                    "id": "shot_demo_01", "mime": "image/png",
                    "size_bytes": len(png), "data_base64": png_b64,
                })
            s = d.state()
            preview = s["audit"].get("screenshot")
            if preview and preview.get("path"):
                sess_preview_paths.append(Path(preview["path"]))
            cb = controls(d)
            self.check(prefix + ".available_preview_rendered_in_shared_state",
                       result is not None
                       and isinstance(preview, dict)
                       and preview.get("id") == "shot_demo_01"
                       and s["audit"].get("screenshot_error") is None
                       and "session-load-shot" not in cb
                       and "session-preview-card" in cb,
                       {"result": result, "preview": preview,
                        "controls": sorted(cb.keys())})

            # The original is deleted and the user reloads from the audit row:
            # the shared preview is cleared, only that record keeps the inline
            # error, and the session preview card falls back to its placeholder.
            self.scroll_into_list_view(d, "session-audit-shot", scroll_key="detail_scroll")
            before_reload = d.state()
            seq_reload = before_reload["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-audit-shot", 1280, 800,
                                           prefix + ".reload_deleted_preview")
            s = d.state()
            reqs = self.requests_after(s, seq_reload)
            self.assert_request(prefix + ".reload_deleted_request",
                                reqs[0] if reqs else None,
                                "screenshots.get", "Screenshot",
                                {"id": "shot_demo_01"})
            if reqs:
                d.respond(reqs[0]["seq"], error={
                    "code": "screenshot_not_found",
                    "message": "screenshot not found"})
            s = d.state()
            err = s["audit"].get("screenshot_error")
            notif_text = json.dumps(s["notifications"], ensure_ascii=False)
            self.check(prefix + ".deleted_reload_clears_shared_preview_inline_only",
                       result is not None
                       and s["audit"].get("screenshot") is None
                       and isinstance(err, dict)
                       and err.get("id") == "shot_demo_01"
                       and "截图原图已不存在" in (err.get("message") or "")
                       and s["audit"].get("error") is None
                       and s.get("last_error") is None
                       and s["notifications"] == before_reload["notifications"]
                       and "screenshot_not_found" not in notif_text
                       and s.get("last_action") == before_reload["last_action"],
                       {"preview": s["audit"].get("screenshot"),
                        "screenshot_error": err,
                        "audit_error": s["audit"].get("error"),
                        "last_action": s.get("last_action"),
                        "last_error": s.get("last_error"),
                        "notifications_changed":
                            s["notifications"] != before_reload["notifications"]})
            self.scroll_into_list_view(d, "session-audit-shot-error",
                                       scroll_key="detail_scroll")
            cb = controls(d)
            self.check(prefix + ".deleted_error_inline_and_preview_fallback",
                       bool(cb.get("session-audit-shot-error"))
                       and bool(cb.get("session-audit-shot"))
                       and "session-load-shot" in cb
                       and "session-preview-card" in cb,
                       {"error": cb.get("session-audit-shot-error"),
                        "row_button": cb.get("session-audit-shot"),
                        "preview_load_button": cb.get("session-load-shot"),
                        "preview_card": cb.get("session-preview-card")})
            self.check(prefix + ".deleted_keeps_shared_history_rows",
                       any(r.get("screenshot_id") == "shot_demo_01"
                           for r in (s["sessions"].get("audit_rows") or [])),
                       {"audit_rows": [r.get("screenshot_id")
                                       for r in (s["sessions"].get("audit_rows") or [])]})
            shot = self.out / "screenshots" / "screenshot-session-detail-missing.png"
            shot.parent.mkdir(parents=True, exist_ok=True)
            d.shot(str(shot))
            self.artifacts.setdefault("screenshot_history_screenshots", []).append(shot.name)
        finally:
            d.quit()
            for path in sess_preview_paths:
                try:
                    path.unlink()
                except OSError:
                    pass

    def run_notifications_bell_icon(self, fixture):
        """Shared header notification entry is a bell icon button reusing the
        existing 26x26 icon-button style, with a numeric unread badge, fixed
        「消息中心」 hint/aria label, drawer toggle, and narrow-width fit across
        workspaces."""
        for W, H in ((1280, 800), (800, 800), (720, 800)):
            prefix = "header_bell.%dx%d" % (W, H)
            d, _ = self.start_fixture(
                fixture, "overview", "header-bell-%dx%d" % (W, H), width=W, height=H)
            try:
                d.theme("light")
                st = d.state()
                self.check(prefix + ".no_unread_initially",
                           st["notifications"]["unread"] == 0, st["notifications"])
                layout = d.layout()
                cb = layout.get("control_bounds") or {}
                hints = (st.get("theme") or {}).get("icon_hints") or {}
                bell = cb.get("notifications-bell")
                hd = cb.get("drag-header")
                badge = cb.get("notifications-bell-badge")
                self.check(prefix + ".icon_button_bounds",
                           bool(bell) and 25.0 <= bell["w"] <= 27.0
                           and 25.0 <= bell["h"] <= 27.0
                           and bell["x0"] >= 208.0
                           and bell["x1"] <= W - 6.0 + 0.5
                           and bell["y0"] >= 2.0 and bell["y1"] <= 64.0,
                           {"bell": bell})
                self.check(prefix + ".hint_and_no_badge_without_unread",
                           hints.get("notifications-bell") == "消息中心"
                           and badge is None,
                           {"hint": hints.get("notifications-bell"), "badge": badge})
                self.check(prefix + ".drag_header_clear_of_bell",
                           bool(hd) and bool(bell)
                           and hd["x1"] <= bell["x0"] - 8.0 + 0.5,
                           {"drag_header": hd, "bell": bell})
                result, _ = self.click_header_control(
                    d, "notifications-bell", W, H, prefix + ".click_no_unread")
                st = d.state()
                self.check(prefix + ".opens_drawer_without_unread",
                           result is not None
                           and (st.get("theme") or {}).get("notifications_open") is True,
                           {"theme": st.get("theme"), "result": result})
                self.click_recorded(d, "notifications-close", prefix + ".close_no_unread")
                st = d.state()
                self.check(prefix + ".drawer_closes_again",
                           (st.get("theme") or {}).get("notifications_open") is False,
                           {"theme": st.get("theme")})

                for seq, status in ((1, "success"), (2, "error")):
                    d.push_event("audit.updated", seq, {
                        "id": "bell_req_%d" % seq, "tool": "browser.open",
                        "mcp_method": "tools/call", "result_status": status,
                    })
                st = d.state()
                layout = d.layout()
                cb = layout.get("control_bounds") or {}
                hints = (st.get("theme") or {}).get("icon_hints") or {}
                bell = cb.get("notifications-bell")
                badge = cb.get("notifications-bell-badge")
                self.check(prefix + ".unread_count_and_badge_visible",
                           st["notifications"]["unread"] == 2
                           and bool(bell) and bool(badge)
                           and 25.0 <= bell["w"] <= 27.0
                           and badge["w"] >= 13.0 and badge["h"] >= 13.0
                           and badge["x0"] >= bell["x0"] + bell["w"] / 2.0
                           and badge["y0"] <= bell["y0"] + bell["h"] / 2.0
                           and badge["x1"] <= W - 6.0 + 0.5 and badge["y0"] >= 2.0,
                           {"unread": st["notifications"]["unread"],
                            "bell": bell, "badge": badge})
                self.check(prefix + ".hint_stays_message_center_with_unread",
                           hints.get("notifications-bell") == "消息中心",
                           {"hint": hints.get("notifications-bell")})
                if W == 720:
                    shot = self.out / "screenshots" / "bell-720x800-unread.png"
                    shot.parent.mkdir(parents=True, exist_ok=True)
                    d.shot(str(shot))
                    self.artifacts.setdefault("bell_screenshots", []).append(shot.name)
                result, _ = self.click_header_control(
                    d, "notifications-bell", W, H, prefix + ".click_with_unread")
                st = d.state()
                self.check(prefix + ".opens_drawer_with_unread",
                           result is not None
                           and (st.get("theme") or {}).get("notifications_open") is True,
                           {"theme": st.get("theme")})
                self.click_recorded(
                    d, "notifications-mark-all-read", prefix + ".mark_all_read")
                st = d.state()
                self.check(prefix + ".unread_clears_to_zero",
                           st["notifications"]["unread"] == 0, st["notifications"])
                self.click_recorded(d, "notifications-close", prefix + ".close_after_read")
                layout = d.layout()
                cb = layout.get("control_bounds") or {}
                self.check(prefix + ".badge_disappears_when_all_read",
                           cb.get("notifications-bell-badge") is None,
                           {"badge": cb.get("notifications-bell-badge")})
                if W == 720:
                    for ws in ("keys", "settings", "tunnel", "history"):
                        d.nav(ws)
                        lays = d.layout()
                        cbw = lays.get("control_bounds") or {}
                        bw = cbw.get("notifications-bell")
                        hdw = cbw.get("drag-header")
                        stw = d.state()
                        hintw = (stw.get("theme") or {}).get("icon_hints") or {}
                        self.check(prefix + ".shared_header_" + ws,
                                   bool(bw) and 25.0 <= bw["w"] <= 27.0
                                   and 25.0 <= bw["h"] <= 27.0
                                   and bw["x0"] >= 208.0
                                   and bw["x1"] <= W - 6.0 + 0.5
                                   and bw["y0"] >= 2.0 and bw["y1"] <= 64.0
                                   and hintw.get("notifications-bell") == "消息中心"
                                   and (not hdw or hdw["x1"] <= bw["x0"] - 8.0 + 0.5),
                                   {"workspace": ws, "bell": bw,
                                    "drag_header": hdw,
                                    "hint": hintw.get("notifications-bell")})
            finally:
                d.quit()

    def finish(self):
        passed = sum(1 for c in self.checks if c["ok"] and not c.get("skipped"))
        skipped = sum(1 for c in self.checks if c.get("skipped"))
        failed = [c for c in self.checks if not c["ok"]]
        summary = {"total": len(self.checks), "passed": passed, "failed": len(failed), "skipped": skipped}
        doc = {"suite": "ui-theme-acceptance", "summary": summary, "checks": self.checks,
               "artifacts": self.artifacts, "finished_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
        results_path = self.out / "results.json"
        results_path.write_text(json.dumps(doc, ensure_ascii=False, indent=2))
        print("SUMMARY %d/%d passed, %d failed, %d skipped" %
              (passed, len(self.checks), len(failed), skipped), flush=True)
        print("results: %s" % results_path, flush=True)
        if self.args.keep:
            print("kept work dir: %s" % self.work, flush=True)
        else:
            shutil.rmtree(self.work, ignore_errors=True)
        return 0 if not failed else 1


def main():
    ap = argparse.ArgumentParser(description="Desktop theme acceptance (fixture screenshots + runtime switch).")
    ap.add_argument("--driver", default="desktop/target/debug/acceptance",
                    help="path to the acceptance driver built with --features acceptance")
    ap.add_argument("--fixture", default="desktop/testdata/ui_fixture.json")
    ap.add_argument("--stress-fixture", default="desktop/testdata/ui_fixture_stress.json")
    ap.add_argument("--out", default="build/ui-theme-acceptance")
    ap.add_argument("--egomcp", default="")
    ap.add_argument("--ego-browser", default="")
    ap.add_argument("--screenshots-only", action="store_true")
    ap.add_argument("--skip-screenshots", action="store_true")
    ap.add_argument("--skip-controls", action="store_true")
    ap.add_argument("--skip-events", action="store_true")
    ap.add_argument("--skip-persistence", action="store_true")
    ap.add_argument("--skip-stress", action="store_true")
    ap.add_argument("--expect-build-version", default=os.environ.get("EGOMCP_EXPECT_BUILD_VERSION", ""),
                    help="assert desktop build_info/UI version injected from the release tag")
    ap.add_argument("--keep", action="store_true")
    args = ap.parse_args()
    driver = Path(args.driver)
    if not driver.is_file():
        print("ui-theme-acceptance: driver not found: %s\nbuild it with:\n  cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance" % driver, file=sys.stderr)
        return 2
    fixture = Path(args.fixture).resolve()
    if not fixture.is_file():
        print("ui-theme-acceptance: fixture not found: %s" % fixture, file=sys.stderr)
        return 2
    runner = Runner(args)
    try:
        if not args.skip_screenshots:
            runner.run_screenshots(fixture)
        if not args.screenshots_only:
            if not args.skip_controls:
                runner.run_switch_controls(fixture)
            if not args.skip_events:
                runner.run_remote_cancel_events(fixture)
            if not args.skip_persistence:
                runner.run_persistence(fixture)
            runner.run_ime_text_input(fixture)
            runner.run_ime_caret_paint_regressions(fixture)
            runner.run_ime_click_cancel_after_scroll_regressions(fixture)
            runner.run_ime_long_text_regressions(fixture)
            runner.run_ime_blur_refocus_regressions(fixture)
            runner.run_ime_composition_cancel_regressions(fixture)
            runner.run_ppy51_blink(fixture)
            runner.run_ppy51_drag_selection(fixture)
            runner.run_ppy51_double_click(fixture)
            runner.run_ppy51_segment_keys(fixture)
            runner.run_ppy51_custom_host(fixture)
            runner.run_ppy61_frp_config_tab_order(fixture)
            if not args.skip_stress:
                stress = Path(args.stress_fixture).resolve()
                if stress.is_file():
                    runner.run_stress_matrix(stress)
                else:
                    runner.check("stress.fixture_exists", False, {"path": str(stress)})
            stress = Path(args.stress_fixture).resolve()
            runner.run_ppy44_features(fixture)
            runner.run_notification_layout_regression(fixture)
            runner.run_auto_refresh_and_screenshot(fixture)
            runner.run_history_title_states(fixture)
            runner.run_notifications_bell_icon(fixture)
            runner.run_audit_filter_toolbar(fixture)
            runner.run_row_and_detail_redesign(fixture)
            if stress.is_file():
                runner.run_responsive_layouts(fixture, stress)
                runner.run_overview_responsive_layouts(fixture, stress)
            else:
                runner.check("responsive.fixture_exists", False, {"path": str(stress)})
            runner.run_ppy53_settings_controls(fixture)
            runner.run_ppy53_ipv6_900_acceptance(fixture)
            runner.run_ppy53_port_width_acceptance(fixture)
            runner.run_overview_icon_actions(fixture)
            runner.run_overview_service_cards(fixture)
            runner.run_overview_panel_layout(fixture)
            if stress.is_file():
                runner.run_settings_layout(fixture, stress)
            runner.run_runtime_phase()
    except Exception as e:
        runner.check("suite.completed_without_exception", False, {"exception": repr(e)})
        import traceback
        traceback.print_exc()
    return runner.finish()


if __name__ == "__main__":
    sys.exit(main())
