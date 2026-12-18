//! S1 prototype: GPUI window + system tray + sidecar NDJSON round-trip and
//! process lifecycle. Built on macOS and Windows.
//!
//! Behaviour implemented here:
//! - The window shows live sidecar status (queried over IPC) and the latest
//!   sidecar events. One persistent `AppView` entity, bound to a shared
//!   `SharedViewModel`, is mounted by the first window and by every window
//!   reopened from the tray, so both always render the same live state.
//! - Closing the window keeps the app and sidecar alive (QuitMode::Explicit);
//!   the tray menu "显示窗口" reopens the window with the same wired view,
//!   "退出" stops the sidecar (system.shutdown, then force kill after 3s) and
//!   quits.
//! - Sidecar event forwarding and status polling are wired exactly once for
//!   the lifetime of the app (`WindowLifecycle::wire_once`); opening/closing
//!   windows repeatedly never creates duplicate subscriptions.
//! - If the GUI process dies, the sidecar notices stdin EOF and exits on its
//!   own (verified by the Go sidecar tests).
//! - If the sidecar dies, the next status refresh shows 已停止 with the reason.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Entity, Global, QuitMode, Render, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, prelude::*, px, rgb, size,
};
use gpui_platform::application;
use serde_json::json;
use tray_icon::TrayIcon;
use tray_icon::menu::{Menu, MenuEvent, MenuItem as TrayMenuItem, PredefinedMenuItem};
use tray_icon::TrayIconBuilder;

use crate::instance::SingleInstance;
use crate::ipc::Event;
use crate::sidecar::{Sidecar, SidecarConfig, SidecarError, SidecarState};
use crate::sidecar_slot::SidecarSlot;
use crate::tray_protocol::{MENU_ID_QUIT, MENU_ID_SHOW, TrayCommand, parse_menu_id};
use crate::ui_model::{SharedViewModel, WindowLifecycle};

const STATUS_REFRESH_INTERVAL: Duration = Duration::from_millis(1500);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

struct AppState {
    sidecar: Arc<SidecarSlot>,
    view: Entity<AppView>,
}
impl Global for AppState {}

struct InstanceGuard {
    _lock: SingleInstance,
}
impl Global for InstanceGuard {}

struct WindowRegistry {
    handle: Option<WindowHandle<AppView>>,
    lifecycle: WindowLifecycle,
}
impl Global for WindowRegistry {}

impl WindowRegistry {
    fn record_closed(&mut self) {
        self.handle = None;
        self.lifecycle.on_window_closed();
    }
}

struct TrayHolder {
    tray: Option<TrayIcon>,
}
impl Global for TrayHolder {}

struct QuitState {
    quitting: bool,
}
impl Global for QuitState {}

struct AppView {
    model: SharedViewModel,
    slot: Arc<SidecarSlot>,
}

impl AppView {
    fn new(model: SharedViewModel, slot: Arc<SidecarSlot>) -> Self {
        Self { model, slot }
    }

    fn attach_events(&self, cx: &mut Context<Self>, sidecar: Arc<Sidecar>) {
        let Some(event_rx) = sidecar.take_events() else {
            return;
        };
        let (tx, rx) = async_channel::unbounded::<Event>();
        std::thread::spawn(move || {
            while let Ok(event) = event_rx.recv() {
                if tx.send_blocking(event).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    view.model.push_event(&event);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn restart_sidecar(&mut self, cx: &mut Context<Self>) {
        self.model.restarting();
        cx.notify();
        let slot = self.slot.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { slot.restart(SHUTDOWN_GRACE) })
                .await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok((_generation, next)) => {
                        let events_sidecar = next.clone();
                        view.attach_events(cx, events_sidecar);
                        view.model.restart_submitted();
                    }
                    Err(err) => view.model.restart_failed(&err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.model.snapshot();
        let sidecar_stopped = snap.sidecar_line.contains("已停止");
        let events_text: SharedString = if snap.events.is_empty() {
            "（暂无）".into()
        } else {
            snap.events.join("\n").into()
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .bg(rgb(0xf6f8fa))
            .p_5()
            .text_sm()
            .text_color(rgb(0x1f2328))
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("EgoLite MCP（S1 原型）"),
            )
            .child(
                div()
                    .text_color(rgb(0x57606a))
                    .child("关闭窗口后驻留系统托盘；托盘菜单“显示窗口”重新打开，“退出”停止 sidecar 并退出。"),
            )
            .child(
                div()
                    .mt_2()
                    .p_3()
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(0xd0d7de))
                    .rounded_md()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(snap.sidecar_line),
                    )
                    .child(div().mt_1().child(snap.status_line))
                    .child(
                        div()
                            .mt_1()
                            .text_color(rgb(0x57606a))
                            .child(snap.tray_line),
                    )
                    .when(sidecar_stopped, |el| {
                        el.child(
                            div()
                                .id("restart-sidecar")
                                .mt_2()
                                .px_3()
                                .py_1()
                                .bg(rgb(0x2563eb))
                                .text_color(rgb(0xffffff))
                                .rounded_md()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.restart_sidecar(cx)))
                                .child("重新启动服务"),
                        )
                    }),
            )
            .child(
                div()
                    .mt_2()
                    .p_3()
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(0xd0d7de))
                    .rounded_md()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("最近事件"),
                    )
                    .child(div().mt_1().child(events_text)),
            )
    }
}

pub fn run() {
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx: &mut App| {
            if let Err(err) = start(cx) {
                eprintln!("ego-lite-mcp-desktop: startup failed: {err}");
                cx.quit();
            }
        });
}

fn start(cx: &mut App) -> Result<(), String> {
    let lock_path = SingleInstance::default_lock_path();
    let instance = match SingleInstance::acquire(&lock_path) {
        Ok(lock) => lock,
        Err(err) => {
            eprintln!("ego-lite-mcp-desktop: {err}");
            cx.quit();
            return Ok(());
        }
    };
    cx.set_global(InstanceGuard { _lock: instance });

    let program = resolve_sidecar_program();
    eprintln!(
        "ego-lite-mcp-desktop: starting sidecar from {}",
        program.display()
    );
    let config = SidecarConfig::new(program);
    let sidecar = Arc::new(
        Sidecar::spawn(config.clone()).map_err(|e| format!("spawn sidecar: {e}"))?,
    );
    let slot = Arc::new(SidecarSlot::new(config, sidecar));

    let (command_tx, command_rx) = async_channel::unbounded::<TrayCommand>();
    let (tray, tray_line) = match build_tray(command_tx) {
        Ok(tray) => (Some(tray), "托盘：已创建（显示窗口 / 退出）".to_string()),
        Err(err) => {
            eprintln!("ego-lite-mcp-desktop: tray setup failed: {err}");
            (None, format!("托盘创建失败：{err}"))
        }
    };

    // Single shared model + single persistent view entity for the app's
    // lifetime. Windows mount this entity; updates mutate the shared model and
    // notify the entity, so first open and tray reopen show identical state.
    let model = SharedViewModel::new(tray_line);
    let view = cx.new(|_| AppView::new(model.clone(), slot.clone()));
    cx.set_global(AppState {
        sidecar: slot.clone(),
        view: view.clone(),
    });
    cx.set_global(WindowRegistry {
        handle: None,
        lifecycle: WindowLifecycle::new(),
    });
    cx.set_global(TrayHolder { tray });
    cx.set_global(QuitState { quitting: false });

    cx.on_window_closed(|cx, _window_id| {
        cx.global_mut::<WindowRegistry>().record_closed();
    })
    .detach();

    let command_rx_for_task = command_rx.clone();
    cx.spawn(async move |async_cx| {
        while let Ok(command) = command_rx_for_task.recv().await {
            async_cx.update(|cx| match command {
                TrayCommand::Show => show_window(cx),
                TrayCommand::Quit => begin_quit(cx),
            });
        }
    })
    .detach();

    // Wire sidecar events + status polling exactly once. Reopening windows
    // must never claim another wiring slot (regression: no duplicate
    // subscriptions after repeated open/close).
    if cx.global_mut::<WindowRegistry>().lifecycle.wire_once() {
        view.update(cx, |view, cx| {
            view.attach_events(cx, slot.current());
        });
        wire_status_loop(cx, slot.clone(), model, view);
    }
    show_window(cx);
    Ok(())
}

fn resolve_sidecar_program() -> PathBuf {
    if let Ok(path) = std::env::var("EGOMCP_BIN") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    let exe_name = if cfg!(windows) { "egomcp.exe" } else { "egomcp" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(exe_name);
            if sibling.is_file() {
                return sibling;
            }
            if cfg!(target_os = "macos") {
                let resource = dir.join("..").join("Resources").join(exe_name);
                if resource.is_file() {
                    return resource;
                }
            }
        }
    }
    PathBuf::from(exe_name)
}

fn build_tray(command_tx: async_channel::Sender<TrayCommand>) -> Result<TrayIcon, String> {
    let handler = Arc::new(move |event: MenuEvent| {
        if let Some(command) = parse_menu_id(&event.id.0) {
            let _ = command_tx.try_send(command);
        }
    });
    MenuEvent::set_event_handler(Some(handler));

    let show_item = TrayMenuItem::with_id(MENU_ID_SHOW, "显示窗口", true, None);
    let separator = PredefinedMenuItem::separator();
    let quit_item = TrayMenuItem::with_id(MENU_ID_QUIT, "退出", true, None);
    let menu = Menu::with_items(&[
        &show_item as &dyn tray_icon::menu::IsMenuItem,
        &separator,
        &quit_item,
    ])
    .map_err(|e| format!("menu: {e}"))?;
    let icon = build_tray_icon()?;
    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("EgoLite MCP")
        .with_icon(icon)
        .build()
        .map_err(|e| format!("tray: {e}"))
}

fn build_tray_icon() -> Result<tray_icon::Icon, String> {
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as i32 - 15;
            let dy = y as i32 - 15;
            if dx * dx + dy * dy > 14 * 14 {
                continue;
            }
            let off = ((y * SIZE + x) * 4) as usize;
            let letter = (9..=22).contains(&x) && (8..=11).contains(&y)
                || (9..=12).contains(&x) && (8..=23).contains(&y)
                || (19..=22).contains(&x) && (8..=23).contains(&y)
                || (9..=22).contains(&x) && (20..=23).contains(&y);
            let color: [u8; 4] = if letter {
                [255, 255, 255, 255]
            } else {
                [37, 99, 235, 255]
            };
            rgba[off..off + 4].copy_from_slice(&color);
        }
    }
    tray_icon::Icon::from_rgba(rgba, SIZE, SIZE).map_err(|e| format!("icon: {e:?}"))
}

fn wire_status_loop(
    cx: &mut App,
    slot: Arc<SidecarSlot>,
    model: SharedViewModel,
    view: Entity<AppView>,
) {
    cx.spawn(async move |async_cx| {
        loop {
            let sidecar = slot.current();
            let state_before = sidecar.state();
            let result = if matches!(state_before, SidecarState::Running) {
                let sidecar_bg = sidecar.clone();
                async_cx
                    .background_executor()
                    .spawn(async move { sidecar_bg.request("system.status", json!({})) })
                    .await
            } else {
                Err(SidecarError::NotRunning)
            };
            let state_after = sidecar.state();
            async_cx.update(|cx| {
                model.show_status(state_after, result);
                view.update(cx, |_view, cx| cx.notify());
            });
            async_cx
                .background_executor()
                .timer(STATUS_REFRESH_INTERVAL)
                .await;
        }
    })
    .detach();
}

fn show_window(cx: &mut App) {
    let existing = cx.global::<WindowRegistry>().handle;
    if let Some(handle) = existing {
        if handle
            .update(cx, |_view, window, _cx| {
                window.activate_window();
            })
            .is_ok()
        {
            cx.activate(true);
            return;
        }
    }

    // Mount the single persistent AppView entity created and wired in
    // `start()`. Never construct a fresh, unwired AppView here: doing so was
    // the S1 defect where the window stayed on the initial placeholder state.
    let view = cx.global::<AppState>().view.clone();
    cx.global_mut::<WindowRegistry>().lifecycle.on_window_opened();
    let bounds = Bounds::centered(None, size(px(760.0), px(460.0)), cx);
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("EgoLite MCP".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |_window, _cx| view,
    );
    cx.spawn(async move |async_cx| match opening.await {
        Ok(handle) => async_cx.update(|cx| {
            cx.global_mut::<WindowRegistry>().handle = Some(handle);
        }),
        Err(err) => {
            eprintln!("ego-lite-mcp-desktop: failed to open window: {err:#}");
            async_cx.update(|cx| cx.global_mut::<WindowRegistry>().record_closed());
        }
    })
    .detach();
    cx.activate(true);
}

fn begin_quit(cx: &mut App) {
    if cx.global_mut::<QuitState>().quitting {
        return;
    }
    cx.global_mut::<QuitState>().quitting = true;
    let slot = cx.global::<AppState>().sidecar.clone();
    let (done_tx, done_rx) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        slot.current().shutdown(SHUTDOWN_GRACE);
        let _ = done_tx.send_blocking(());
    });
    cx.spawn(async move |async_cx| {
        let _ = done_rx.recv().await;
        async_cx.update(|cx| {
            if let Some(holder) = cx.try_global::<TrayHolder>() {
                if let Some(tray) = &holder.tray {
                    let _ = tray.set_visible(false);
                }
            }
            cx.quit();
        });
    })
    .detach();
}