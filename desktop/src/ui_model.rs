//! Platform-independent presentation model and window-wiring lifecycle for
//! the S1 desktop shell.
//!
//! Extracted from `app.rs` so the window refresh requirements can be
//! regression-tested on any host (the GPUI shell itself only builds on macOS
//! and Windows):
//!
//! * the first window and any window reopened from the tray read the same
//!   shared live state (status, active child count, retained events);
//! * sidecar events keep arriving and are retained while the window is closed;
//! * events, status and wiring are owned by one shared model; opening and
//!   closing windows repeatedly never wires a second subscription.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;

use crate::ipc::Event;
use crate::sidecar::{SidecarError, SidecarState};

/// Maximum number of sidecar events retained for display.
pub const MAX_RETAINED_EVENTS: usize = 8;

/// Immutable snapshot rendered by a window frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSnapshot {
    pub sidecar_line: String,
    pub status_line: String,
    pub tray_line: String,
    pub events: Vec<String>,
}

#[derive(Debug, Clone)]
struct ViewModel {
    sidecar_line: String,
    status_line: String,
    tray_line: String,
    events: Vec<String>,
}

impl ViewModel {
    fn new(tray_line: String) -> Self {
        Self {
            sidecar_line: "sidecar: 启动中…".into(),
            status_line: "正在通过 IPC 查询 sidecar 状态…".into(),
            tray_line,
            events: Vec::new(),
        }
    }

    fn snapshot(&self) -> ViewSnapshot {
        ViewSnapshot {
            sidecar_line: self.sidecar_line.clone(),
            status_line: self.status_line.clone(),
            tray_line: self.tray_line.clone(),
            events: self.events.clone(),
        }
    }

    fn show_status(&mut self, state: SidecarState, result: Result<Value, SidecarError>) {
        match state {
            SidecarState::Running => {
                self.sidecar_line = "sidecar: 运行中".into();
                match result {
                    Ok(status) => {
                        let version = status
                            .get("version")
                            .and_then(Value::as_str)
                            .unwrap_or("?");
                        let pid = status.get("pid").and_then(Value::as_u64).unwrap_or(0);
                        let active = status
                            .get("active_children")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let ego = status
                            .get("ego_browser_path")
                            .and_then(Value::as_str)
                            .unwrap_or("(未配置)");
                        self.status_line = format!(
                            "版本 {version} · pid {pid} · 活跃子进程 {active} · ego-browser: {ego}"
                        );
                    }
                    Err(err) => {
                        self.status_line = format!("状态查询失败: {err}");
                    }
                }
            }
            SidecarState::Stopped { reason } => {
                self.sidecar_line = format!("sidecar: 已停止（{reason}）");
                self.status_line = "sidecar 已退出；请退出并重新启动应用。".into();
            }
        }
    }

    fn push_event(&mut self, event: &Event) {
        let data = event
            .data
            .as_ref()
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.events
            .push(format!("#{} {} {}", event.seq, event.event, data));
        if self.events.len() > MAX_RETAINED_EVENTS {
            let overflow = self.events.len() - MAX_RETAINED_EVENTS;
            self.events.drain(0..overflow);
        }
    }
}

/// Shared handle to the single live view model. Every window view (first open
/// and tray reopen) and both wire tasks hold a clone of this handle.
#[derive(Debug, Clone)]
pub struct SharedViewModel {
    inner: Rc<RefCell<ViewModel>>,
}

impl SharedViewModel {
    pub fn new(tray_line: impl Into<String>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(ViewModel::new(tray_line.into()))),
        }
    }

    pub fn snapshot(&self) -> ViewSnapshot {
        self.inner.borrow().snapshot()
    }

    pub fn show_status(&self, state: SidecarState, result: Result<Value, SidecarError>) {
        self.inner.borrow_mut().show_status(state, result);
    }

    pub fn push_event(&self, event: &Event) {
        self.inner.borrow_mut().push_event(event);
    }

    /// Show restart-in-progress state after the user clicks 重新启动服务.
    pub fn restarting(&self) {
        let mut vm = self.inner.borrow_mut();
        vm.sidecar_line = "sidecar: 正在重新启动…".into();
        vm.status_line = "正在启动新的 sidecar 进程…".into();
    }

    pub fn restart_submitted(&self) {
        let mut vm = self.inner.borrow_mut();
        vm.sidecar_line = "sidecar: 启动中…".into();
        vm.status_line = "正在通过 IPC 查询 sidecar 状态…".into();
    }

    pub fn restart_failed(&self, reason: &str) {
        let mut vm = self.inner.borrow_mut();
        vm.sidecar_line = "sidecar: 已停止（重新启动失败）".into();
        vm.status_line = format!("重新启动 sidecar 失败：{reason}");
    }
}

/// Tracks window open/close and guarantees that the sidecar event forwarder
/// and status poller are wired exactly once for the lifetime of the app.
#[derive(Debug, Default, Clone)]
pub struct WindowLifecycle {
    wired: bool,
    open: bool,
    wire_calls: usize,
    open_count: usize,
    close_count: usize,
}

impl WindowLifecycle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Claim the single lifetime wiring slot. Returns `true` only for the
    /// first call; opening or reopening windows must never call this again.
    pub fn wire_once(&mut self) -> bool {
        if self.wired {
            return false;
        }
        self.wired = true;
        self.wire_calls += 1;
        true
    }

    pub fn on_window_opened(&mut self) {
        self.open = true;
        self.open_count += 1;
    }

    pub fn on_window_closed(&mut self) {
        self.open = false;
        self.close_count += 1;
    }

    pub fn is_window_open(&self) -> bool {
        self.open
    }

    pub fn wire_calls(&self) -> usize {
        self.wire_calls
    }

    pub fn open_count(&self) -> usize {
        self.open_count
    }

    pub fn close_count(&self) -> usize {
        self.close_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::IPC_VERSION;
    use serde_json::json;

    fn status_value(active_children: u64) -> Value {
        json!({
            "version": "0.1.0-internal.2",
            "pid": 4242,
            "active_children": active_children,
            "ego_browser_path": "/opt/egomcp/bin/fakeego"
        })
    }

    fn event(seq: u64, name: &str) -> Event {
        Event {
            v: IPC_VERSION,
            event: name.into(),
            seq,
            data: Some(json!({"version": "0.1.0-internal.2", "pid": 4242})),
        }
    }

    #[test]
    fn first_open_and_tray_reopen_show_same_live_state() {
        // The first window view and a reopened window view both bind to the
        // same shared model, as app.rs does for the persistent AppView entity.
        let store = SharedViewModel::new("托盘：已创建");
        let first_window = store.clone();
        let reopened_window = store.clone();

        // Before any IPC update both windows show the initial placeholders.
        assert!(first_window.snapshot().sidecar_line.contains("启动中"));
        assert!(first_window.snapshot().status_line.contains("正在通过 IPC 查询"));

        // Live updates arrive while the window is mounted.
        store.push_event(&event(1, "service.started"));
        store.show_status(SidecarState::Running, Ok(status_value(1)));

        let live_first = first_window.snapshot();
        let live_reopened = reopened_window.snapshot();
        assert_eq!(
            live_first, live_reopened,
            "first open and tray reopen must render the same live state"
        );
        assert_eq!(live_first.sidecar_line, "sidecar: 运行中");
        assert!(live_first.status_line.contains("版本 0.1.0-internal.2"));
        assert!(live_first.status_line.contains("pid 4242"));
        assert!(live_first.status_line.contains("活跃子进程 1"));
        assert!(live_first.status_line.contains("/opt/egomcp/bin/fakeego"));
        assert_eq!(live_first.events.len(), 1);
        assert!(live_first.events[0].contains("#1 service.started"));
        assert!(!live_first.sidecar_line.contains("启动中"));
    }

    #[test]
    fn events_are_retained_while_window_closed_and_across_reopen() {
        let store = SharedViewModel::new("托盘：已创建");
        let mut lifecycle = WindowLifecycle::new();
        assert!(lifecycle.wire_once());

        lifecycle.on_window_opened();
        store.push_event(&event(1, "service.started"));
        lifecycle.on_window_closed();

        // Sidecar events keep arriving while no window is open.
        store.push_event(&event(2, "child.started"));
        assert!(!lifecycle.is_window_open());

        lifecycle.on_window_opened();
        let reopened = store.snapshot();
        assert_eq!(reopened.events.len(), 2);
        assert!(reopened.events[0].contains("#1 service.started"));
        assert!(reopened.events[1].contains("#2 child.started"));

        // Retention is capped at the newest MAX_RETAINED_EVENTS entries.
        for seq in 3..=12 {
            store.push_event(&event(seq, "tick"));
        }
        let capped = store.snapshot();
        assert_eq!(capped.events.len(), MAX_RETAINED_EVENTS);
        assert!(capped.events.first().unwrap().contains("#5 tick"));
        assert!(capped.events.last().unwrap().contains("#12 tick"));
    }

    #[test]
    fn active_children_count_tracks_zero_one_zero() {
        let store = SharedViewModel::new("托盘：已创建");
        for (active, want) in [
            (0u64, "活跃子进程 0"),
            (1u64, "活跃子进程 1"),
            (0u64, "活跃子进程 0"),
        ] {
            store.show_status(SidecarState::Running, Ok(status_value(active)));
            let snap = store.snapshot();
            assert_eq!(snap.sidecar_line, "sidecar: 运行中");
            assert!(
                snap.status_line.contains(want),
                "active_children={active}: status_line = {:?}",
                snap.status_line
            );
        }
    }

    #[test]
    fn repeated_window_open_close_never_rewires() {
        let store = SharedViewModel::new("托盘：已创建");
        let mut lifecycle = WindowLifecycle::new();
        assert!(lifecycle.wire_once(), "initial startup wires once");
        assert!(!lifecycle.wire_once(), "second wiring claim is rejected");

        for cycle in 0..10u64 {
            lifecycle.on_window_opened();
            assert!(lifecycle.is_window_open());
            store.push_event(&event(cycle + 1, "show"));
            lifecycle.on_window_closed();
            assert!(!lifecycle.is_window_open());
            assert_eq!(lifecycle.wire_calls(), 1);
            assert!(
                !lifecycle.wire_once(),
                "reopening the window must not create another subscription"
            );
        }

        assert_eq!(lifecycle.wire_calls(), 1);
        assert_eq!(lifecycle.open_count(), 10);
        assert_eq!(lifecycle.close_count(), 10);
        let snap = store.snapshot();
        assert_eq!(snap.events.len(), MAX_RETAINED_EVENTS);
        assert!(snap.events.last().unwrap().contains("#10 show"));
    }

    #[test]
    fn stopped_sidecar_state_shows_reason() {
        let store = SharedViewModel::new("托盘：已创建");
        store.show_status(SidecarState::Running, Ok(status_value(0)));
        store.show_status(
            SidecarState::Stopped {
                reason: "sidecar exited (exit status: 1)".into(),
            },
            Err(SidecarError::NotRunning),
        );
        let snap = store.snapshot();
        assert!(snap.sidecar_line.contains("已停止"));
        assert!(snap.sidecar_line.contains("exit status: 1"));
        assert!(snap.status_line.contains("重新启动应用"));
    }
}