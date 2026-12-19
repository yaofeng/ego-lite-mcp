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
        "approval_primary": 0xb45309, "success": 0x067a56,
        "overlay_rgb": 0x121c2d, "overlay_alpha": 0.42,
    },
    "dark": {
        "bg": 0x0b1220, "surface": 0x111b2d, "surface_alt": 0x16243a, "sidebar": 0x0e1727,
        "border": 0x243349, "text": 0xe8eff8, "accent": 0x60a5fa, "accent_soft": 0x172e4e,
        "warning": 0xf8bd62, "warning_soft": 0x352a1b, "approval_bg": 0x2d251b,
        "approval_primary": 0xd88a2d, "success": 0x3ddc97,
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
    def __init__(self, binary, fixture=None, screen=None, env_extra=None, log_path=None):
        env = os.environ.copy()
        env.setdefault("TMPDIR", tempfile.gettempdir())
        if env_extra:
            env.update(env_extra)
        args = [str(binary)]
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

    def start_fixture(self, fixture, screen, tag, reuse_dir=None):
        env = self.fresh_env(tag, reuse_dir=reuse_dir)
        log = self.out / "logs" / (tag + ".stderr.log")
        log.parent.mkdir(parents=True, exist_ok=True)
        return Driver(self.args.driver, fixture=str(fixture), screen=screen, env_extra=env, log_path=str(log)), env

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
            self.check("runtime.workspace_preserved", s1["workspace"] == ws0 and s2["workspace"] == ws0,
                       {"workspace": ws0})
            self.check("runtime.theme_switch_no_extra_ipc",
                       s2["model_meta"]["next_request_seq"] == seq0,
                       {"seq_before": seq0, "seq_after": s2["model_meta"]["next_request_seq"]})
            d.simulate("dark")
            s3 = d.state()
            self.check("runtime.simulated_appearance_updates_theme",
                       (s3.get("theme") or {}).get("mode") == "dark", s3.get("theme"))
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
    ap.add_argument("--out", default="build/ui-theme-acceptance")
    ap.add_argument("--egomcp", default="")
    ap.add_argument("--ego-browser", default="")
    ap.add_argument("--screenshots-only", action="store_true")
    ap.add_argument("--skip-screenshots", action="store_true")
    ap.add_argument("--skip-controls", action="store_true")
    ap.add_argument("--skip-events", action="store_true")
    ap.add_argument("--skip-persistence", action="store_true")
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
            runner.run_runtime_phase()
    except Exception as e:
        runner.check("suite.completed_without_exception", False, {"exception": repr(e)})
        import traceback
        traceback.print_exc()
    return runner.finish()


if __name__ == "__main__":
    sys.exit(main())
