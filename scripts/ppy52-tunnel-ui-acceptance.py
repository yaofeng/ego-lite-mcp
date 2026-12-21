#!/usr/bin/env python3
"""PPY-52 Tunnel workspace acceptance: title-bar actions, underline tabs,
collapsed history entries, history-only state, refresh re-online, and the
narrow-width header wrapping.

Build the driver first:

    cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance

Then run:

    python3 scripts/ppy52-tunnel-ui-acceptance.py \
      --driver desktop/target/debug/acceptance \
      --fixture desktop/testdata/ui_fixture_frp_history.json \
      --out build/ppy52-tunnel-acceptance

To compare panel/tab/table geometry against the pre-change baseline b59b893:

    python3 scripts/ppy52-tunnel-ui-acceptance.py \
      --baseline-driver <path-to-b59b893-acceptance> \
      --out build/ppy52-tunnel-ui-acceptance
"""
import argparse
import copy
import importlib.util
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
ROOT = SCRIPT_DIR.parent

spec = importlib.util.spec_from_file_location(
    "ui_theme_acceptance", SCRIPT_DIR / "ui-theme-acceptance.py"
)
uite = importlib.util.module_from_spec(spec)
spec.loader.exec_module(uite)


class Suite:
    def __init__(self, args):
        self.args = args
        self.driver = Path(args.driver).resolve()
        self.fixture = Path(args.fixture).resolve()
        self.out = Path(args.out).resolve()
        self.shots = self.out / "screenshots"
        self.logs = self.out / "logs"
        self.shots.mkdir(parents=True, exist_ok=True)
        self.logs.mkdir(parents=True, exist_ok=True)
        self.tmp_dirs = []
        self.checks = []
        self.measurements = {}
        self.fx = json.loads(self.fixture.read_text(encoding="utf-8"))
        self.frp_fixture = self.fx["frp"]
        self.event_seq = 7000

    def check(self, name, ok, detail=None):
        ok = bool(ok)
        self.checks.append({"name": name, "ok": ok, "detail": detail})
        print(
            ("PASS " if ok else "FAIL ") + name
            + ((" :: " + json.dumps(detail, ensure_ascii=False)[:300])
               if detail is not None and not ok else ""),
            flush=True,
        )
        return ok

    def start(self, tag, width=1280, height=800, screen="overview", driver=None, frp=None):
        tmp = tempfile.mkdtemp(prefix="ppy52-" + tag + "-")
        self.tmp_dirs.append(tmp)
        data = os.path.join(tmp, "data")
        os.makedirs(data, exist_ok=True)
        env = {
            "EGOMCP_DATA_DIR": data,
            "TMPDIR": tmp,
            "EGOMCP_DESKTOP_LOCK": os.path.join(tmp, "desktop.lock"),
        }
        fixture = self.fixture
        if frp is not None:
            fx = copy.deepcopy(self.fx)
            fx["frp"] = frp
            fixture = Path(tmp) / "fixture.json"
            fixture.write_text(json.dumps(fx, ensure_ascii=False), encoding="utf-8")
        return uite.Driver(
            driver or self.driver,
            fixture=str(fixture),
            screen=screen,
            env_extra=env,
            log_path=str(self.logs / (tag + ".stderr.log")),
            width=width,
            height=height,
        )

    @staticmethod
    def rect(cb, key):
        b = cb.get(key)
        if not b:
            raise AssertionError("missing control bounds: " + key)
        return b

    def check_columns_aligned(self, name, cb, header_prefix, row_prefix, columns=6, tol=0.6):
        header = [self.rect(cb, "%s-col-%d" % (header_prefix, i)) for i in range(columns)]
        row = [self.rect(cb, "%s-col-%d" % (row_prefix, i)) for i in range(columns)]
        ok = all(
            abs(h["x0"] - r["x0"]) <= tol and abs(h["x1"] - r["x1"]) <= tol
            for h, r in zip(header, row)
        )
        self.check(
            name,
            ok,
            {
                "header": [[round(b["x0"], 2), round(b["x1"], 2)] for b in header],
                "row": [[round(b["x0"], 2), round(b["x1"], 2)] for b in row],
            },
        )

    def click_ctrl(self, d, key):
        cb = d.layout()["control_bounds"]
        b = self.rect(cb, key)
        d.click((b["x0"] + b["x1"]) / 2, (b["y0"] + b["y1"]) / 2)

    def enter_tunnel(self, d, frp=None):
        """Navigate to Tunnel and settle the page-entry background refresh
        issued by main's auto-refresh, so later event refreshes are not
        deduplicated against a never-answered fixture request."""
        d.nav("tunnel")
        st = d.state()
        pending = ((st.get("auto_refresh") or {}).get("pending") or [])
        if "frp_get" in pending:
            reqs = [
                r for r in st["model_meta"]["requests"] if r["kind"] == "FrpGet"
            ]
            if reqs:
                d.respond(
                    reqs[-1]["seq"],
                    self.clean_frp(self.frp_fixture if frp is None else frp),
                )

    def measure_tunnel_layout(self, driver, width, height, tag, shot_name=None):
        """Measure status panel, tab bar, and services card geometry from the
        standard Tunnel layout: content gap 14px, body padding 22px top, card
        border 1px + padding 16px, and the tab wrapper height."""
        d = self.start(tag, width=width, height=height, driver=driver)
        try:
            d.theme("light")
            self.enter_tunnel(d)
            layout = d.layout()
            cb = layout["control_bounds"]
            scroll = layout["scroll"]
            keys = (
                "frp-metric-online-clients",
                "frp-metric-registered-proxies",
                "frp-metric-offline-proxies",
            )
            metrics = [self.rect(cb, key) for key in keys]
            tab = self.rect(cb, "frp-tab-services")
            header_height = scroll["top"]
            panel_top = header_height + 22.0
            panel_bottom = tab["y0"] - 14.0
            services_card = cb.get("frp-services-card")
            table_top = (
                services_card["y0"]
                if services_card is not None
                else tab["y1"] + 14.0
            )
            measured = {
                "width": width,
                "height": height,
                "header_height": header_height,
                "panel_top": panel_top,
                "panel_height": round(panel_bottom - panel_top, 2),
                "panel_bottom": panel_bottom,
                "tab_top": tab["y0"],
                "tab_height": tab["h"],
                "tab_bottom": tab["y1"],
                "table_top": table_top,
                "metrics": [
                    {
                        "x0": m["x0"],
                        "x1": m["x1"],
                        "y0": m["y0"],
                        "y1": m["y1"],
                        "w": m["w"],
                        "h": m["h"],
                    }
                    for m in metrics
                ],
                "metric_rows": len({round(m["y0"], 1) for m in metrics}),
                "controls": {
                    k: cb[k]
                    for k in (
                        "frp-refresh",
                        "frp-header-config",
                        "frp-restart",
                        "frp-stop",
                        "notifications-bell",
                        "drag-header",
                    )
                    if k in cb
                },
            }
            if shot_name:
                d.shot(str(self.shots / shot_name))
            return measured
        finally:
            d.quit()

    @staticmethod
    def overlaps(a, b):
        return (
            a["x0"] < b["x1"] - 0.5
            and a["x1"] > b["x0"] + 0.5
            and a["y0"] < b["y1"] - 0.5
            and a["y1"] > b["y0"] + 0.5
        )

    def clean_frp(self, frp):
        return {
            k: v
            for k, v in frp.items()
            if k not in ("active_tab", "one_time_token", "error", "error_field")
        }

    def respond_refresh(self, d, frp_value):
        """Trigger the page's silent background refresh (main removed the
        header manual-refresh button) and answer its FrpGet request."""
        before = d.state()["model_meta"]["next_request_seq"]
        self.event_seq += 1
        d.push_event_refresh(
            "frp.updated", self.event_seq, {"action": "acceptance_refresh"}
        )
        st = d.state()
        reqs = [
            r
            for r in st["model_meta"]["requests"]
            if r["kind"] == "FrpGet" and r["seq"] > before
        ]
        assert reqs, "no background FrpGet issued for refresh"
        seq = reqs[-1]["seq"]
        d.respond(seq, frp_value)
        return seq

    def run_history_only(self):
        """Scenario 1: only history records exist (no current services/clients)."""
        d = self.start("s1-history-only")
        try:
            d.theme("light")
            self.enter_tunnel(d)
            st = d.state()
            f = st["frp"]
            self.check(
                "history_only.default_collapsed",
                f["services_history_expanded"] is False
                and f["clients_history_expanded"] is False,
                f,
            )
            self.check(
                "history_only.groups",
                f["services_current"] == []
                and [p["name"] for p in f["services_history"]] == ["legacy-ssh", "legacy-web"]
                and f["clients_current"] == []
                and [c["name"] for c in f["clients_history"]] == ["office-mac"],
                f,
            )
            self.check(
                "history_only.top_metrics_unchanged",
                f["metrics"] == {"online_clients": 0, "registered_proxies": 0, "offline_proxies": 2},
                f["metrics"],
            )
            layout = d.layout()
            cb = layout["control_bounds"]
            self.check(
                "history_only.tabs_order",
                cb["frp-tab-services"]["x0"] < cb["frp-tab-clients"]["x0"] < cb["frp-tab-config"]["x0"],
                cb,
            )
            self.check(
                "history_only.header_actions_order",
                cb["frp-restart"]["x0"] < cb["frp-stop"]["x0"]
                < cb["notifications-bell"]["x0"]
                and "frp-refresh" not in cb
                and "frp-header-config" not in cb,
                cb,
            )
            self.check(
                "history_only.restart_stop_in_header",
                cb["frp-restart"]["y0"] >= 0 and cb["frp-stop"]["y1"] <= 66.0,
                {"restart": cb["frp-restart"], "stop": cb["frp-stop"]},
            )
            self.check(
                "history_only.drag_header_clear_of_actions",
                cb["drag-header"]["x1"] <= cb["frp-restart"]["x0"] + 0.5
                and not self.overlaps(cb["drag-header"], cb["frp-stop"])
                and not self.overlaps(cb["drag-header"], cb["notifications-bell"]),
                {"drag": cb["drag-header"], "restart": cb["frp-restart"]},
            )
            self.check(
                "history_only.services_current_header_with_empty_state",
                "frp-history-services-toggle" in cb
                and "frp-services-current-table" in cb
                and "frp-services-current-header" in cb
                and "frp-services-current-empty" in cb
                and "frp-services-current-row-0" not in cb
                and all(
                    "frp-services-current-header-col-%d" % i in cb for i in range(6)
                )
                and "frp-services-history-table" not in cb,
                list(cb.keys()),
            )
            self.check(
                "history_only.toggle_within_width",
                cb["frp-history-services-toggle"]["x0"] >= 208
                and cb["frp-history-services-toggle"]["x1"] <= 1280,
                cb["frp-history-services-toggle"],
            )
            d.shot(str(self.shots / "s1-1280-services-collapsed.png"))

            self.click_ctrl(d, "frp-tab-clients")
            st = d.state()
            f = st["frp"]
            self.check("history_only.clients_tab_selected", f["active_tab"] == "clients", f["active_tab"])
            self.check(
                "history_only.clients_tab_focused",
                st["theme"]["frp_focused"] == "tab:clients",
                st["theme"]["frp_focused"],
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "history_only.clients_current_header_with_empty_state",
                "frp-history-clients-toggle" in cb
                and "frp-clients-current-table" in cb
                and "frp-clients-current-header" in cb
                and "frp-clients-current-empty" in cb
                and "frp-clients-current-row-0" not in cb
                and all(
                    "frp-clients-current-header-col-%d" % i in cb for i in range(6)
                )
                and "frp-clients-history-table" not in cb
                and "frp-history-services-toggle" not in cb,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "s1-1280-clients-collapsed.png"))

            self.click_ctrl(d, "frp-history-clients-toggle")
            st = d.state()
            f = st["frp"]
            self.check(
                "history_only.clients_expand_click",
                f["clients_history_expanded"] is True
                and f["services_history_expanded"] is False
                and st["theme"]["frp_focused"] == "clients-history",
                {"frp": f, "focus": st["theme"]["frp_focused"]},
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "history_only.clients_history_rows_without_header",
                "frp-clients-current-header" in cb
                and "frp-clients-history-table" in cb
                and "frp-clients-history-row-0" in cb
                and "frp-clients-history-row-0-col-0" in cb
                and "frp-clients-history-header" not in cb
                and self.rect(cb, "frp-clients-history-row-0")["y0"]
                <= self.rect(cb, "frp-clients-history-table")["y0"] + 1.0,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "s1-1280-clients-expanded.png"))

            self.click_ctrl(d, "frp-tab-services")
            self.click_ctrl(d, "frp-tab-clients")
            st = d.state()
            self.check(
                "history_only.clients_expansion_survives_tab_switch",
                st["frp"]["clients_history_expanded"] is True
                and st["frp"]["services_history_expanded"] is False,
                st["frp"],
            )

            self.click_ctrl(d, "frp-tab-services")
            d.cmd("key tab")
            st = d.state()
            self.check(
                "history_only.keyboard_tab_enters_toggle",
                st["theme"]["frp_focused"] == "services-history",
                st["theme"]["frp_focused"],
            )
            d.cmd("key space")
            st = d.state()
            self.check(
                "history_only.keyboard_space_expands",
                st["frp"]["services_history_expanded"] is True
                and st["theme"]["frp_focused"] == "services-history",
                {"frp": st["frp"], "focus": st["theme"]["frp_focused"]},
            )
            d.cmd("key space")
            st = d.state()
            self.check(
                "history_only.keyboard_space_collapses",
                st["frp"]["services_history_expanded"] is False
                and st["theme"]["frp_focused"] == "services-history",
                st["frp"],
            )
            d.cmd("key enter")
            st = d.state()
            self.check(
                "history_only.keyboard_enter_expands",
                st["frp"]["services_history_expanded"] is True,
                st["frp"],
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "history_only.services_history_rows_without_header",
                "frp-services-current-header" in cb
                and "frp-services-history-table" in cb
                and "frp-services-history-row-0" in cb
                and "frp-services-history-row-0-col-0" in cb
                and "frp-services-history-header" not in cb
                and self.rect(cb, "frp-services-history-row-0")["y0"]
                <= self.rect(cb, "frp-services-history-table")["y0"] + 1.0,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "s1-1280-services-expanded.png"))
            d.cmd("key shift-tab")
            st = d.state()
            self.check(
                "history_only.keyboard_shift_tab_leaves_toggle",
                st["theme"]["frp_focused"] == "tab:services",
                st["theme"]["frp_focused"],
            )
            d.cmd("key right")
            st = d.state()
            self.check(
                "history_only.arrow_right_cycles",
                st["frp"]["active_tab"] == "clients"
                and st["theme"]["frp_focused"] == "tab:clients",
                {"tab": st["frp"]["active_tab"], "focus": st["theme"]["frp_focused"]},
            )
            d.cmd("key left")
            st = d.state()
            self.check(
                "history_only.arrow_left_cycles",
                st["frp"]["active_tab"] == "services"
                and st["theme"]["frp_focused"] == "tab:services",
                st["frp"]["active_tab"],
            )

            cb = d.layout()["control_bounds"]
            self.check(
                "history_only.header_refresh_and_config_removed",
                "frp-refresh" not in cb and "frp-header-config" not in cb
                and "frp-tab-config" in cb,
                {"refresh": cb.get("frp-refresh"),
                 "header_config": cb.get("frp-header-config"),
                 "in_page_config": cb.get("frp-tab-config")},
            )
            self.click_ctrl(d, "frp-tab-config")
            st = d.state()
            self.check(
                "history_only.in_page_config_tab_opens",
                st["frp"]["active_tab"] == "config"
                and st["theme"]["frp_focused"] == "tab:config",
                {"tab": st["frp"]["active_tab"], "focus": st["theme"]["frp_focused"]},
            )
            self.click_ctrl(d, "frp-tab-services")

            self.click_ctrl(d, "frp-restart")
            st = d.state()
            self.check(
                "history_only.restart_opens_confirm",
                st["frp"]["pending_confirm"] == "restart",
                st["frp"]["pending_confirm"],
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "history_only.confirm_dialog_present",
                "frp-confirm-dialog" in cb,
                list(cb.keys()),
            )
            d.cmd("key escape")
            st = d.state()
            self.check(
                "history_only.escape_closes_confirm",
                st["frp"]["pending_confirm"] is None,
                st["frp"]["pending_confirm"],
            )

            stale_val = copy.deepcopy(self.clean_frp(self.frp_fixture))
            stale_val["stale"] = True
            stale_val["snapshot_error"] = "snapshot timeout"
            self.respond_refresh(d, stale_val)
            st = d.state()
            self.check(
                "history_only.stale_refresh_keeps_history_and_warns",
                st["frp"]["stale"] is True
                and len(st["frp"]["services_history"]) == 2
                and st["frp"]["snapshot_error"] == "snapshot timeout",
                st["frp"],
            )
        finally:
            d.quit()

    def run_refresh_reonline(self):
        """Scenario 2: refresh moves re-online records from history to current."""
        d = self.start("s2-reonline")
        try:
            d.theme("light")
            self.enter_tunnel(d)
            self.click_ctrl(d, "frp-history-services-toggle")
            st = d.state()
            self.check(
                "reonline.services_expanded",
                st["frp"]["services_history_expanded"] is True,
                st["frp"],
            )
            self.click_ctrl(d, "frp-tab-clients")
            self.click_ctrl(d, "frp-history-clients-toggle")
            self.click_ctrl(d, "frp-tab-services")
            st = d.state()
            self.check(
                "reonline.both_expanded",
                st["frp"]["services_history_expanded"] is True
                and st["frp"]["clients_history_expanded"] is True,
                st["frp"],
            )

            v = copy.deepcopy(self.clean_frp(self.frp_fixture))
            v["proxies"][0].update(
                {
                    "state": "online",
                    "entry": "127.0.0.1:6001",
                    "entry_available": True,
                    "registered": True,
                    "client_online": True,
                    "conns": 1,
                }
            )
            v["clients"][0].update(
                {"online": True, "disconnected_at": 0, "last_connected_at": 1797606000}
            )
            v["metrics"] = {"online_clients": 1, "registered_proxies": 1, "offline_proxies": 1}
            self.respond_refresh(d, v)
            st = d.state()
            f = st["frp"]
            self.check(
                "reonline.moves_proxy_to_current",
                [p["name"] for p in f["services_current"]] == ["legacy-ssh"]
                and [p["name"] for p in f["services_history"]] == ["legacy-web"],
                f,
            )
            self.check(
                "reonline.moves_client_to_current",
                [c["name"] for c in f["clients_current"]] == ["office-mac"]
                and f["clients_history"] == [],
                f,
            )
            self.check(
                "reonline.services_expansion_retained",
                f["services_history_expanded"] is True,
                f,
            )
            self.check(
                "reonline.clients_history_cleared_resets",
                f["clients_history_expanded"] is False,
                f,
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "reonline.services_toggle_still_present",
                "frp-history-services-toggle" in cb
                and "frp-services-current-table" in cb
                and "frp-services-history-table" in cb,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "s2-1280-services-reonline.png"))
            self.click_ctrl(d, "frp-tab-clients")
            cb = d.layout()["control_bounds"]
            self.check(
                "reonline.clients_toggle_hidden_after_reonline",
                "frp-history-clients-toggle" not in cb
                and "frp-clients-current-table" in cb
                and "frp-clients-history-table" not in cb,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "s2-1280-clients-reonline.png"))
            self.click_ctrl(d, "frp-tab-services")

            v2 = copy.deepcopy(v)
            v2["proxies"][1].update(
                {
                    "state": "online",
                    "entry": "127.0.0.1:6002",
                    "entry_available": True,
                    "registered": True,
                    "client_online": True,
                    "conns": 1,
                }
            )
            v2["metrics"] = {"online_clients": 1, "registered_proxies": 2, "offline_proxies": 0}
            self.respond_refresh(d, v2)
            st = d.state()
            f = st["frp"]
            names = [p["name"] for p in f["services_current"]]
            self.check(
                "reonline.all_online_no_duplicates",
                names == ["legacy-ssh", "legacy-web"]
                and len(names) == len(set(names))
                and f["services_history"] == [],
                f,
            )
            self.check(
                "reonline.history_empty_resets_services",
                f["services_history_expanded"] is False,
                f,
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "reonline.services_toggle_hidden_when_history_cleared",
                "frp-history-services-toggle" not in cb
                and "frp-services-history-table" not in cb
                and "frp-services-current-table" in cb,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "s2-1280-all-online.png"))

            v3 = copy.deepcopy(self.clean_frp(self.frp_fixture))
            self.respond_refresh(d, v3)
            st = d.state()
            self.check(
                "reonline.refresh_back_to_history",
                len(st["frp"]["services_history"]) == 2 and st["frp"]["services_current"] == [],
                st["frp"],
            )
            self.click_ctrl(d, "frp-history-services-toggle")
            st = d.state()
            self.check(
                "reonline.focus_on_toggle_before_removal",
                st["theme"]["frp_focused"] == "services-history",
                st["theme"]["frp_focused"],
            )
            d.cmd(
                "message "
                + json.dumps(
                    {
                        "type": "push_event_refresh",
                        "event": "frp.updated",
                        "seq": 9001,
                        "data": {"action": "proxy"},
                    }
                )
            )
            st = d.state()
            reqs = [r for r in st["model_meta"]["requests"] if r["kind"] == "FrpGet"]
            assert reqs, "no background FrpGet issued"
            self.check(
                "reonline.background_refresh_keeps_toggle_focus_before_response",
                st["theme"]["frp_focused"] == "services-history",
                st["theme"]["frp_focused"],
            )
            d.respond(reqs[-1]["seq"], v2)
            st = d.state()
            self.check(
                "reonline.focus_returns_to_tab_when_entry_removed",
                st["theme"]["frp_focused"] == "tab:services",
                {
                    "focus": st["theme"]["frp_focused"],
                    "expanded": st["frp"]["services_history_expanded"],
                    "history": st["frp"]["services_history"],
                },
            )
        finally:
            d.quit()

    def run_narrow(self):
        """Scenario 3: 720px narrow window header and contained scroll."""
        d = self.start("s3-narrow", width=720, height=800)
        try:
            d.theme("light")
            self.enter_tunnel(d)
            st = d.state()
            self.check("narrow.running", st["frp"]["running"] is True, st["frp"])
            layout = d.layout()
            cb = layout["control_bounds"]
            scroll = layout["scroll"]
            self.check(
                "narrow.header_single_row_66",
                abs(scroll["top"] - 66.0) < 1.0,
                {"scroll_top": scroll["top"]},
            )
            bell = self.rect(cb, "notifications-bell")
            restart = self.rect(cb, "frp-restart")
            stop = self.rect(cb, "frp-stop")
            self.check(
                "narrow.actions_in_title_row",
                restart["y1"] <= 51.0
                and stop["y1"] <= 51.0
                and bell["y1"] <= 51.0
                and "frp-refresh" not in cb
                and "frp-header-config" not in cb,
                {"bell": bell, "restart": restart, "stop": stop,
                 "controls": sorted(cb.keys())},
            )
            self.check(
                "narrow.actions_single_row_ordered",
                abs((restart["y0"] + restart["y1"]) / 2
                    - (stop["y0"] + stop["y1"]) / 2) < 1.0
                and abs((stop["y0"] + stop["y1"]) / 2
                        - (bell["y0"] + bell["y1"]) / 2) < 1.0
                and restart["x0"] < stop["x0"] < bell["x0"],
                {"restart": restart, "stop": stop, "bell": bell},
            )
            self.check(
                "narrow.actions_right_aligned",
                abs(bell["x1"] - (720.0 - 22.0)) <= 8.0
                and restart["x0"] < stop["x0"]
                and abs((stop["x0"] - restart["x1"]) - 8.0) < 3.0,
                {"restart": restart, "stop": stop, "bell": bell},
            )
            self.check(
                "narrow.bell_right_aligned",
                abs(bell["x1"] - (720.0 - 22.0)) <= 8.0
                and stop["x1"] < bell["x0"],
                {"bell": bell, "stop": stop},
            )
            self.check(
                "narrow.actions_no_overlap",
                not self.overlaps(restart, stop)
                and not self.overlaps(restart, bell)
                and not self.overlaps(stop, bell),
                {"stop": stop, "bell": bell, "restart": restart},
            )
            self.check(
                "narrow.buttons_readable",
                all(b["w"] >= 26 and b["h"] >= 26 for b in [bell, restart, stop]),
                {"bell": bell, "restart": restart, "stop": stop},
            )
            drag = self.rect(cb, "drag-header")
            self.check(
                "narrow.drag_header_row1_clear",
                drag["y1"] <= 55 and drag["x1"] <= restart["x0"] + 0.5,
                {"drag": drag, "restart": restart},
            )
            tabs = [
                self.rect(cb, "frp-tab-services"),
                self.rect(cb, "frp-tab-clients"),
                self.rect(cb, "frp-tab-config"),
            ]
            self.check(
                "narrow.tabs_visible_in_order",
                tabs[0]["x1"] < tabs[1]["x0"]
                and tabs[1]["x1"] < tabs[2]["x0"]
                and all(b["x1"] <= 720 for b in tabs),
                tabs,
            )
            toggle = self.rect(cb, "frp-history-services-toggle")
            self.check(
                "narrow.history_toggle_visible",
                toggle["x0"] >= 230 and toggle["x1"] <= 698 and abs(toggle["h"] - 36.0) < 1.0,
                toggle,
            )
            self.check(
                "narrow.services_current_header_and_empty_visible",
                "frp-services-current-header" in cb
                and "frp-services-current-empty" in cb
                and "frp-services-current-row-0" not in cb
                and self.rect(cb, "frp-services-current-empty")["x0"] >= 230
                and self.rect(cb, "frp-services-current-empty")["x1"] <= 698,
                {"controls": sorted(cb.keys()),
                 "empty": cb.get("frp-services-current-empty")},
            )
            d.shot(str(self.shots / "s3-720-services-collapsed.png"))

            self.click_ctrl(d, "frp-history-services-toggle")
            cb = d.layout()["control_bounds"]
            toggle2 = self.rect(cb, "frp-history-services-toggle")
            table2 = self.rect(cb, "frp-services-history-table")
            self.check(
                "narrow.expanded_toggle_still_visible",
                toggle2["x0"] >= 230 and toggle2["x1"] <= 698,
                toggle2,
            )
            self.check(
                "narrow.table_scroll_area_contained",
                table2["x0"] >= 230 and table2["x1"] <= 698 and table2["w"] > 300,
                table2,
            )
            self.check(
                "narrow.services_history_rows_without_header",
                "frp-services-history-row-0" in cb
                and "frp-services-history-header" not in cb,
                list(cb.keys()),
            )
            self.check_columns_aligned(
                "narrow.services_history_columns_align_current_header",
                cb,
                "frp-services-current-header",
                "frp-services-history-row-0",
            )
            d.shot(str(self.shots / "s3-720-services-expanded.png"))

            self.click_ctrl(d, "frp-tab-clients")
            cb = d.layout()["control_bounds"]
            toggle = self.rect(cb, "frp-history-clients-toggle")
            self.check(
                "narrow.clients_toggle_visible",
                toggle["x0"] >= 230 and toggle["x1"] <= 698,
                toggle,
            )
            self.check(
                "narrow.clients_current_header_and_empty_visible",
                "frp-clients-current-header" in cb
                and "frp-clients-current-empty" in cb
                and "frp-clients-current-row-0" not in cb
                and self.rect(cb, "frp-clients-current-empty")["x0"] >= 230
                and self.rect(cb, "frp-clients-current-empty")["x1"] <= 698,
                {"controls": sorted(cb.keys()),
                 "empty": cb.get("frp-clients-current-empty")},
            )
            d.shot(str(self.shots / "s3-720-clients-collapsed.png"))

            self.click_ctrl(d, "frp-history-clients-toggle")
            cb = d.layout()["control_bounds"]
            self.check(
                "narrow.clients_history_rows_without_header",
                "frp-clients-history-row-0" in cb
                and "frp-clients-history-header" not in cb,
                list(cb.keys()),
            )
            self.check_columns_aligned(
                "narrow.clients_history_columns_align_current_header",
                cb,
                "frp-clients-current-header",
                "frp-clients-history-row-0",
            )
            d.shot(str(self.shots / "s3-720-clients-expanded.png"))

            self.click_ctrl(d, "frp-stop")
            st = d.state()
            self.check(
                "narrow.stop_opens_confirm",
                st["frp"]["pending_confirm"] == "stop",
                st["frp"]["pending_confirm"],
            )
            d.cmd("key escape")
        finally:
            d.quit()

    def run_table_header_states(self):
        """Header and empty-state handling when both groups are empty and when
        current and history rows both exist; also checks narrow-window column
        alignment of history rows against the current table header."""
        base = copy.deepcopy(self.frp_fixture)

        empty = copy.deepcopy(base)
        empty.update(
            {
                "running": True,
                "status": "running",
                "proxies": [],
                "clients": [],
                "metrics": {"online_clients": 0, "registered_proxies": 0, "offline_proxies": 0},
                "events": [],
                "active_tab": "services",
            }
        )
        d = self.start("h-empty", frp=empty)
        try:
            d.theme("light")
            self.enter_tunnel(d, frp=empty)
            st = d.state()
            self.check(
                "headers_both_empty.services_state_empty",
                st["frp"]["proxies_count"] == 0
                and st["frp"]["clients_count"] == 0
                and st["frp"]["services_current"] == []
                and st["frp"]["services_history"] == []
                and st["frp"]["clients_current"] == []
                and st["frp"]["clients_history"] == [],
                st["frp"],
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "headers_both_empty.services_header_and_empty_copy",
                "frp-services-current-table" in cb
                and "frp-services-current-header" in cb
                and "frp-services-current-empty" in cb
                and "frp-services-current-row-0" not in cb
                and all(
                    "frp-services-current-header-col-%d" % i in cb for i in range(6)
                )
                and "frp-history-services-toggle" not in cb
                and "frp-services-history-table" not in cb
                and "frp-services-history-header" not in cb,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "h-720-empty-services.png"))

            self.click_ctrl(d, "frp-tab-clients")
            cb = d.layout()["control_bounds"]
            self.check(
                "headers_both_empty.clients_header_and_empty_copy",
                "frp-clients-current-table" in cb
                and "frp-clients-current-header" in cb
                and "frp-clients-current-empty" in cb
                and "frp-clients-current-row-0" not in cb
                and all(
                    "frp-clients-current-header-col-%d" % i in cb for i in range(6)
                )
                and "frp-history-clients-toggle" not in cb
                and "frp-clients-history-table" not in cb
                and "frp-clients-history-header" not in cb,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "h-720-empty-clients.png"))
        finally:
            d.quit()

        mixed = copy.deepcopy(base)
        mixed["proxies"][0].update(
            {
                "state": "online",
                "entry": "127.0.0.1:6001",
                "entry_available": True,
                "registered": True,
                "client_online": True,
                "conns": 1,
            }
        )
        mixed["clients"][0].update(
            {
                "online": True,
                "disconnected_at": 0,
                "last_connected_at": 1797606000,
                "registered": 1,
                "total": 2,
            }
        )
        history_client = copy.deepcopy(mixed["clients"][0])
        history_client.update(
            {
                "key": "c2",
                "name": "home-pc",
                "client_id": "cli-2",
                "run_id": "run-2",
                "hostname": "home-pc",
                "online": False,
                "first_connected_at": 1797604800,
                "last_connected_at": 1797604800,
                "disconnected_at": 1797605700,
                "registered": 0,
                "total": 0,
            }
        )
        mixed["clients"].append(history_client)
        mixed["metrics"] = {
            "online_clients": 1,
            "registered_proxies": 1,
            "offline_proxies": 1,
        }
        mixed["events"] = []
        mixed["active_tab"] = "services"
        d = self.start("h-mixed", width=720, height=900, frp=mixed)
        try:
            d.theme("light")
            self.enter_tunnel(d, frp=mixed)
            st = d.state()
            self.check(
                "headers_mixed.groups",
                [p["name"] for p in st["frp"]["services_current"]] == ["legacy-ssh"]
                and [p["name"] for p in st["frp"]["services_history"]] == ["legacy-web"]
                and [c["name"] for c in st["frp"]["clients_current"]] == ["office-mac"]
                and [c["name"] for c in st["frp"]["clients_history"]] == ["home-pc"],
                st["frp"],
            )
            cb = d.layout()["control_bounds"]
            self.check(
                "headers_mixed.services_current_header_with_rows",
                "frp-services-current-table" in cb
                and "frp-services-current-header" in cb
                and "frp-services-current-row-0" in cb
                and "frp-services-current-empty" not in cb
                and "frp-history-services-toggle" in cb
                and all(
                    "frp-services-current-header-col-%d" % i in cb for i in range(6)
                ),
                list(cb.keys()),
            )
            self.click_ctrl(d, "frp-history-services-toggle")
            cb = d.layout()["control_bounds"]
            self.check(
                "headers_mixed.services_history_rows_without_header",
                "frp-services-current-header" in cb
                and "frp-services-history-table" in cb
                and "frp-services-history-row-0" in cb
                and "frp-services-history-header" not in cb,
                list(cb.keys()),
            )
            self.check_columns_aligned(
                "headers_mixed.services_history_columns_align_current_header",
                cb,
                "frp-services-current-header",
                "frp-services-history-row-0",
            )
            d.shot(str(self.shots / "h-720-mixed-services.png"))

            self.click_ctrl(d, "frp-tab-clients")
            cb = d.layout()["control_bounds"]
            self.check(
                "headers_mixed.clients_current_header_with_rows",
                "frp-clients-current-table" in cb
                and "frp-clients-current-header" in cb
                and "frp-clients-current-row-0" in cb
                and "frp-clients-current-empty" not in cb
                and "frp-history-clients-toggle" in cb
                and all(
                    "frp-clients-current-header-col-%d" % i in cb for i in range(6)
                ),
                list(cb.keys()),
            )
            self.click_ctrl(d, "frp-history-clients-toggle")
            cb = d.layout()["control_bounds"]
            self.check(
                "headers_mixed.clients_history_rows_without_header",
                "frp-clients-current-header" in cb
                and "frp-clients-history-table" in cb
                and "frp-clients-history-row-0" in cb
                and "frp-clients-history-header" not in cb,
                list(cb.keys()),
            )
            self.check_columns_aligned(
                "headers_mixed.clients_history_columns_align_current_header",
                cb,
                "frp-clients-current-header",
                "frp-clients-history-row-0",
            )
            d.shot(str(self.shots / "h-720-mixed-clients.png"))
        finally:
            d.quit()

    def run_extra_states(self):
        """Extra states: stopped/first-enable header returns to one row,
        wrapped metrics at 620px, and config-tab keyboard focus."""
        base_frp = self.clean_frp(self.frp_fixture)

        d = self.start("x-stopped", width=720, height=800)
        try:
            d.theme("light")
            self.enter_tunnel(d)
            v = copy.deepcopy(base_frp)
            v.update(
                {
                    "running": False,
                    "status": "stopped",
                    "started_at": "",
                    "proxies": [],
                    "clients": [],
                    "metrics": {"online_clients": 0, "registered_proxies": 0, "offline_proxies": 0},
                }
            )
            self.respond_refresh(d, v)
            layout = d.layout()
            cb = layout["control_bounds"]
            self.check(
                "extra.stopped.single_row_header",
                cb["notifications-bell"]["y1"] <= 51.0
                and "frp-refresh" not in cb
                and "frp-header-config" not in cb,
                {"bell": cb["notifications-bell"], "controls": sorted(cb.keys())},
            )
            self.check(
                "extra.stopped.no_restart_stop_in_header",
                "frp-restart" not in cb and "frp-stop" not in cb,
                list(cb.keys()),
            )
            self.check(
                "extra.stopped.start_button_in_hero",
                "frp-start" in cb and cb["frp-start"]["y0"] > 66.0,
                cb.get("frp-start"),
            )
            self.check(
                "extra.stopped.current_header_with_empty_state",
                "frp-services-current-table" in cb
                and "frp-services-current-header" in cb
                and "frp-services-current-empty" in cb
                and "frp-services-current-row-0" not in cb
                and "frp-history-services-toggle" not in cb,
                list(cb.keys()),
            )
            d.shot(str(self.shots / "x-720-stopped.png"))
        finally:
            d.quit()

        d = self.start("x-first-enable", width=720, height=800)
        try:
            d.theme("light")
            self.enter_tunnel(d)
            v = copy.deepcopy(base_frp)
            v.update(
                {
                    "running": False,
                    "status": "stopped",
                    "applied": None,
                    "started_at": "",
                    "proxies": [],
                    "clients": [],
                    "metrics": {"online_clients": 0, "registered_proxies": 0, "offline_proxies": 0},
                }
            )
            self.respond_refresh(d, v)
            cb = d.layout()["control_bounds"]
            self.check(
                "extra.first_enable.single_row_header",
                cb["notifications-bell"]["y1"] <= 51.0
                and "frp-refresh" not in cb
                and "frp-header-config" not in cb,
                {"bell": cb["notifications-bell"], "controls": sorted(cb.keys())},
            )
            self.check(
                "extra.first_enable.start_config_present",
                "frp-start-config" in cb and cb["frp-start-config"]["y0"] > 66.0,
                cb.get("frp-start-config"),
            )
            self.click_ctrl(d, "frp-start-config")
            st = d.state()
            self.check(
                "extra.first_enable.start_config_opens_config",
                st["frp"]["active_tab"] == "config"
                and st["theme"]["frp_focused"] == "tab:config",
                {"tab": st["frp"]["active_tab"], "focus": st["theme"]["frp_focused"]},
            )
            d.shot(str(self.shots / "x-720-first-enable-config.png"))
        finally:
            d.quit()

        d = self.start("x-narrow-620", width=620, height=800)
        try:
            d.theme("light")
            self.enter_tunnel(d)
            cb = d.layout()["control_bounds"]
            ms = [
                cb["frp-metric-online-clients"],
                cb["frp-metric-registered-proxies"],
                cb["frp-metric-offline-proxies"],
            ]
            self.check(
                "extra.narrow620.metrics_within_content",
                all(m["x0"] >= 230 and m["x1"] <= 620 - 22 for m in ms),
                ms,
            )
            self.check(
                "extra.narrow620.metrics_no_overlap",
                not self.overlaps(ms[0], ms[1])
                and not self.overlaps(ms[1], ms[2])
                and not self.overlaps(ms[0], ms[2]),
                ms,
            )
            self.check(
                "extra.narrow620.metrics_wrapped_2_plus_1",
                abs(ms[0]["y0"] - ms[1]["y0"]) < 0.6
                and ms[2]["y0"] > ms[0]["y0"] + 1.0
                and abs(ms[0]["x0"] - ms[2]["x0"]) < 0.6,
                ms,
            )
            self.check(
                "extra.narrow620.metrics_equal_width",
                abs(ms[0]["w"] - ms[1]["w"]) < 0.6
                and abs(ms[1]["w"] - ms[2]["w"]) < 0.6,
                [m["w"] for m in ms],
            )
            self.check(
                "extra.narrow620.header_wraps_actions",
                cb["frp-stop"]["y0"] > cb["notifications-bell"]["y1"],
                {"bell": cb["notifications-bell"], "stop": cb["frp-stop"]},
            )
            d.shot(str(self.shots / "x-620-narrow.png"))
        finally:
            d.quit()

        d = self.start("x-wide-config")
        try:
            d.theme("light")
            self.enter_tunnel(d)
            cb = d.layout()["control_bounds"]
            ms = [
                cb["frp-metric-online-clients"],
                cb["frp-metric-registered-proxies"],
                cb["frp-metric-offline-proxies"],
            ]
            self.check(
                "extra.wide.metrics_equal_and_same_row",
                abs(ms[0]["w"] - ms[1]["w"]) < 0.6
                and abs(ms[1]["w"] - ms[2]["w"]) < 0.6
                and abs(ms[0]["y0"] - ms[2]["y0"]) < 0.6,
                ms,
            )
            self.click_ctrl(d, "frp-tab-config")
            d.cmd("key tab")
            st = d.state()
            self.check(
                "extra.wide.config_tab_enters_first_field",
                st["theme"]["focused_field"] == "frp-listen-host"
                and st["theme"]["frp_focused"] is None,
                {
                    "field": st["theme"]["focused_field"],
                    "frp": st["theme"]["frp_focused"],
                },
            )
        finally:
            d.quit()

    def run_metric_layout_regression(self):
        """D-01 regression: three metric cards stay on one equal-width row at
        720px and 900px, fit inside the available width, and the narrow header
        actions remain arranged as two rows."""
        inner_left = 208.0 + 22.0 + 16.0 + 1.0
        for W in (720, 900):
            prefix = "metric_layout.%d" % W
            measured = self.measure_tunnel_layout(
                self.driver, W, 800, "reg-%d" % W, shot_name="reg-%d-tunnel.png" % W
            )
            self.measurements["new.%d" % W] = measured
            ms = measured["metrics"]
            inner_right = W - 22.0 - 16.0 - 1.0
            self.check(
                prefix + ".three_metrics_single_row",
                measured["metric_rows"] == 1
                and abs(ms[0]["y0"] - ms[2]["y0"]) < 0.6
                and abs(ms[0]["y1"] - ms[2]["y1"]) < 0.6,
                {"rows": measured["metric_rows"], "metrics": ms},
            )
            self.check(
                prefix + ".three_metrics_equal_width",
                abs(ms[0]["w"] - ms[1]["w"]) < 0.6
                and abs(ms[1]["w"] - ms[2]["w"]) < 0.6
                and all(abs((m["x1"] - m["x0"]) - m["w"]) < 0.6 for m in ms),
                {"widths": [m["w"] for m in ms], "metrics": ms},
            )
            self.check(
                prefix + ".three_metrics_within_available_width",
                all(m["x0"] >= inner_left - 0.5 and m["x1"] <= inner_right + 0.5 for m in ms)
                and not self.overlaps(ms[0], ms[1])
                and not self.overlaps(ms[1], ms[2])
                and not self.overlaps(ms[0], ms[2])
                and abs((ms[1]["x0"] - ms[0]["x1"]) - 8.0) < 0.6
                and abs((ms[2]["x0"] - ms[1]["x1"]) - 8.0) < 0.6,
                {"inner_left": inner_left, "inner_right": inner_right, "metrics": ms},
            )
            controls = measured["controls"]
            order = [
                controls[k]
                for k in (
                    "frp-restart",
                    "frp-stop",
                    "notifications-bell",
                )
            ]
            drag = controls["drag-header"]
            if W == 720:
                self.check(
                    prefix + ".header_single_row_66",
                    abs(measured["header_height"] - 66.0) < 1.0
                    and all(b["y1"] <= 66.0 for b in order)
                    and all(order[i]["x1"] <= order[i + 1]["x0"] + 0.5 for i in range(len(order) - 1))
                    and "frp-refresh" not in controls
                    and "frp-header-config" not in controls,
                    {"header_height": measured["header_height"], "controls": controls},
                )
                self.check(
                    prefix + ".header_actions_readable",
                    order[0]["x0"] < order[1]["x0"] < order[2]["x0"]
                    and abs(order[2]["x1"] - (W - 22.0)) <= 8.0
                    and all(b["w"] >= 26.0 and b["h"] >= 26.0 for b in order)
                    and drag["y1"] <= 55.0
                    and drag["x1"] <= order[0]["x0"] + 0.5,
                    {"controls": controls},
                )
            else:
                self.check(
                    prefix + ".wide_header_single_row",
                    abs(measured["header_height"] - 66.0) < 1.0
                    and all(b["y1"] <= 66.0 for b in order)
                    and all(order[i]["x1"] <= order[i + 1]["x0"] + 0.5 for i in range(len(order) - 1))
                    and drag["x1"] <= order[0]["x0"] + 0.5
                    and "frp-refresh" not in controls
                    and "frp-header-config" not in controls,
                    {"header_height": measured["header_height"], "controls": controls},
                )

    def run_baseline_comparison(self):
        """Compare the same fixture/layout against a b59b893 baseline driver."""
        baseline = Path(self.args.baseline_driver).resolve()
        if not baseline.is_file():
            raise AssertionError("baseline driver not found: %s" % baseline)
        expected_rows = {1280: 1, 900: 1, 720: 1, 700: 1, 620: 2}
        for W in (1280, 900, 720, 700, 620):
            prefix = "baseline.%d" % W
            base = self.measure_tunnel_layout(
                baseline, W, 800, "base-%d" % W, shot_name="baseline-%d.png" % W
            )
            new = self.measure_tunnel_layout(
                self.driver, W, 800, "new-%d" % W, shot_name="new-%d.png" % W
            )
            self.measurements["baseline.%d" % W] = base
            self.measurements["new.%d" % W] = new
            detail = {
                "width": W,
                "baseline": {
                    "panel_height": base["panel_height"],
                    "tab_top": base["tab_top"],
                    "tab_height": base["tab_height"],
                    "table_top": base["table_top"],
                    "metric_rows": base["metric_rows"],
                },
                "new": {
                    "panel_height": new["panel_height"],
                    "tab_top": new["tab_top"],
                    "tab_height": new["tab_height"],
                    "table_top": new["table_top"],
                    "metric_rows": new["metric_rows"],
                    "header_height": new["header_height"],
                    "metrics": new["metrics"],
                },
            }
            print("MEASURE %s %s" % (prefix, json.dumps(detail, ensure_ascii=False)), flush=True)
            self.check(
                prefix + ".top_panel_shorter",
                new["panel_height"] < base["panel_height"] - 0.4,
                detail,
            )
            self.check(
                prefix + ".tab_moved_up",
                new["tab_top"] < base["tab_top"] - 0.4,
                detail,
            )
            self.check(
                prefix + ".table_moved_up",
                new["table_top"] < base["table_top"] - 0.4,
                detail,
            )
            self.check(
                prefix + ".metric_rows_expected",
                new["metric_rows"] == expected_rows[W],
                detail,
            )

    def finish(self):
        failed = [c for c in self.checks if not c["ok"]]
        summary = {
            "total": len(self.checks),
            "passed": len(self.checks) - len(failed),
            "failed": len(failed),
        }
        results_path = self.out / "results.json"
        results_path.write_text(
            json.dumps(
                {
                    "suite": "ppy52-tunnel-ui-acceptance",
                    "summary": summary,
                    "checks": self.checks,
                    "measurements": self.measurements,
                },
                ensure_ascii=False,
                indent=2,
            ),
            encoding="utf-8",
        )
        print(
            "SUMMARY total=%d passed=%d failed=%d"
            % (summary["total"], summary["passed"], summary["failed"]),
            flush=True,
        )
        print("results: %s" % results_path, flush=True)
        if self.args.keep:
            print("kept temp dirs: %s" % ", ".join(self.tmp_dirs), flush=True)
        else:
            for tmp in self.tmp_dirs:
                shutil.rmtree(tmp, ignore_errors=True)
        return 0 if not failed else 1


def main():
    ap = argparse.ArgumentParser(description="PPY-52 Tunnel workspace acceptance checks.")
    ap.add_argument(
        "--driver",
        default=str(ROOT / "desktop/target/debug/acceptance"),
        help="path to the acceptance driver built with --features acceptance",
    )
    ap.add_argument(
        "--fixture",
        default=str(ROOT / "desktop/testdata/ui_fixture_frp_history.json"),
        help="history-only frp fixture",
    )
    ap.add_argument(
        "--out",
        default=str(ROOT / "build/ppy52-tunnel-acceptance"),
        help="artifact output directory",
    )
    ap.add_argument("--keep", action="store_true", help="keep temporary data dirs")
    ap.add_argument(
        "--baseline-driver",
        default="",
        help="optional b59b893 acceptance driver for same-fixture size comparison",
    )
    args = ap.parse_args()
    suite = Suite(args)
    if not suite.driver.is_file():
        print(
            "ppy52-tunnel-ui-acceptance: driver not found: %s\n"
            "build it with:\n  cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance"
            % suite.driver,
            file=sys.stderr,
        )
        return 2
    if not suite.fixture.is_file():
        print("ppy52-tunnel-ui-acceptance: fixture not found: %s" % suite.fixture, file=sys.stderr)
        return 2
    if args.baseline_driver and not Path(args.baseline_driver).is_file():
        print("ppy52-tunnel-ui-acceptance: baseline driver not found: %s" % args.baseline_driver, file=sys.stderr)
        return 2
    try:
        suite.run_history_only()
        suite.run_refresh_reonline()
        suite.run_narrow()
        suite.run_table_header_states()
        suite.run_extra_states()
        suite.run_metric_layout_regression()
        if args.baseline_driver:
            suite.run_baseline_comparison()
        else:
            print("SKIP  baseline comparison (pass --baseline-driver <b59b893 acceptance>)", flush=True)
    except Exception as exc:  # noqa: BLE001
        suite.check("suite.completed_without_exception", False, {"exception": repr(exc)})
        import traceback

        traceback.print_exc()
    return suite.finish()


if __name__ == "__main__":
    sys.exit(main())
