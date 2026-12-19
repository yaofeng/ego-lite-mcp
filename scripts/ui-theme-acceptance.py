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


def close_rgb(a, b, tol=5):
    return abs(a[0] - b[0]) <= tol and abs(a[1] - b[1]) <= tol and abs(a[2] - b[2]) <= tol


def blend(src, overlay_rgb, alpha):
    ov = rgb_tuple(overlay_rgb)
    return tuple(round(src[i] * (1.0 - alpha) + ov[i] * alpha) for i in range(3))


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

    def scroll(self, x, y, dy):
        return self.cmd("scroll %.1f %.1f %.1f" % (x, y, dy))

    def layout(self):
        return self.cmd("layout")

    def respond(self, seq, value):
        payload = {"seq": seq, "value": value}
        return self.cmd("respond " + json.dumps(payload, ensure_ascii=False))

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

    def click_control(self, d, control, width, height, check_name):
        """Click the center of GPUI's reported painted control bounds."""
        layout = d.layout()
        bounds = (layout.get("control_bounds") or {}).get(control)
        visible = bool(bounds and bounds["x0"] >= 208 and bounds["x1"] <= width - 6
                       and bounds["y0"] >= 66 and bounds["y1"] <= height - 6
                       and bounds["w"] > 0 and bounds["h"] > 0)
        self.check(check_name + ".actual_bounds_visible", visible,
                   {"control": control, "bounds": bounds})
        if not visible:
            return None, bounds
        result = d.click((bounds["x0"] + bounds["x1"]) / 2.0,
                         (bounds["y0"] + bounds["y1"]) / 2.0)
        return result, bounds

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

            if not shutil.which("sips"):
                self.skip("history_navigation.%dx%d.requires_macos_driver" % (W, H),
                          "macOS offscreen driver and sips are required")
                continue
            for mode in ("light", "dark"):
                self.run_history_navigation(fixture_path, W, H, mode)

    def run_stress_clicks(self, d, st0, screen, mode, W, H, sc, fixture, operation=None):
        tok = THEME[mode]
        seq = st0["model_meta"]["next_request_seq"]
        if screen == "overview":
            result, _ = self.click_control(d, "ov-pause", W, H,
                                          "stress.%dx%d.overview.%s.pause" % (W, H, mode))
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            self.check("stress.%dx%d.overview.%s.pause_button_visible_and_clickable" % (W, H, mode),
                       result is not None and request.get("kind") == "Pause"
                       and request.get("params", {}).get("paused") is True,
                       {"requests": requests})
            if request:
                status = dict(fixture["status"])
                status["paused"] = True
                d.respond(request["seq"], status)
                applied = d.state()
                self.check("stress.%dx%d.overview.%s.pause_result_applied" % (W, H, mode),
                           ((applied.get("overview") or {}).get("status") or {}).get("paused") is True,
                           {"status": (applied.get("overview") or {}).get("status")})
        elif screen == "keys" and operation == "revoke":
            danger = [c for c in logical_components(sc, tok["danger"], tol=18)
                      if c["w"] >= 40 and c["h"] >= 14 and c["x0"] >= 208
                      and c["x1"] <= W - 6 and c["y0"] >= 70 and c["y1"] <= H - 6]
            self.check("stress.%dx%d.keys.%s.revoke_button_visible" % (W, H, mode), bool(danger),
                       {"components": danger[:3]})
            selected_id = st0["keys"]["selected_id"]
            result, _ = self.click_control(d, "key-revoke", W, H,
                                          "stress.%dx%d.keys.%s.revoke" % (W, H, mode))
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            self.check("stress.%dx%d.keys.%s.revoke_button_clickable" % (W, H, mode),
                       result is not None and request.get("kind") == "KeyRevoke"
                       and request.get("params", {}).get("id") == selected_id,
                       {"selected_id": selected_id, "requests": requests})
            if request:
                key = json.loads(json.dumps(next(k for k in st0["keys"]["keys"]
                                                if k["id"] == selected_id)))
                key["revoked"] = True
                d.respond(request["seq"], {"key": key})
                applied = d.state()
                actual = next((k for k in applied["keys"]["keys"] if k["id"] == selected_id), {})
                self.check("stress.%dx%d.keys.%s.revoke_result_applied" % (W, H, mode),
                           actual.get("revoked") is True
                           and (applied["keys"].get("last_result") or "").startswith("已撤销 Key"),
                           {"key": actual, "last_result": applied["keys"].get("last_result")})
        elif screen == "keys" and operation == "save":
            self.check("stress.%dx%d.keys.%s.save_case_is_isolated" % (W, H, mode),
                       st0["keys"].get("error") is None and st0.get("last_action") is None,
                       {"keys_error": st0["keys"].get("error"), "last_action": st0.get("last_action")})
            prim = [c for c in logical_components(sc, tok["primary"], tol=18)
                    if c["w"] >= 40 and c["h"] >= 14 and c["x0"] >= 208
                    and c["x1"] <= W - 6 and c["y0"] >= 80 and c["y1"] <= H - 6]
            self.check("stress.%dx%d.keys.%s.save_button_visible" % (W, H, mode), bool(prim),
                       {"components": prim[:4]})
            selected_id = st0["keys"]["selected_id"]
            result, _ = self.click_control(d, "key-save-edit", W, H,
                                          "stress.%dx%d.keys.%s.save" % (W, H, mode))
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            self.check("stress.%dx%d.keys.%s.save_button_clickable" % (W, H, mode),
                       result is not None and request.get("kind") == "KeyUpdate"
                       and request.get("params", {}).get("id") == selected_id,
                       {"selected_id": selected_id, "requests": requests})
            if request:
                key = json.loads(json.dumps(next(k for k in st0["keys"]["keys"]
                                                if k["id"] == selected_id)))
                key["allowed_domains"] = list(request["params"]["allowed_domains"]) + [
                    "acceptance-saved.example.test"]
                d.respond(request["seq"], {"key": key})
                applied = d.state()
                actual = next((k for k in applied["keys"]["keys"] if k["id"] == selected_id), {})
                self.check("stress.%dx%d.keys.%s.save_result_applied" % (W, H, mode),
                           "acceptance-saved.example.test" in actual.get("allowed_domains", [])
                           and (applied["keys"].get("last_result") or "").startswith("已更新 Key"),
                           {"allowed_domains": actual.get("allowed_domains"),
                            "last_result": applied["keys"].get("last_result")})
        elif screen == "settings":
            result, _ = self.click_control(d, "settings-copy-url", W, H,
                                          "stress.%dx%d.settings.%s.copy" % (W, H, mode))
            st = d.state()
            note = st.get("clipboard_notice") or ""
            self.check("stress.%dx%d.settings.%s.copy_button_copies_full_url" % (W, H, mode),
                       result is not None and fixture["settings"]["url"] in note
                       and st["model_meta"]["next_request_seq"] == seq,
                       {"clipboard_notice": note, "seq_before": seq,
                        "seq_after": st["model_meta"]["next_request_seq"]})
        elif screen == "session-detail":
            # The whole long title must truncate without pushing the status
            # pill or the refresh button out of the window.
            pill_px = sc["bmp"].count_in_region(
                tok["warning_soft"],
                int(208 / sc["scale_x"]), int(76 / sc["scale_y"]),
                int((W - 22) / sc["scale_x"]), int(176 / sc["scale_y"]), tol=8)
            self.check("stress.%dx%d.session-detail.%s.status_pill_visible" % (W, H, mode),
                       pill_px >= 20, {"warning_soft_pixels": pill_px})
            result, _ = self.click_control(d, "session-refresh", W, H,
                                          "stress.%dx%d.session-detail.%s.refresh" % (W, H, mode))
            st = d.state()
            requests = self.requests_after(st, seq)
            kinds = [request.get("kind") for request in requests]
            # Refresh sends sessions.get + audit.session (two sequenced specs).
            self.check("stress.%dx%d.session-detail.%s.refresh_button_visible_and_clickable" % (W, H, mode),
                       result is not None and len(requests) == 2
                       and kinds == ["SessionDetail", "SessionAudit"],
                       {"requests": requests})
            if len(requests) == 2:
                selected_id = st0["sessions"]["selected_session_id"]
                session = next(s for s in fixture["sessions"]["sessions"] if s["id"] == selected_id)
                d.respond(requests[0]["seq"], {"session": session})
                d.respond(requests[1]["seq"], {"items": fixture["audit_page"]["items"],
                                                "total": fixture["audit_page"]["total"]})
                applied = d.state()
                self.check("stress.%dx%d.session-detail.%s.refresh_results_applied" % (W, H, mode),
                           applied["sessions"].get("detail_open") is True
                           and applied["sessions"].get("selected_session_id") == selected_id
                           and bool(applied["sessions"].get("audit_rows")),
                           {"detail_open": applied["sessions"].get("detail_open"),
                            "audit_rows": len(applied["sessions"].get("audit_rows") or [])})
        elif screen == "approval-dialog":
            approve = [c for c in logical_components(sc, tok["approval_primary"], tol=18)
                       if c["w"] >= 50 and c["h"] >= 16 and c["x0"] >= 208
                       and c["x1"] <= W - 6 and c["y0"] >= H / 3.0 and c["y1"] <= H - 6]
            self.check("stress.%dx%d.approval-dialog.%s.approve_button_visible" % (W, H, mode),
                       bool(approve), {"components": approve[:3]})
            result, _ = self.click_control(d, "approval-approve", W, H,
                                          "stress.%dx%d.approval-dialog.%s.approve" % (W, H, mode))
            st = d.state()
            requests = self.requests_after(st, seq)
            request = requests[0] if len(requests) == 1 else {}
            self.check("stress.%dx%d.approval-dialog.%s.approve_button_clickable" % (W, H, mode),
                       result is not None and request.get("kind") == "ApprovalDecide"
                       and request.get("params", {}).get("decision") == "approve",
                       {"requests": requests})
            if request:
                approval_id = request["params"]["id"]
                approval = json.loads(json.dumps(next(a for a in st0["sessions"]["approvals"]
                                                    if a["id"] == approval_id)))
                approval["status"] = "approved"
                session = next(s for s in fixture["sessions"]["sessions"]
                               if s["id"] == approval["session_id"])
                session = json.loads(json.dumps(session))
                session["state"] = "active"
                session["fresh_read_required"] = True
                d.respond(request["seq"], {"approval": approval, "session": session})
                applied = d.state()
                self.check("stress.%dx%d.approval-dialog.%s.approve_result_applied" % (W, H, mode),
                           applied["sessions"].get("dialog") is None
                           and "已授权恢复" in (applied["sessions"].get("last_result") or ""),
                           {"dialog": applied["sessions"].get("dialog"),
                            "last_result": applied["sessions"].get("last_result")})

    def run_history_navigation(self, fixture_path, W, H, mode):
        """Scroll the real History workspace, open a session and refresh it."""
        fixture = json.loads(Path(fixture_path).read_text(encoding="utf-8"))
        session = fixture["sessions"]["sessions"][-1]
        control = "session-select-" + session["id"]
        prefix = "history_navigation.%dx%d.%s" % (W, H, mode)
        d, _ = self.start_fixture(fixture_path, "history", "history-nav-%dx%d-%s" % (W, H, mode),
                                  width=W, height=H)
        try:
            d.theme(mode)
            initial = d.state()
            self.check(prefix + ".starts_in_history",
                       initial.get("workspace") == "History"
                       and initial["sessions"].get("detail_open") is False,
                       {"workspace": initial.get("workspace"), "sessions": initial["sessions"]})
            seq0 = initial["model_meta"]["next_request_seq"]
            movements = []
            bounds = None
            before = d.layout()["scroll"]
            d.scroll(W - 80, H - 80, -min(320, before["max_y"]))
            after = d.layout()["scroll"]
            movements.append({"before": before, "after": after})
            for _ in range(16):
                layout = d.layout()
                bounds = (layout.get("control_bounds") or {}).get(control)
                if bounds and bounds["y0"] >= 66 and bounds["y1"] <= H - 6:
                    break
                before = layout["scroll"]
                if before["y"] <= -before["max_y"]:
                    break
                d.scroll(W - 80, H - 80, -320)
                after = d.layout()["scroll"]
                movements.append({"before": before, "after": after})
                if after["y"] >= before["y"]:
                    break
            self.check(prefix + ".wheel_scrolls_workspace",
                       bool(movements) and movements[-1]["after"]["y"] < 0
                       and all(m["after"]["y"] <= m["before"]["y"] for m in movements),
                       {"movements": movements[-4:]})
            result, _ = self.click_control(d, control, W, H, prefix + ".open_detail")
            opened = d.state()
            open_requests = self.requests_after(opened, seq0)
            self.check(prefix + ".session_detail_opened",
                       result is not None and opened["sessions"].get("detail_open") is True
                       and opened["sessions"].get("selected_session_id") == session["id"]
                       and [r.get("kind") for r in open_requests] == ["SessionDetail", "SessionAudit"],
                       {"selected": opened["sessions"].get("selected_session_id"),
                        "requests": open_requests})
            if len(open_requests) == 2:
                d.respond(open_requests[0]["seq"], {"session": session})
                d.respond(open_requests[1]["seq"], {"items": fixture["audit_page"]["items"],
                                                "total": fixture["audit_page"]["total"]})
            seq1 = d.state()["model_meta"]["next_request_seq"]
            result, _ = self.click_control(d, "session-refresh", W, H, prefix + ".refresh_detail")
            refreshed = d.state()
            refresh_requests = self.requests_after(refreshed, seq1)
            self.check(prefix + ".refresh_sent_two_requests",
                       result is not None
                       and [r.get("kind") for r in refresh_requests] == ["SessionDetail", "SessionAudit"],
                       {"requests": refresh_requests})
            if len(refresh_requests) == 2:
                d.respond(refresh_requests[0]["seq"], {"session": session})
                d.respond(refresh_requests[1]["seq"], {"items": fixture["audit_page"]["items"],
                                                "total": fixture["audit_page"]["total"]})
            applied = d.state()
            self.check(prefix + ".refresh_keeps_detail_and_loads_audit",
                       applied["sessions"].get("detail_open") is True
                       and applied["sessions"].get("selected_session_id") == session["id"]
                       and bool(applied["sessions"].get("audit_rows"))
                       and "审计记录" in (applied["sessions"].get("last_result") or ""),
                       {"detail_open": applied["sessions"].get("detail_open"),
                        "audit_rows": len(applied["sessions"].get("audit_rows") or []),
                        "last_result": applied["sessions"].get("last_result")})
            path = self.out / "screenshots" / "history" / ("%dx%d-%s-detail-refreshed.png" % (W, H, mode))
            path.parent.mkdir(parents=True, exist_ok=True)
            shot = d.shot(str(path))
            self.check(prefix + ".screenshot_dims", shot.get("dims") == [W * 2, H * 2], shot)
            self.check_theme_pixels(prefix + ".theme_redrawn", path, mode, W)
            self.artifacts.setdefault("history_navigation_screenshots", []).append(path.name)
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
            base_fp = strip_state(s0)
            seq0 = s0["model_meta"]["next_request_seq"]
            for cmd_name, fn, expect_mode in [
                ("theme_light", lambda: d.theme("light"), "light"),
                ("theme_dark", lambda: d.theme("dark"), "dark"),
                ("theme_system", lambda: d.theme("system"), "light"),
                ("simulate_dark", lambda: d.simulate("dark"), "dark"),
                ("simulate_light", lambda: d.simulate("light"), "light"),
            ]:
                fn()
                st = d.state()
                self.check(f"switch.{cmd_name}.mode", (st.get("theme") or {}).get("mode") == expect_mode,
                           st.get("theme"))
                diff = json_diff(base_fp, strip_state(st))
                self.check(f"switch.{cmd_name}.preserves_model_drafts_focus_dialog", not diff,
                           {"diff": diff[:8]})
                self.check(f"switch.{cmd_name}.no_extra_ipc", st["model_meta"]["next_request_seq"] == seq0,
                           {"seq_before": seq0, "seq_after": st["model_meta"]["next_request_seq"]})
            # Forced preference ignores system appearance; back to system follows it.
            d.theme("dark")
            d.simulate("light")
            st = d.state()
            self.check("switch.forced_dark_ignores_system_light", (st.get("theme") or {}).get("mode") == "dark",
                       st.get("theme"))
            d.theme("system")
            st = d.state()
            self.check("switch.system_follows_current_appearance", (st.get("theme") or {}).get("mode") == "light",
                       st.get("theme"))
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
            seq0 = s0["model_meta"]["next_request_seq"]
            ws0 = s0["workspace"]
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
            notifications_before = (s2.get("theme") or {}).get("appearance_notifications", 0)
            d.simulate("dark")
            s3 = d.state()
            self.check("runtime.forced_light_ignores_simulated_dark",
                       (s3.get("theme") or {}).get("mode") == "light"
                       and (s3.get("theme") or {}).get("system_mode") == "dark",
                       s3.get("theme"))
            self.check("runtime.simulated_dark_runs_platform_observer",
                       (s3.get("theme") or {}).get("appearance_notifications", 0) > notifications_before,
                       {"before": notifications_before, "after": s3.get("theme")})
            forced_light_path = runtime_shots / "forced-light-after-dark.png"
            d.shot(str(forced_light_path))
            self.check_theme_pixels("runtime.forced_light_redrawn_after_dark", forced_light_path, "light")
            d.theme("system")
            s4 = d.state()
            self.check("runtime.system_preference_follows_simulated_dark",
                       (s4.get("theme") or {}).get("mode") == "dark", s4.get("theme"))
            dark_path = runtime_shots / "system-dark.png"
            d.shot(str(dark_path))
            self.check_theme_pixels("runtime.system_dark_redrawn", dark_path, "dark")
            d.simulate("light")
            s5 = d.state()
            self.check("runtime.system_preference_follows_simulated_light",
                       (s5.get("theme") or {}).get("mode") == "light", s5.get("theme"))
            system_light_path = runtime_shots / "system-light.png"
            d.shot(str(system_light_path))
            self.check_theme_pixels("runtime.system_light_redrawn", system_light_path, "light")
            self.artifacts["runtime_screenshots"] = [
                light_path.name, forced_light_path.name, dark_path.name, system_light_path.name]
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
            if not args.skip_stress:
                stress = Path(args.stress_fixture).resolve()
                if stress.is_file():
                    runner.run_stress_matrix(stress)
                else:
                    runner.check("stress.fixture_exists", False, {"path": str(stress)})
            runner.run_runtime_phase()
    except Exception as e:
        runner.check("suite.completed_without_exception", False, {"exception": repr(e)})
        import traceback
        traceback.print_exc()
    return runner.finish()


if __name__ == "__main__":
    sys.exit(main())
