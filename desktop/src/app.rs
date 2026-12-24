//! GPUI desktop management app (Tasks 16–17).
//!
//! - One persistent `AppView` entity is mounted by the first window and every
//!   window reopened from the tray; it renders the four management workspaces
//!   (概览 / API Key / 监听与数据 / 活动历史与会话) from a shared `AppModel`.
//! - Every workspace action sends real IPC requests to the Go sidecar through
//!   `SidecarSlot` and applies the result to the model, displaying success or
//!   error results in the UI.
//! - Closing the window keeps the app and sidecar alive; the tray reopens the
//!   same view; Quit shuts the sidecar down (system.shutdown -> wait -> kill).
//! - A single-instance PID lock prevents a second desktop instance from
//!   spawning another sidecar.
//! - If the sidecar exits, the UI shows the stopped reason and offers
//!   "重新启动服务", which spawns a fresh sidecar with the saved config and
//!   re-attaches event forwarding.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle, Global,
    KeyDownEvent, Pixels, Point, QuitMode, Render, ScrollHandle, ShapedLine, Subscription, Task,
    TextRun, TitlebarOptions, UTF16Selection, Window, WindowAppearance, WindowBounds, WindowHandle,
    WindowId, WindowOptions, div, point, prelude::*, px, rgb, size,
};
use crate::text_edit::{self, FieldEdit};
use gpui_platform::application;
use serde_json::json;
use tray_icon::TrayIcon;
use tray_icon::menu::{Menu, MenuEvent, MenuItem as TrayMenuItem, PredefinedMenuItem};
use tray_icon::TrayIconBuilder;

use crate::instance::SingleInstance;
use crate::ipc::Event;
use crate::model::{
    AdvancedCap, AppModel, FrpAddressField, FrpConfirm, FrpFormError, FrpTabs, ProfileField,
    RequestSpec, TextFieldId, Workspace,
};
use crate::notifications::{NotificationCenter, NotificationLevel};
use crate::sidecar::{Sidecar, SidecarConfig, SidecarError, SidecarState};
use crate::sidecar_slot::SidecarSlot;
use crate::theme::{self, SystemAppearance, Theme, ThemeMode, ThemePreference, ThemeState};
use crate::tray_protocol::{MENU_ID_QUIT, MENU_ID_SHOW, TrayCommand, parse_menu_id};
use crate::ui_model::WindowLifecycle;
use crate::ui_prefs::{self, UiPrefs};
use crate::views;

const STATUS_REFRESH_INTERVAL: Duration = Duration::from_millis(1500);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

pub(crate) type SharedAppModel = Rc<RefCell<AppModel>>;

fn next_frp_tab(tab: FrpTabs, delta: i32) -> FrpTabs {
    let tabs = FrpTabs::ALL;
    let index = tabs.iter().position(|item| *item == tab).unwrap_or(0) as i32;
    let len = tabs.len() as i32;
    tabs[((index + delta).rem_euclid(len)) as usize]
}

fn edit_platform() -> text_edit::EditPlatform {
    #[cfg(target_os = "windows")]
    {
        text_edit::EditPlatform::Windows
    }
    #[cfg(not(target_os = "windows"))]
    {
        text_edit::EditPlatform::MacOs
    }
}

const TEXT_FIELDS: [TextFieldId; 25] = [
    TextFieldId::KeyName,
    TextFieldId::KeyProfile,
    TextFieldId::KeyDomains,
    TextFieldId::KeyEditProfile,
    TextFieldId::KeyEditDomains,
    TextFieldId::SettingsHost,
    TextFieldId::SettingsPort,
    TextFieldId::SettingsExternalUrl,
    TextFieldId::SettingsRetention,
    TextFieldId::SettingsUploadRoots,
    TextFieldId::SettingsDownloadRoot,
    TextFieldId::SettingsMaxUpload,
    TextFieldId::SettingsMaxDownloadFile,
    TextFieldId::SettingsMaxDownloadSession,
    TextFieldId::SettingsAllowedHosts,
    TextFieldId::SettingsAllowedOrigins,
    TextFieldId::AuditTool,
    TextFieldId::AuditKeyId,
    TextFieldId::AuditSessionId,
    TextFieldId::FrpListenHost,
    TextFieldId::FrpListenPort,
    TextFieldId::FrpProxyBindHost,
    TextFieldId::FrpAllowedPorts,
    TextFieldId::FrpHttpPort,
    TextFieldId::FrpHttpsPort,
];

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

/// Saved list position for returning from session detail. The target row's
/// bounds are re-checked against the current layout (including any global
/// banners that shrink the scroll viewport) before the reveal is applied.
#[derive(Clone)]
struct PendingRowReveal {
    row_id: String,
    saved_y: f32,
    old_scroll_top: f32,
    old_scroll_height: f32,
    saved_max_y: f32,
    applied: bool,
    attempts: u8,
}

/// Confirmation required before closing or recovering a session from the
/// detail action bar (design: 二次确认).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SessionConfirmAction {
    Close,
    Recover,
}

impl SessionConfirmAction {
    #[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            SessionConfirmAction::Close => "close",
            SessionConfirmAction::Recover => "recover",
        }
    }
}

/// Narrow-window session detail overlays opened from the context summary bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SessionOverlay {
    Info,
    Preview,
}

/// Keyboard focus targets inside the Tunnel workspace that keep explicit
/// focus handles (page tabs and the two history collapse entries).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FrpFocusTarget {
    Tab(FrpTabs),
    ServicesHistory,
    ClientsHistory,
}

impl SessionOverlay {
    #[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            SessionOverlay::Info => "info",
            SessionOverlay::Preview => "preview",
        }
    }
}

/// Identifies any editable single-line input across the app: one of the 25
/// named text fields or one cell of an FRP external-address row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FieldRef {
    Text(TextFieldId),
    FrpAddress { index: usize, field: FrpAddressField },
}

impl FieldRef {
    #[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
    pub(crate) fn key(self) -> String {
        match self {
            FieldRef::Text(id) => id.key().to_string(),
            FieldRef::FrpAddress { index, field } => {
                format!("frp-address-{}-{index}", field.key())
            }
        }
    }
}

/// Painted insertion-caret width in logical pixels. This is a paint-only
/// metric: click positioning uses the full field geometry and the IME
/// candidate anchor uses `FieldGeometry::bounds_for_byte_range`.
pub(crate) const TEXT_CARET_PAINT_WIDTH: f32 = 1.0;
/// Painted insertion-caret height as a fraction of the shaped text line height.
pub(crate) const TEXT_CARET_PAINT_HEIGHT_RATIO: f32 = 0.75;

/// Compute the painted insertion-caret rectangle from the shaped line height
/// and insertion point. Kept separate from click hit-testing and IME candidate
/// anchoring so changing its visual size cannot move either of those.
pub(crate) fn caret_paint_bounds(
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    cursor_left: Pixels,
) -> Bounds<Pixels> {
    let width = px(TEXT_CARET_PAINT_WIDTH);
    let x = cursor_left.clamp(bounds.left(), (bounds.right() - width).max(bounds.left()));
    let line_height = if line_height > px(0.0) {
        line_height
    } else {
        bounds.size.height
    };
    let caret_height = (line_height * TEXT_CARET_PAINT_HEIGHT_RATIO).min(bounds.size.height);
    let top = bounds.top() + (bounds.size.height - caret_height) / 2.0;
    Bounds::new(point(x, top), size(width, caret_height))
}

/// Painted geometry of one text input, refreshed on every paint.
#[derive(Clone)]
pub(crate) struct FieldGeometry {
    /// Shaped display text (placeholder when the value is empty).
    pub(crate) line: ShapedLine,
    /// Bounds of the visible text content area (inside the input padding).
    pub(crate) bounds: Bounds<Pixels>,
    /// Model value at the time `line` was shaped.
    pub(crate) value: String,
    /// Horizontal scroll offset applied to the single-line text in `bounds`.
    pub(crate) scroll_x: Pixels,
    /// Shaped text line height, used only for painted caret geometry.
    pub(crate) line_height: Pixels,
    /// Shaping inputs from the last paint, used to re-shape restored text
    /// when a click cancels an unconfirmed IME pre-edit.
    pub(crate) font_size: Pixels,
    pub(crate) run: TextRun,
}

impl FieldGeometry {
    /// Clamp a byte range's horizontal extent into the visible viewport,
    /// applying the current horizontal scroll offset. The result spans the
    /// full text-line height and is the IME candidate-window anchor; it is
    /// independent of the painted caret width/height.
    pub(crate) fn bounds_for_byte_range(
        &self,
        range: Range<usize>,
        element_bounds: Bounds<Pixels>,
    ) -> Bounds<Pixels> {
        let left = (element_bounds.left() + self.line.x_for_index(range.start) - self.scroll_x)
            .clamp(element_bounds.left(), element_bounds.right());
        let right = (element_bounds.left() + self.line.x_for_index(range.end) - self.scroll_x)
            .clamp(element_bounds.left(), element_bounds.right());
        let (start_x, end_x) = if left <= right {
            (left, right)
        } else {
            (right, left)
        };
        Bounds::from_corners(
            point(start_x, element_bounds.top()),
            point(end_x, element_bounds.bottom()),
        )
    }

    /// Painted caret rectangle for `cursor_byte`, using the shared paint-only
    /// sizing rules (1 logical px wide, 75% of line height, vertically centered).
    pub(crate) fn caret_paint_bounds(
        &self,
        cursor_byte: usize,
        element_bounds: Bounds<Pixels>,
    ) -> Bounds<Pixels> {
        let cursor_left = element_bounds.left() + self.line.x_for_index(cursor_byte) - self.scroll_x;
        caret_paint_bounds(element_bounds, self.line_height, cursor_left)
    }

    /// Map a window-space point inside the input to a UTF-8 byte offset.
    /// Uses the full field geometry and is independent of the painted caret
    /// width and height.
    pub(crate) fn byte_index_for_point(&self, value: &str, position: Point<Pixels>) -> Option<usize> {
        if value.is_empty() {
            return Some(0);
        }
        let x = position.x - self.bounds.left() + self.scroll_x;
        let index = self.line.closest_index_for_x(x);
        Some(text_edit::clamp_boundary(value, index))
    }
}

#[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
fn bounds_json(bounds: Bounds<Pixels>) -> serde_json::Value {
    json!({
        "left": bounds.left().as_f32(),
        "top": bounds.top().as_f32(),
        "right": bounds.right().as_f32(),
        "bottom": bounds.bottom().as_f32(),
        "width": bounds.size.width.as_f32(),
        "height": bounds.size.height.as_f32(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Char,
    Segment { anchor_start: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragEdge {
    Inside,
    Left,
    Right,
}

struct TextDragState {
    field: FieldRef,
    mode: DragMode,
    progress: usize,
    edge: DragEdge,
    auto_scroll_epoch: u64,
    auto_scroll_task: Option<Task<()>>,
}

pub(crate) struct AppView {
    pub(crate) model: SharedAppModel,
    pub(crate) slot: Arc<SidecarSlot>,
    pub(crate) focused_field: Option<TextFieldId>,
    pub(crate) frp_address_focused: Option<(usize, FrpAddressField)>,
    last_window_active: bool,
    frp_address_focus_handles: RefCell<HashMap<(usize, FrpAddressField), FocusHandle>>,
    frp_tab_focus_handles: HashMap<FrpTabs, FocusHandle>,
    frp_services_history_focus: FocusHandle,
    frp_clients_history_focus: FocusHandle,
    frp_tab_stop_tab: Option<FrpTabs>,
    pub(crate) frp_focused: Option<FrpFocusTarget>,
    root_focus: FocusHandle,
    profile_dialog_return_focus: Option<TextFieldId>,
    profile_field_bounds: Rc<RefCell<HashMap<ProfileField, Bounds<gpui::Pixels>>>>,
    profile_dropdown_bounds: Rc<RefCell<HashMap<ProfileField, Bounds<gpui::Pixels>>>>,
    profile_overlay_notify_pending: bool,
    /// Last painted bounds of the settings listen-address control and its
    /// dropdown overlay (tracked in all builds for anchoring/outside clicks).
    settings_host_anchor_bounds: Rc<RefCell<Option<Bounds<gpui::Pixels>>>>,
    settings_host_dropdown_bounds: Rc<RefCell<Option<Bounds<gpui::Pixels>>>>,
    /// Model-side whole-box select-all flag captured when custom listen-host
    /// IME composition begins, restored together with the composition snapshot
    /// on cancel.
    host_select_all_before_composition: Option<bool>,
    /// True after an explicit Cmd/Ctrl+A in the custom listen-host input:
    /// the model keeps `host_select_all` set, but the whole-box accent is
    /// replaced by the shared inline selection highlight.
    pub(crate) host_select_all_inline: bool,
    field_focus: HashMap<TextFieldId, FocusHandle>,
    /// Caret / selection / IME composition state for text inputs.
    pub(crate) field_edits: HashMap<FieldRef, FieldEdit>,
    /// Last shaped line and bounds of each text input, used for click-to-carets
    /// and IME candidate-window positioning.
    pub(crate) field_geometries: HashMap<FieldRef, FieldGeometry>,
    /// Fake-clock-compatible instant used as the zero point for caret blink
    /// timestamps (`Duration` since this origin is passed to the pure blink
    /// function).
    blink_origin: std::time::Instant,
    blink_reset_ms: u64,
    blink_epoch: u64,
    blink_timer_active: bool,
    blink_task: Option<Task<()>>,
    /// Whether the last painted frame drew the active field's caret.
    pub(crate) caret_visible: bool,
    drag: Option<TextDragState>,
    theme_state: ThemeState,
    appearance_sub: Option<Subscription>,
    appearance_window: Option<WindowId>,
    prefs_path: PathBuf,
    pub(crate) workspace_scroll: ScrollHandle,
    pub(crate) audit_scroll: ScrollHandle,
    /// Independent scroll container for the session-detail left content area
    /// (fixed viewport: only this area scrolls while the right column stays fixed).
    pub(crate) session_detail_scroll: ScrollHandle,
    /// Per-panel scroll handles for the Overview four-panel area. Tracked so
    /// the panels can paint soft edge fades only where more content exists.
    pub(crate) overview_sessions_scroll: ScrollHandle,
    pub(crate) overview_approvals_scroll: ScrollHandle,
    pub(crate) overview_recent_scroll: ScrollHandle,
    pub(crate) overview_clients_scroll: ScrollHandle,
    pub(crate) session_confirm: Option<SessionConfirmAction>,
    pub(crate) session_overlay: Option<SessionOverlay>,
    /// Expanded long-text sections in request record details, keyed by
    /// `"{row_id}:{field}"`.
    pub(crate) audit_detail_expanded: Rc<RefCell<HashSet<String>>>,
    audit_row_focus: Rc<RefCell<HashMap<String, FocusHandle>>>,
    pub(crate) notifications_open: bool,
    pub(crate) notification_filter: Option<NotificationLevel>,
    saved_notification_revision: u64,
    notifications_path: PathBuf,
    pub(crate) audit_status_menu_open: bool,
    pub(crate) audit_decision_menu_open: bool,
    /// Scheme-B (narrow) filter panel visibility.
    pub(crate) audit_filter_panel_open: bool,
    /// Last painted bounds of the History filter toolbar, used to anchor the
    /// scheme-B filter overlay panel below the toolbar.
    pub(crate) audit_toolbar_bounds: Rc<RefCell<Option<Bounds<gpui::Pixels>>>>,
    /// Painted bounds of History session rows (keyed by session id), tracked
    /// in all builds so returning from detail can keep the target row visible.
    session_row_bounds: Rc<RefCell<HashMap<String, Bounds<gpui::Pixels>>>>,
    pending_row_reveal: Option<PendingRowReveal>,
    #[cfg(feature = "acceptance")]
    pub(crate) control_bounds: Rc<RefCell<HashMap<String, Bounds<gpui::Pixels>>>>,
    /// Acceptance-only metadata map for icon buttons: control id → label used
    /// for both tooltip and aria-label.
    #[cfg(feature = "acceptance")]
    pub(crate) icon_hints: Rc<RefCell<HashMap<String, String>>>,
    #[cfg(feature = "acceptance")]
    simulated_system_appearance: Option<SystemAppearance>,
    #[cfg(feature = "acceptance")]
    simulated_window_active: bool,
    #[cfg(feature = "acceptance")]
    pub(crate) appearance_notifications: u64,
    #[cfg(feature = "acceptance")]
    pub(crate) render_count: u64,
    #[cfg(feature = "acceptance")]
    pub(crate) drag_events: Vec<serde_json::Value>,
    /// Fixture acceptance mode: requests are recorded in the model request
    /// log but not dispatched to the dummy sidecar, so tests can respond
    /// deterministically via the driver.
    #[cfg(feature = "acceptance")]
    pub(crate) fixture_no_dispatch: bool,
}

fn map_gpui_appearance(appearance: WindowAppearance) -> SystemAppearance {
    match appearance {
        WindowAppearance::Light => SystemAppearance::Light,
        WindowAppearance::VibrantLight => SystemAppearance::VibrantLight,
        WindowAppearance::Dark => SystemAppearance::Dark,
        WindowAppearance::VibrantDark => SystemAppearance::VibrantDark,
    }
}

fn appearance_for_mode(mode: ThemeMode) -> SystemAppearance {
    match mode {
        ThemeMode::Light => SystemAppearance::Light,
        ThemeMode::Dark => SystemAppearance::Dark,
    }
}

impl AppView {
    pub(crate) fn new(cx: &mut Context<Self>, model: SharedAppModel, slot: Arc<SidecarSlot>) -> Self {
        let prefs_path = ui_prefs::default_path();
        let prefs = UiPrefs::load(&prefs_path);
        let blink_origin = cx.background_executor().now();
        let mut field_focus = HashMap::new();
        for id in TEXT_FIELDS {
            field_focus.insert(id, cx.focus_handle().tab_stop(true));
        }
        let frp_address_focus_handles = RefCell::new(HashMap::new());
        let mut frp_tab_focus_handles = HashMap::new();
        for tab in FrpTabs::ALL {
            let tab_stop = tab == FrpTabs::Services;
            frp_tab_focus_handles.insert(tab, cx.focus_handle().tab_stop(tab_stop));
        }
        Self {
            model,
            slot,
            focused_field: None,
            frp_address_focused: None,
            last_window_active: false,
            frp_address_focus_handles,
            frp_tab_focus_handles,
            frp_services_history_focus: cx.focus_handle().tab_stop(true),
            frp_clients_history_focus: cx.focus_handle().tab_stop(true),
            frp_tab_stop_tab: Some(FrpTabs::Services),
            frp_focused: None,
            root_focus: cx.focus_handle(),
            profile_dialog_return_focus: None,
            profile_field_bounds: Rc::new(RefCell::new(HashMap::new())),
            profile_dropdown_bounds: Rc::new(RefCell::new(HashMap::new())),
            profile_overlay_notify_pending: false,
            settings_host_anchor_bounds: Rc::new(RefCell::new(None)),
            settings_host_dropdown_bounds: Rc::new(RefCell::new(None)),
            host_select_all_before_composition: None,
            host_select_all_inline: false,
            field_focus,
            field_edits: HashMap::new(),
            field_geometries: HashMap::new(),
            blink_origin,
            blink_reset_ms: 0,
            blink_epoch: 0,
            blink_timer_active: false,
            blink_task: None,
            caret_visible: false,
            drag: None,
            theme_state: ThemeState::new(prefs.theme, SystemAppearance::Light),
            appearance_sub: None,
            appearance_window: None,
            prefs_path,
            workspace_scroll: ScrollHandle::new(),
            audit_scroll: ScrollHandle::new(),
            session_detail_scroll: ScrollHandle::new(),
            overview_sessions_scroll: ScrollHandle::new(),
            overview_approvals_scroll: ScrollHandle::new(),
            overview_recent_scroll: ScrollHandle::new(),
            overview_clients_scroll: ScrollHandle::new(),
            session_confirm: None,
            session_overlay: None,
            audit_detail_expanded: Rc::new(RefCell::new(HashSet::new())),
            audit_row_focus: Rc::new(RefCell::new(HashMap::new())),
            notifications_open: false,
            notification_filter: None,
            saved_notification_revision: 0,
            notifications_path: crate::notifications::default_path(),
            audit_status_menu_open: false,
            audit_decision_menu_open: false,
            audit_filter_panel_open: false,
            audit_toolbar_bounds: Rc::new(RefCell::new(None)),
            session_row_bounds: Rc::new(RefCell::new(HashMap::new())),
            pending_row_reveal: None,
            #[cfg(feature = "acceptance")]
            control_bounds: Rc::new(RefCell::new(HashMap::new())),
            #[cfg(feature = "acceptance")]
            icon_hints: Rc::new(RefCell::new(HashMap::new())),
            #[cfg(feature = "acceptance")]
            simulated_system_appearance: None,
            #[cfg(feature = "acceptance")]
            simulated_window_active: true,
            #[cfg(feature = "acceptance")]
            appearance_notifications: 0,
            #[cfg(feature = "acceptance")]
            render_count: 0,
            #[cfg(feature = "acceptance")]
            drag_events: Vec::new(),
            #[cfg(feature = "acceptance")]
            fixture_no_dispatch: false,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn theme(&self) -> &Theme {
        &self.theme_state.theme
    }

    pub(crate) fn theme_preference(&self) -> ThemePreference {
        self.theme_state.preference
    }

    #[cfg(feature = "acceptance")]
    pub(crate) fn appearance_observer_registered(&self) -> bool {
        self.appearance_sub.is_some()
    }

    /// Custom titlebar drag / double-click handler used by the macOS sidebar
    /// and page-header hot zones. Acceptance builds record the event instead
    /// of invoking AppKit drag/zoom on simulated mouse events.
    #[cfg(target_os = "macos")]
    pub(crate) fn window_drag_mouse_down(
        &mut self,
        region: &'static str,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        #[cfg(feature = "acceptance")]
        {
            let action = if event.click_count >= 2 {
                "titlebar_double_click"
            } else {
                "start_window_move"
            };
            self.drag_events.push(json!({
                "region": region,
                "click_count": event.click_count,
                "action": action,
            }));
            let _ = window;
            cx.notify();
        }
        #[cfg(not(feature = "acceptance"))]
        {
            let _ = (region, cx);
            if event.click_count >= 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        }
    }

    #[allow(dead_code)]
    pub(crate) fn theme_mode(&self) -> ThemeMode {
        self.theme_state.mode()
    }

    #[allow(dead_code)]
    pub(crate) fn system_mode(&self) -> ThemeMode {
        self.theme_state.system_mode
    }

    /// Record the tooltip/aria label of an icon-only action button for
    /// acceptance assertions (no-op in production builds).
    pub(crate) fn record_icon_hint(
        &self,
        #[cfg_attr(not(feature = "acceptance"), allow(unused_variables))] id: &str,
        #[cfg_attr(not(feature = "acceptance"), allow(unused_variables))] label: &str,
    ) {
        #[cfg(feature = "acceptance")]
        {
            self.icon_hints
                .borrow_mut()
                .insert(id.to_string(), label.to_string());
        }
    }

    /// Record the painted bounds of a named control in acceptance builds.
    /// Production builds return the element unchanged.
    pub(crate) fn record_control(
        &self,
        id: impl Into<String>,
        element: impl IntoElement,
    ) -> impl IntoElement {
        self.record_control_inner(id, element, false)
    }

    /// Record a control that must keep `flex_none` in its parent layout.
    pub(crate) fn record_control_flex_none(
        &self,
        id: impl Into<String>,
        element: impl IntoElement,
    ) -> impl IntoElement {
        self.record_control_inner(id, element, true)
    }

    /// Record a control's child bounds inside a caller-supplied layout wrapper
    /// (kept identical in production and acceptance builds).
    pub(crate) fn record_control_in_wrapper(
        &self,
        #[cfg_attr(not(feature = "acceptance"), allow(unused_variables))]
        id: impl Into<String>,
        wrapper: gpui::Div,
        element: impl IntoElement,
    ) -> impl IntoElement {
        #[cfg(feature = "acceptance")]
        {
            let id = id.into();
            let controls = self.control_bounds.clone();
            wrapper
                .on_children_prepainted(move |children, _window, _cx| {
                    if let Some(bounds) = children.first() {
                        controls.borrow_mut().insert(id.clone(), *bounds);
                    }
                })
                .child(element)
        }
        #[cfg(not(feature = "acceptance"))]
        {
            wrapper.child(element)
        }
    }

    fn record_control_inner(
        &self,
        #[cfg_attr(not(feature = "acceptance"), allow(unused_variables))]
        id: impl Into<String>,
        element: impl IntoElement,
        #[cfg_attr(not(feature = "acceptance"), allow(unused_variables))]
        flex_none: bool,
    ) -> impl IntoElement {
        #[cfg(feature = "acceptance")]
        {
            let id = id.into();
            let control_bounds = self.control_bounds.clone();
            let wrapper = if flex_none { div().flex_none() } else { div() };
            wrapper
                .on_children_prepainted(move |children, _window, _cx| {
                    if let Some(bounds) = children.first() {
                        control_bounds.borrow_mut().insert(id.clone(), *bounds);
                    }
                })
                .child(element)
        }
        #[cfg(not(feature = "acceptance"))]
        {
            element
        }
    }

    /// Record the painted bounds of a full History session card in all
    /// builds; acceptance builds also expose `session-row-<id>` via
    /// `control_bounds` for layout assertions.
    pub(crate) fn track_row_bounds(
        &self,
        session_id: &str,
        element: impl IntoElement,
    ) -> impl IntoElement {
        let key = session_id.to_string();
        let rows = self.session_row_bounds.clone();
        #[cfg(feature = "acceptance")]
        let controls = self.control_bounds.clone();
        #[cfg(feature = "acceptance")]
        let control_key = format!("session-row-{session_id}");
        div()
            .w_full()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(bounds) = children.first() {
                    rows.borrow_mut().insert(key.clone(), *bounds);
                    #[cfg(feature = "acceptance")]
                    controls.borrow_mut().insert(control_key.clone(), *bounds);
                }
            })
            .child(element)
    }

    fn observed_system_appearance(&self, appearance: SystemAppearance) -> SystemAppearance {
        #[cfg(feature = "acceptance")]
        if let Some(simulated) = self.simulated_system_appearance {
            return simulated;
        }
        appearance
    }

    /// System appearance callback path: updates only theme fields and never
    /// touches `AppModel` (drafts/filters/selections/dialog/countdown stay).
    pub(crate) fn apply_system_appearance(
        &mut self,
        appearance: SystemAppearance,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "acceptance")]
        {
            self.appearance_notifications += 1;
        }
        if self.theme_state.apply_system_appearance(appearance) {
            cx.notify();
        }
    }

    /// Shared window-appearance observer body. GPUI's `observe_window_appearance`
    /// subscription below calls this; the offscreen acceptance driver invokes
    /// the same handler because `VisualTestAppContext` does not deliver AppKit
    /// `viewDidChangeEffectiveAppearance` callbacks. Delivery of the real OS
    /// notification remains a separate manual/real-system item.
    fn on_window_appearance_observed(
        &mut self,
        appearance: SystemAppearance,
        cx: &mut Context<Self>,
    ) {
        self.apply_system_appearance(appearance, cx);
    }

    /// Test/acceptance hook: simulate a window appearance change through the
    /// observer callback path (state update, notification count and repaint),
    /// so the full appearance -> ThemeState -> render flow is exercised.
    #[allow(dead_code)]
    pub(crate) fn simulate_system_appearance(
        &mut self,
        appearance: SystemAppearance,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "acceptance")]
        {
            self.simulated_system_appearance = Some(appearance);
            self.on_window_appearance_observed(appearance, cx);
            cx.notify();
        }
        #[cfg(not(feature = "acceptance"))]
        self.on_window_appearance_observed(appearance, cx);
    }

    /// Acceptance-only switch for window activation state. The offscreen
    /// window is never active at the OS level, so this stands in for
    /// `Window::is_window_active()` in the acceptance build only.
    #[cfg(feature = "acceptance")]
    pub(crate) fn simulate_window_active(
        &mut self,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.simulated_window_active = active;
        self.sync_actual_focus(window, cx);
        cx.notify();
    }

    /// Change the persisted preference (跟随系统 / 浅色 / 深色). Forced themes
    /// on macOS also sync the native titlebar via `set_window_appearance`;
    /// Windows only updates content colors (GPUI's Windows override is a
    /// no-op, documented in docs/desktop-theme.md).
    pub(crate) fn set_theme_preference(
        &mut self,
        cx: &mut Context<Self>,
        preference: ThemePreference,
    ) {
        // macOS: sync the native titlebar first. Clearing the override
        // (System) must happen before reading the platform appearance back.
        #[cfg(target_os = "macos")]
        let forced_appearance = match preference {
            ThemePreference::System => None,
            ThemePreference::Light => Some(WindowAppearance::Light),
            ThemePreference::Dark => Some(WindowAppearance::Dark),
        };
        #[cfg(target_os = "macos")]
        cx.set_window_appearance(forced_appearance);

        let appearance = if preference == ThemePreference::System {
            self.observed_system_appearance(map_gpui_appearance(cx.window_appearance()))
        } else {
            // While a forced preference is active the platform value may
            // report the forced appearance; keep the tracked system mode.
            appearance_for_mode(self.theme_state.system_mode)
        };
        let changed = self.theme_state.set_preference(preference, appearance);
        let prefs = UiPrefs { theme: preference };
        if let Err(err) = prefs.save(&self.prefs_path) {
            eprintln!("ego-lite-mcp-desktop: save UI preference failed: {err}");
        }
        if changed {
            cx.notify();
        }
    }

    fn ensure_appearance_observer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let window_id = window.window_handle().window_id();
        if self.appearance_window == Some(window_id) {
            return;
        }
        self.appearance_window = Some(window_id);
        let appearance = self.observed_system_appearance(map_gpui_appearance(window.appearance()));
        self.theme_state.apply_system_appearance(appearance);
        self.appearance_sub = Some(cx.observe_window_appearance(window, |view, window, cx| {
            let appearance = view
                .observed_system_appearance(map_gpui_appearance(window.appearance()));
            view.on_window_appearance_observed(appearance, cx);
        }));
        #[cfg(target_os = "macos")]
        {
            let forced = match self.theme_state.preference {
                ThemePreference::System => None,
                ThemePreference::Light => Some(WindowAppearance::Light),
                ThemePreference::Dark => Some(WindowAppearance::Dark),
            };
            cx.set_window_appearance(forced);
        }
    }

    pub(crate) fn snapshot(&self) -> AppModel {
        self.model.borrow().clone()
    }

    /// Load persisted notification history once at startup (fixture/acceptance
    /// isolation is preserved because callers opt into this explicitly).
    pub(crate) fn load_persisted_notifications(&mut self, cx: &mut Context<Self>) {
        let loaded = NotificationCenter::load(&self.notifications_path);
        let has_items = !loaded.items.is_empty();
        let revision = {
            let mut model = self.model.borrow_mut();
            if has_items {
                model.notifications = loaded;
            }
            model.notifications.revision
        };
        self.saved_notification_revision = revision;
        if has_items {
            cx.notify();
        }
    }

    pub(crate) fn persist_notifications_if_needed(&mut self) {
        let (revision, snapshot) = {
            let model = self.model.borrow();
            (model.notifications.revision, model.notifications.clone())
        };
        if revision != self.saved_notification_revision {
            if let Err(err) = snapshot.save(&self.notifications_path) {
                eprintln!("ego-lite-mcp-desktop: save notifications failed: {err}");
            }
            self.saved_notification_revision = revision;
        }
    }

    pub(crate) fn toggle_notifications_drawer(&mut self, cx: &mut Context<Self>) {
        self.notifications_open = !self.notifications_open;
        cx.notify();
    }

    pub(crate) fn close_notifications_drawer(&mut self, cx: &mut Context<Self>) {
        self.notifications_open = false;
        cx.notify();
    }

    pub(crate) fn set_notification_filter(
        &mut self,
        cx: &mut Context<Self>,
        filter: Option<NotificationLevel>,
    ) {
        self.notification_filter = filter;
        cx.notify();
    }

    pub(crate) fn dismiss_notification(&mut self, cx: &mut Context<Self>, id: u64) {
        self.model.borrow_mut().notifications.dismiss(id);
        self.persist_notifications_if_needed();
        cx.notify();
    }

    pub(crate) fn mark_notification_read(&mut self, cx: &mut Context<Self>, id: u64) {
        self.model.borrow_mut().notifications.mark_read(id);
        self.persist_notifications_if_needed();
        cx.notify();
    }

    pub(crate) fn mark_all_notifications_read(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().notifications.mark_all_read();
        self.persist_notifications_if_needed();
        cx.notify();
    }

    pub(crate) fn clear_notifications(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().notifications.clear();
        self.persist_notifications_if_needed();
        cx.notify();
    }

    /// Lazily create/cache a focus handle for an audit request row so rows can
    /// be expanded/collapsed with Enter/Space and Esc.
    pub(crate) fn audit_row_focus(
        &self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if let Some(handle) = self.audit_row_focus.borrow().get(id) {
            return handle.clone();
        }
        let handle = cx.focus_handle();
        self.audit_row_focus
            .borrow_mut()
            .insert(id.to_string(), handle.clone());
        handle
    }

    pub(crate) fn field_focus(&self, id: TextFieldId) -> FocusHandle {
        self.field_focus.get(&id).cloned().expect("focus handle")
    }

    /// Record the painted bounds of a Profile input in all builds so the
    /// dropdown can be positioned as an overlay without shifting layout.
    pub(crate) fn track_profile_field_bounds(
        &self,
        field: ProfileField,
        element: impl IntoElement,
    ) -> impl IntoElement {
        let bounds = self.profile_field_bounds.clone();
        div()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(b) = children.first() {
                    bounds.borrow_mut().insert(field, *b);
                }
            })
            .child(element)
    }

    pub(crate) fn on_root_mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        // Copy the field out and drop the model borrow before the block:
        // an `if let` scrutinee borrow would otherwise stay alive while the
        // outside-click branch calls `borrow_mut()` below (panic).
        let profile_dropdown_field = self
            .model
            .borrow()
            .keys
            .profile_dropdown
            .as_ref()
            .map(|dd| dd.field);
        if let Some(field) = profile_dropdown_field {
            let in_field = self
                .profile_field_bounds
                .borrow()
                .get(&field)
                .is_some_and(|b| b.contains(&event.position));
            let in_panel = self
                .profile_dropdown_bounds
                .borrow()
                .get(&field)
                .is_some_and(|b| b.contains(&event.position));
            if !in_field && !in_panel {
                self.model.borrow_mut().keys.close_profile_dropdown();
                cx.notify();
            }
        }
        if self.model.borrow().settings.listen_host_dropdown_open {
            let in_field = self
                .settings_host_anchor_bounds
                .borrow()
                .is_some_and(|b| b.contains(&event.position));
            let in_panel = self
                .settings_host_dropdown_bounds
                .borrow()
                .is_some_and(|b| b.contains(&event.position));
            if !in_field && !in_panel {
                self.model
                    .borrow_mut()
                    .settings
                    .close_listen_host_dropdown();
                cx.notify();
            }
        }
    }

    /// Track the painted bounds of the settings listen-address control in all
    /// builds so its dropdown overlay can be anchored without shifting layout.
    pub(crate) fn track_settings_host_bounds(
        &self,
        element: impl IntoElement,
    ) -> impl IntoElement {
        let bounds = self.settings_host_anchor_bounds.clone();
        div()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(b) = children.first() {
                    *bounds.borrow_mut() = Some(*b);
                }
            })
            .child(element)
    }

    fn render_settings_host_dropdown_overlay(
        &mut self,
        model: &AppModel,
        theme: &Theme,
        cx: &mut Context<Self>,
        viewport_height: f32,
    ) -> Option<gpui::AnyElement> {
        if model.workspace != Workspace::Settings || !model.settings.listen_host_dropdown_open {
            return None;
        }
        let anchor = (*self.settings_host_anchor_bounds.borrow())?;
        let width = anchor.size.width.as_f32().max(220.0);
        let left = anchor.left().as_f32();
        let panel_estimate = 170.0;
        let below = anchor.bottom().as_f32() + 4.0;
        let top = if below + panel_estimate > viewport_height - 8.0 {
            (anchor.top().as_f32() - panel_estimate - 4.0).max(8.0)
        } else {
            below
        };
        let panel = views::settings::render_host_dropdown(self, model, theme, cx);
        let panel_bounds = self.settings_host_dropdown_bounds.clone();
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .on_children_prepainted(move |children, _window, _cx| {
                    if let Some(b) = children.first() {
                        *panel_bounds.borrow_mut() = Some(*b);
                    }
                })
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_profile_dropdown_overlay(
        &mut self,
        model: &AppModel,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if model.keys.profile_dialog.is_some() {
            return None;
        }
        let field = model.keys.profile_dropdown.as_ref()?.field;
        let field_bounds = self.profile_field_bounds.borrow().get(&field).copied()?;
        let width = field_bounds.size.width.as_f32().max(280.0);
        let left = field_bounds.left().as_f32();
        let top = field_bounds.bottom().as_f32() + 4.0;
        let dropdown_bounds = self.profile_dropdown_bounds.clone();
        let panel = views::profile_picker::dropdown_panel(self, model, theme, field, cx);
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .on_children_prepainted(move |children, _window, _cx| {
                    if let Some(b) = children.first() {
                        dropdown_bounds.borrow_mut().insert(field, *b);
                    }
                })
                .child(panel)
                .into_any_element(),
        )
    }

    pub(crate) fn active_field_ref(&self) -> Option<FieldRef> {
        if let Some((index, field)) = self.frp_address_focused {
            Some(FieldRef::FrpAddress { index, field })
        } else {
            self.focused_field.map(FieldRef::Text)
        }
    }

    pub(crate) fn field_ref_focus(&self, field: FieldRef) -> FocusHandle {
        match field {
            FieldRef::Text(id) => self.field_focus(id),
            FieldRef::FrpAddress { index, field } => self
                .frp_address_focus_handles
                .borrow()
                .get(&(index, field))
                .cloned()
                .unwrap_or_else(|| self.root_focus.clone()),
        }
    }

    pub(crate) fn field_ref_value(&self, field: FieldRef) -> String {
        match field {
            FieldRef::Text(id) => self.model.borrow().field_text(id),
            FieldRef::FrpAddress { index, field } => {
                self.model.borrow().frp.address_text(index, field)
            }
        }
    }

    pub(crate) fn field_edit(&self, field: FieldRef) -> Option<&FieldEdit> {
        self.field_edits.get(&field)
    }

    fn sync_field_edit(&mut self, field: FieldRef) {
        let value = self.field_ref_value(field);
        match self.field_edits.get_mut(&field) {
            Some(edit) => {
                edit.sync(&value);
            }
            None => {
                self.field_edits.insert(field, FieldEdit::new(&value));
            }
        }
    }

    fn sync_active_field_edit(&mut self) {
        if let Some(field) = self.active_field_ref() {
            self.sync_field_edit(field);
        }
    }

    /// End an active, unconfirmed IME composition on `field` by cancelling it:
    /// restore the pre-composition text and selection into both the edit state
    /// and the model buffer, clear the marked range, and notify the platform
    /// when the field is still focused. Explicitly committed candidates have
    /// already cleared the snapshot and are left untouched. Returns true when
    /// an active composition was cancelled.
    fn cancel_field_composition(&mut self, field: FieldRef, window: Option<&mut Window>) -> bool {
        let Some(snapshot) = self
            .field_edits
            .get_mut(&field)
            .and_then(FieldEdit::cancel_composition)
        else {
            return false;
        };
        let current = self.field_ref_value(field);
        if current != snapshot.text {
            self.replace_field_range_model(field, 0..current.len(), &snapshot.text);
        }
        if field == FieldRef::Text(TextFieldId::SettingsHost) {
            let select_all = self.host_select_all_before_composition.take().unwrap_or(false);
            let mut m = self.model.borrow_mut();
            m.settings.form.host_select_all = select_all;
            m.settings.form.host_cursor =
                text_edit::clamp_boundary(&snapshot.text, snapshot.selected_range.end);
        }
        if let Some(window) = window {
            self.notify_field_text_changed(field, window);
        }
        true
    }

    fn cancel_active_field_composition(&mut self, window: Option<&mut Window>) -> bool {
        let Some(field) = self.active_field_ref() else {
            return false;
        };
        self.cancel_field_composition(field, window)
    }

    fn window_is_active(&self, window: &Window) -> bool {
        #[cfg(feature = "acceptance")]
        {
            let _ = window;
            self.simulated_window_active
        }
        #[cfg(not(feature = "acceptance"))]
        {
            window.is_window_active()
        }
    }

    fn blink_eligible(&self, window: &Window) -> bool {
        self.window_is_active(window)
            && self
                .active_field_ref()
                .is_some_and(|field| self.field_ref_focus(field).is_focused(window))
    }

    /// Current blink brightness for the focused field at executor time `now`.
    pub(crate) fn caret_blink_bright_at(&self, now: std::time::Instant) -> bool {
        let now_ms = now
            .saturating_duration_since(self.blink_origin)
            .as_millis() as u64;
        text_edit::caret_blink_bright(self.blink_reset_ms, now_ms)
    }

    pub(crate) fn caret_should_paint_at(&self, window: &Window, now: std::time::Instant) -> bool {
        self.window_is_active(window) && self.caret_blink_bright_at(now)
    }

    fn stop_caret_blink(&mut self) {
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        self.blink_timer_active = false;
        self.blink_task = None;
        self.caret_visible = false;
    }

    /// Restart the bright half of the caret blink cycle and its single timer.
    /// Only call while the active input is focused and the window active;
    /// otherwise any timer is stopped.
    fn reset_caret_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.blink_eligible(window) {
            self.stop_caret_blink();
            return;
        }
        let now = cx.background_executor().now();
        self.blink_reset_ms = now
            .saturating_duration_since(self.blink_origin)
            .as_millis() as u64;
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        let epoch = self.blink_epoch;
        self.blink_timer_active = true;
        self.blink_task = None;
        let task = cx.spawn(async move |this, cx| {
            loop {
                let timer = cx
                    .background_executor()
                    .timer(Duration::from_millis(text_edit::CARET_BLINK_HALF_PERIOD_MS));
                timer.await;
                let keep = this.update_in(cx, |view, window, cx| {
                    view.on_caret_blink_timer(epoch, window, cx)
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        });
        self.blink_task = Some(task);
    }

    fn on_caret_blink_timer(
        &mut self,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.blink_epoch != epoch {
            return false;
        }
        if !self.blink_eligible(window) {
            // Do not drop `blink_task` from inside the task itself; clearing
            // the active flag lets the next sync/focus restart cleanly.
            self.blink_epoch = self.blink_epoch.wrapping_add(1);
            self.blink_timer_active = false;
            self.caret_visible = false;
            cx.notify();
            return false;
        }
        cx.notify();
        true
    }

    /// Reconcile the logical active field with the window's real keyboard
    /// focus. Clicking a non-input control (for example a History request row)
    /// moves keyboard focus without changing `focused_field`, so without this
    /// check the field kept its focus ring, composition underline, marked
    /// range and stale input-handler state.
    fn sync_actual_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let window_active = self.window_is_active(window);
        let activated = !self.last_window_active && window_active;
        let deactivated = self.last_window_active && !window_active;
        self.last_window_active = window_active;
        if let Some(drag_field) = self.drag.as_ref().map(|drag| drag.field) {
            let active_and_focused = self.active_field_ref() == Some(drag_field)
                && self.field_ref_focus(drag_field).is_focused(window);
            if deactivated || !active_and_focused {
                self.end_drag();
            }
        }
        let Some(field) = self.active_field_ref() else {
            if self.blink_timer_active || self.blink_task.is_some() {
                self.stop_caret_blink();
            } else {
                self.caret_visible = false;
            }
            return;
        };
        if !self.field_ref_focus(field).is_focused(window) {
            self.cancel_field_composition(field, Some(window));
            self.end_drag();
            match field {
                FieldRef::Text(id) => {
                    if self.focused_field == Some(id) {
                        self.focused_field = None;
                    }
                }
                FieldRef::FrpAddress { index, field } => {
                    if self.frp_address_focused == Some((index, field)) {
                        self.frp_address_focused = None;
                    }
                }
            }
            self.stop_caret_blink();
        } else if deactivated {
            // Losing window activation cancels unconfirmed composition; keep
            // the field focused so returning can continue from the restored
            // text and selection.
            self.cancel_field_composition(field, Some(window));
            self.end_drag();
            self.stop_caret_blink();
        } else if activated {
            self.reset_caret_blink(window, cx);
        } else if window_active {
            if !self.blink_timer_active {
                self.reset_caret_blink(window, cx);
            }
        } else if self.blink_timer_active || self.blink_task.is_some() {
            self.stop_caret_blink();
        } else {
            self.caret_visible = false;
        }
    }

    fn notify_field_text_changed(&self, field: FieldRef, window: &mut Window) {
        let focus = self.field_ref_focus(field);
        window.notify_text_input_changed(&focus);
    }

    fn notify_field_selection_changed(&self, field: FieldRef, window: &mut Window) {
        let focus = self.field_ref_focus(field);
        window.notify_text_selection_changed(&focus);
    }

    fn index_for_field_point(
        &self,
        field: FieldRef,
        position: Point<Pixels>,
        window: &Window,
    ) -> Option<usize> {
        let geometry = self.field_geometries.get(&field)?;
        let value = self.field_ref_value(field);
        if geometry.value == value {
            return geometry.byte_index_for_point(&value, position);
        }
        if value.is_empty() {
            return Some(0);
        }
        // A click that just cancelled an IME pre-edit still has the previous
        // paint's shaped line. Re-shape the restored text with the same style
        // and resolve the clicked byte against the current scroll offset so
        // this same click places the caret correctly.
        let mut run = geometry.run.clone();
        run.len = value.len();
        let line = window.text_system().shape_line(
            value.clone().into(),
            geometry.font_size,
            &[run],
            None,
        );
        let x = position.x - geometry.bounds.left() + geometry.scroll_x;
        let index = line.closest_index_for_x(x);
        Some(text_edit::clamp_boundary(&value, index))
    }

    /// Byte offset of the character glyph under `position` (used by
    /// double-click word selection). Unlike caret placement this chooses the
    /// glyph containing the horizontal point, not the nearest glyph boundary.
    fn char_start_for_field_point(
        &self,
        field: FieldRef,
        value: &str,
        position: Point<Pixels>,
        window: &Window,
    ) -> Option<usize> {
        if value.is_empty() {
            return Some(0);
        }
        let geometry = self.field_geometries.get(&field)?;
        let x = position.x - geometry.bounds.left() + geometry.scroll_x;
        let (boundary, boundary_x) = if geometry.value == value {
            let boundary =
                text_edit::clamp_boundary(value, geometry.line.closest_index_for_x(x));
            (boundary, geometry.line.x_for_index(boundary))
        } else {
            let mut run = geometry.run.clone();
            run.len = value.len();
            let line = window.text_system().shape_line(
                value.to_string().into(),
                geometry.font_size,
                &[run],
                None,
            );
            let boundary = text_edit::clamp_boundary(value, line.closest_index_for_x(x));
            (boundary, line.x_for_index(boundary))
        };
        if boundary >= value.len() {
            Some(text_edit::prev_boundary(value, value.len()))
        } else if x < boundary_x && boundary > 0 {
            Some(text_edit::prev_boundary(value, boundary))
        } else {
            Some(boundary)
        }
    }

    fn replace_field_range_model(
        &mut self,
        field: FieldRef,
        range: Range<usize>,
        replacement: &str,
    ) -> String {
        match field {
            FieldRef::Text(id) => {
                self.model
                    .borrow_mut()
                    .replace_field_range(id, range, replacement);
            }
            FieldRef::FrpAddress { index, field } => {
                self.model
                    .borrow_mut()
                    .frp
                    .replace_address_range(index, field, range, replacement);
            }
        }
        self.field_ref_value(field)
    }

    /// Replace the active text range (or an explicit range) and place the
    /// caret after the inserted text.
    fn replace_field_edit_range(
        &mut self,
        field: FieldRef,
        explicit_range: Option<Range<usize>>,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_field_edit(field);
        let Some(value_before) = self.field_edits.get(&field).map(|e| e.text.clone()) else {
            return;
        };
        let range = explicit_range
            .or_else(|| self.field_edits.get(&field).and_then(|e| e.marked_range.clone()))
            .or_else(|| self.field_edits.get(&field).map(|e| e.selected_range.clone()))
            .unwrap_or(value_before.len()..value_before.len());
        let range = text_edit::clamp_range(&value_before, range);
        let new_value = self.replace_field_range_model(field, range.clone(), replacement);
        let caret = (range.start + replacement.len()).min(new_value.len());
        if let Some(edit) = self.field_edits.get_mut(&field) {
            edit.text = new_value;
            edit.selected_range = caret..caret;
            edit.reversed = false;
            edit.clear_composition();
        }
        self.host_select_all_before_composition = None;
        self.notify_field_text_changed(field, window);
        self.reset_caret_blink(window, cx);
        cx.notify();
    }

    fn move_field_caret(
        &mut self,
        field: FieldRef,
        offset: usize,
        extend_selection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_field_edit(field);
        let before = self
            .field_edits
            .get(&field)
            .map(|edit| (edit.selected_range.clone(), edit.reversed));
        if let Some(edit) = self.field_edits.get_mut(&field) {
            if extend_selection {
                edit.select_to(offset);
            } else {
                edit.set_caret(offset);
            }
        }
        let after = self
            .field_edits
            .get(&field)
            .map(|edit| (edit.selected_range.clone(), edit.reversed));
        if field == FieldRef::Text(TextFieldId::SettingsHost) {
            let cursor = self
                .field_edits
                .get(&field)
                .map(FieldEdit::cursor_offset)
                .unwrap_or(offset);
            self.model
                .borrow_mut()
                .settings
                .form
                .set_listen_host_cursor(cursor);
        }
        if before != after {
            self.reset_caret_blink(window, cx);
        }
        self.notify_field_selection_changed(field, window);
        cx.notify();
    }

    fn handle_edit_key(
        &mut self,
        field: FieldRef,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        self.sync_field_edit(field);
        let Some((text_len, selected, cursor, has_selection, text)) =
            self.field_edits.get(&field).map(|e| {
                (
                    e.text.len(),
                    e.selected_range.clone(),
                    e.cursor_offset(),
                    !e.selected_range.is_empty(),
                    e.text.clone(),
                )
            })
        else {
            return false;
        };

        let action = text_edit::map_edit_key(
            edit_platform(),
            key,
            text_edit::EditModifiers {
                shift: modifiers.shift,
                control: modifiers.control,
                alt: modifiers.alt,
                platform: modifiers.platform,
            },
        );
        if let Some(action) = action {
            use text_edit::{Direction, EditAction, MoveKind};
            match action {
                EditAction::SelectAll => {
                    if let Some(edit) = self.field_edits.get_mut(&field) {
                        edit.select_all();
                    }
                    self.host_select_all_inline =
                        field == FieldRef::Text(TextFieldId::SettingsHost);
                    self.notify_field_selection_changed(field, window);
                    self.reset_caret_blink(window, cx);
                    cx.notify();
                    return true;
                }
                EditAction::Copy => {
                    if let Some(text) = self
                        .field_edits
                        .get(&field)
                        .and_then(|e| e.selected_text().map(str::to_string))
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    return true;
                }
                EditAction::Cut => {
                    if let Some(text) = self
                        .field_edits
                        .get(&field)
                        .and_then(|e| e.selected_text().map(str::to_string))
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        self.replace_field_edit_range(field, None, "", window, cx);
                    }
                    return true;
                }
                EditAction::Paste => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let text = text_edit::sanitize_single_line_input(&text);
                        if !text.is_empty() {
                            self.replace_field_edit_range(field, None, &text, window, cx);
                        }
                    }
                    return true;
                }
                EditAction::Move {
                    kind,
                    direction,
                    extend,
                } => {
                    let left = direction == Direction::Left;
                    let target = match kind {
                        MoveKind::Line => {
                            if left {
                                0
                            } else {
                                text_len
                            }
                        }
                        MoveKind::Char => {
                            if extend {
                                if left {
                                    text_edit::prev_boundary(&text, cursor)
                                } else {
                                    text_edit::next_boundary(&text, cursor)
                                }
                            } else if has_selection {
                                if left {
                                    selected.start
                                } else {
                                    selected.end
                                }
                            } else if left {
                                text_edit::prev_boundary(&text, cursor)
                            } else {
                                text_edit::next_boundary(&text, cursor)
                            }
                        }
                        MoveKind::Segment => {
                            if !extend && has_selection {
                                if left {
                                    selected.start
                                } else {
                                    selected.end
                                }
                            } else {
                                text_edit::segment_move_target(&text, cursor, !left)
                            }
                        }
                    };
                    self.move_field_caret(field, target, extend, window, cx);
                    return true;
                }
                EditAction::DeleteChar(direction) => {
                    let range = if has_selection {
                        selected
                    } else if direction == Direction::Left {
                        text_edit::prev_boundary(&text, cursor)..cursor
                    } else {
                        cursor..text_edit::next_boundary(&text, cursor)
                    };
                    if !range.is_empty() {
                        self.replace_field_edit_range(field, Some(range), "", window, cx);
                    }
                    return true;
                }
                EditAction::DeleteSegment(direction) => {
                    let range = if has_selection {
                        selected
                    } else {
                        text_edit::segment_delete_range(
                            &text,
                            cursor,
                            direction == Direction::Left,
                        )
                    };
                    if !range.is_empty() {
                        self.replace_field_edit_range(field, Some(range), "", window, cx);
                    }
                    return true;
                }
            }
        }

        match key {
            "enter" | "escape" | "tab" | "up" | "down" => return false,
            _ => {}
        }

        let text_modifiers_allowed = !modifiers.platform
            && !modifiers.function
            && (!modifiers.control || modifiers.alt);
        if text_modifiers_allowed {
            if let Some(ch) = event.keystroke.key_char.as_deref().filter(|s| !s.is_empty()) {
                let sanitized = text_edit::sanitize_single_line_input(ch);
                if !sanitized.is_empty() {
                    self.replace_field_edit_range(field, None, &sanitized, window, cx);
                    return true;
                }
            } else if key == "space" {
                self.replace_field_edit_range(field, None, " ", window, cx);
                return true;
            }
        }
        false
    }

    #[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
    pub(crate) fn focus_field(
        &mut self,
        id: TextFieldId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_field_impl(id, None, window, cx);
    }

    pub(crate) fn focus_field_at(
        &mut self,
        id: TextFieldId,
        position: Point<Pixels>,
        extend_selection: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_field_impl(
            id,
            Some((position, extend_selection, click_count)),
            window,
            cx,
        );
    }

    fn focus_field_impl(
        &mut self,
        id: TextFieldId,
        caret_from_point: Option<(Point<Pixels>, bool, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = FieldRef::Text(id);
        self.end_drag();
        self.host_select_all_inline = false;
        let previous = self.active_field_ref();
        if let Some(prev) = previous {
            self.cancel_field_composition(prev, Some(window));
        }
        let was_active = previous == Some(field);
        let extend_selection = caret_from_point
            .map(|(_, extend, _)| extend)
            .unwrap_or(false);
        let click_count = caret_from_point.map(|(_, _, count)| count).unwrap_or(0);
        let double_click = caret_from_point.is_some() && click_count == 2;
        self.frp_address_focused = None;
        self.focused_field = Some(id);
        let value = self.model.borrow().field_text(id);
        let mut drag_start: Option<(DragMode, usize)> = None;
        let mut host_cursor: Option<usize> = None;

        if let Some((position, _, _)) = caret_from_point {
            let double_target = if double_click && !value.is_empty() {
                let char_start = self
                    .char_start_for_field_point(field, &value, position, window)
                    .unwrap_or_else(|| {
                        let boundary = self
                            .index_for_field_point(field, position, window)
                            .unwrap_or(value.len());
                        if boundary >= value.len() {
                            text_edit::prev_boundary(&value, value.len())
                        } else {
                            boundary
                        }
                    });
                text_edit::segment_for_char_start(&value, char_start)
                    .map(|segment| (segment, char_start))
            } else {
                None
            };
            let normal_offset = (!double_click).then(|| {
                self.index_for_field_point(field, position, window)
                    .unwrap_or(value.len())
            });
            let edit = self
                .field_edits
                .entry(field)
                .or_insert_with(|| FieldEdit::new(&value));
            edit.sync(&value);
            edit.clear_composition();
            if double_click && !value.is_empty() {
                if let Some((segment, char_start)) = double_target {
                    edit.selected_range = segment.clone();
                    edit.reversed = false;
                    drag_start = Some((
                        DragMode::Segment {
                            anchor_start: segment.start,
                        },
                        char_start,
                    ));
                } else {
                    edit.set_caret(0);
                }
            } else {
                let offset = normal_offset.unwrap_or(value.len());
                if extend_selection && was_active {
                    edit.select_to(offset);
                } else {
                    edit.set_caret(offset);
                }
                if !double_click {
                    drag_start = Some((DragMode::Char, edit.cursor_offset()));
                }
            }
            if id == TextFieldId::SettingsHost {
                host_cursor = Some(edit.cursor_offset());
            }
        } else if id == TextFieldId::SettingsHost {
            let (select_all, cursor) = {
                let m = self.model.borrow();
                (m.settings.form.host_select_all, m.settings.form.host_cursor)
            };
            let mut edit = FieldEdit::new(&value);
            if select_all {
                edit.select_all();
            } else {
                edit.set_caret(cursor);
            }
            self.field_edits.insert(field, edit);
        } else {
            // Programmatic focus starts editing at the end of existing text.
            self.field_edits.insert(field, FieldEdit::new(&value));
        }
        if let Some(cursor) = host_cursor {
            self.model
                .borrow_mut()
                .settings
                .form
                .set_listen_host_cursor(cursor);
        }
        let handle = self.field_focus(id);
        window.focus(&handle, cx);
        if let Some((mode, progress)) = drag_start {
            self.drag = Some(TextDragState {
                field,
                mode,
                progress,
                edge: DragEdge::Inside,
                auto_scroll_epoch: 0,
                auto_scroll_task: None,
            });
        }
        self.reset_caret_blink(window, cx);
        self.notify_field_selection_changed(field, window);
        self.model.borrow_mut().on_field_focused(id);
        self.flush_model_requests(cx);
        cx.notify();
    }

    fn end_drag(&mut self) {
        self.drag = None;
    }

    pub(crate) fn is_dragging_field(&self, field: FieldRef) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.field == field)
    }

    fn cancel_drag_auto_scroll(drag: &mut TextDragState) {
        drag.auto_scroll_epoch = drag.auto_scroll_epoch.wrapping_add(1);
        drag.auto_scroll_task = None;
    }

    /// Last visible character boundary on the left/right edge of the text
    /// viewport, used as the initial active end when a drag exits the input.
    fn drag_visible_edge_boundary(
        &self,
        field: FieldRef,
        value: &str,
        forward: bool,
        window: &Window,
    ) -> Option<usize> {
        let geometry = self.field_geometries.get(&field)?;
        if value.is_empty() {
            return Some(0);
        }
        let scroll_x = geometry.scroll_x.as_f32();
        let visible_width =
            (geometry.bounds.size.width.as_f32() - TEXT_CARET_PAINT_WIDTH).max(0.0);
        let compute = |line: &ShapedLine| -> usize {
            let boundaries = value
                .char_indices()
                .map(|(index, _)| index)
                .chain(std::iter::once(value.len()));
            if forward {
                let limit = scroll_x + visible_width;
                let mut chosen = 0;
                for boundary in boundaries {
                    let x = line.x_for_index(boundary).as_f32();
                    if x <= limit + 0.01 {
                        chosen = boundary;
                    } else {
                        break;
                    }
                }
                chosen
            } else {
                for boundary in boundaries {
                    let x = line.x_for_index(boundary).as_f32();
                    if x >= scroll_x - 0.01 {
                        return boundary;
                    }
                }
                value.len()
            }
        };
        if geometry.value == value {
            Some(compute(&geometry.line))
        } else {
            let mut run = geometry.run.clone();
            run.len = value.len();
            let line = window.text_system().shape_line(
                value.to_string().into(),
                geometry.font_size,
                &[run],
                None,
            );
            Some(compute(&line))
        }
    }

    fn apply_drag_selection(
        &mut self,
        field: FieldRef,
        mode: DragMode,
        progress: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_field_edit(field);
        let value = self.field_ref_value(field);
        let Some(before) = self
            .field_edits
            .get(&field)
            .map(|edit| (edit.selected_range.clone(), edit.reversed, edit.cursor_offset()))
        else {
            return;
        };
        match mode {
            DragMode::Char => {
                if let Some(edit) = self.field_edits.get_mut(&field) {
                    edit.select_to(progress);
                }
            }
            DragMode::Segment { anchor_start } => {
                if let Some((range, reversed)) =
                    text_edit::segment_drag_selection(&value, anchor_start, progress)
                {
                    if let Some(edit) = self.field_edits.get_mut(&field) {
                        edit.selected_range = range;
                        edit.reversed = reversed;
                    }
                }
            }
        }
        let Some(after) = self
            .field_edits
            .get(&field)
            .map(|edit| (edit.selected_range.clone(), edit.reversed, edit.cursor_offset()))
        else {
            return;
        };
        if before == after {
            return;
        }
        if field == FieldRef::Text(TextFieldId::SettingsHost) {
            let cursor = after.2;
            self.model
                .borrow_mut()
                .settings
                .form
                .set_listen_host_cursor(cursor);
        }
        self.reset_caret_blink(window, cx);
        self.notify_field_selection_changed(field, window);
        cx.notify();
    }

    fn on_drag_auto_scroll_timer(
        &mut self,
        field: FieldRef,
        edge: DragEdge,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        if drag.field != field || drag.auto_scroll_epoch != epoch || drag.edge != edge {
            return false;
        }
        let mode = drag.mode;
        let progress = drag.progress;
        self.sync_field_edit(field);
        let value = self.field_ref_value(field);
        let next = if edge == DragEdge::Right {
            text_edit::next_boundary(&value, progress)
        } else {
            text_edit::prev_boundary(&value, progress)
        };
        if next == progress {
            return false;
        }
        if let Some(drag) = self.drag.as_mut() {
            drag.progress = next;
        }
        self.apply_drag_selection(field, mode, next, window, cx);
        if edge == DragEdge::Left {
            next > 0
        } else {
            next < value.len()
        }
    }

    fn start_drag_auto_scroll(
        &mut self,
        field: FieldRef,
        edge: DragEdge,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        drag.auto_scroll_epoch = drag.auto_scroll_epoch.wrapping_add(1);
        let epoch = drag.auto_scroll_epoch;
        drag.auto_scroll_task = None;
        let task = cx.spawn(async move |this, cx| {
            loop {
                let timer = cx
                    .background_executor()
                    .timer(Duration::from_millis(50));
                timer.await;
                let keep = this.update_in(cx, |view, window, cx| {
                    view.on_drag_auto_scroll_timer(field, edge, epoch, window, cx)
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        });
        if let Some(drag) = self.drag.as_mut() {
            if drag.field == field && drag.auto_scroll_epoch == epoch {
                drag.auto_scroll_task = Some(task);
            }
        }
    }

    fn update_drag_for_pointer(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((field, mode)) = self.drag.as_ref().map(|drag| (drag.field, drag.mode)) else {
            return;
        };
        let Some(bounds) = self
            .field_geometries
            .get(&field)
            .map(|geometry| geometry.bounds)
        else {
            return;
        };
        let edge = if position.x < bounds.left() {
            DragEdge::Left
        } else if position.x > bounds.right() {
            DragEdge::Right
        } else {
            DragEdge::Inside
        };
        if edge == DragEdge::Inside {
            let progress = match mode {
                DragMode::Char => self.index_for_field_point(field, position, window),
                DragMode::Segment { .. } => {
                    let value = self.field_ref_value(field);
                    self.char_start_for_field_point(field, &value, position, window)
                }
            };
            let Some(progress) = progress else {
                return;
            };
            if let Some(drag) = self.drag.as_mut() {
                if drag.edge != DragEdge::Inside {
                    Self::cancel_drag_auto_scroll(drag);
                    drag.edge = DragEdge::Inside;
                }
                drag.progress = progress;
            }
            self.apply_drag_selection(field, mode, progress, window, cx);
            return;
        }
        // Outside the input horizontally: wait for the auto-scroll timer.
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.edge == edge)
        {
            return;
        }
        let value = self.field_ref_value(field);
        if value.is_empty() {
            if let Some(drag) = self.drag.as_mut() {
                Self::cancel_drag_auto_scroll(drag);
                drag.edge = edge;
            }
            return;
        }
        let Some(boundary) =
            self.drag_visible_edge_boundary(field, &value, edge == DragEdge::Right, window)
        else {
            return;
        };
        let progress = match mode {
            DragMode::Char => boundary,
            DragMode::Segment { .. } => {
                text_edit::segment_edge_target(&value, boundary, edge == DragEdge::Right)
            }
        };
        if let Some(drag) = self.drag.as_mut() {
            Self::cancel_drag_auto_scroll(drag);
            drag.edge = edge;
            drag.progress = progress;
        }
        self.apply_drag_selection(field, mode, progress, window, cx);
        self.start_drag_auto_scroll(field, edge, cx);
    }

    /// Capture-phase window mouse-move handler registered while dragging.
    pub(crate) fn on_drag_window_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag.is_none() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.end_drag();
            cx.notify();
            return;
        }
        self.update_drag_for_pointer(event.position, window, cx);
    }

    /// Capture-phase window mouse-up handler registered while dragging.
    pub(crate) fn on_drag_window_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Left && self.drag.is_some() {
            self.end_drag();
            cx.notify();
        }
    }

    pub(crate) fn on_field_key(
        &mut self,
        id: TextFieldId,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if self.model.borrow().keys.profile_dialog.is_some() {
            if key == "escape" {
                self.profile_dialog_cancel(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let field = FieldRef::Text(id);
        self.sync_field_edit(field);
        if self
            .field_edits
            .get(&field)
            .is_some_and(|edit| edit.has_marked_text())
        {
            // An IME composition is active; let the platform IME handle keys
            // instead of inserting key_char a second time.
            cx.stop_propagation();
            return;
        }
        let profile_field = match id {
            TextFieldId::KeyProfile => Some(ProfileField::Create),
            TextFieldId::KeyEditProfile => Some(ProfileField::Edit),
            _ => None,
        };
        if let Some(field) = profile_field {
            let handled = self
                .model
                .borrow_mut()
                .keys
                .handle_profile_dropdown_key(field, key);
            if handled {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.handle_edit_key(field, event, window, cx) {
            cx.stop_propagation();
        }
    }

    pub(crate) fn on_global_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.as_str() == "tab" {
            let model = self.model.borrow();
            let tunnel_tab_order = model.workspace == Workspace::Tunnel
                && model.frp.pending_confirm.is_none()
                && model.keys.profile_dialog.is_none()
                && model.keys.profile_dropdown.is_none()
                && model.sessions.dialog.is_none()
                && self.session_confirm.is_none()
                && self.session_overlay.is_none()
                && !self.notifications_open;
            drop(model);
            if tunnel_tab_order {
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.stop_propagation();
                self.sync_tunnel_focus_state(window, cx);
                cx.notify();
                return;
            }
        }
        if event.keystroke.key.as_str() == "escape" {
            let had_dialog = self.model.borrow().keys.profile_dialog.is_some();
            if self.handle_escape() {
                if had_dialog {
                    self.restore_profile_dialog_focus(window, cx);
                }
                cx.notify();
            }
        }
    }

    /// Escape closes the top-most overlay: Profile dialog/dropdown first, then
    /// History filter overlays (scheme-B panel and scheme-A/B multi-select
    /// dropdowns) together so no stale menu stays open behind a closed panel.
    fn handle_escape(&mut self) -> bool {
        let mut handled = self.model.borrow_mut().handle_escape();
        if !handled && self.session_confirm.is_some() {
            self.session_confirm = None;
            handled = true;
        }
        if !handled && self.session_overlay.is_some() {
            self.session_overlay = None;
            handled = true;
        }
        if !handled {
            let had_frp_confirm = self.model.borrow().frp.pending_confirm.is_some();
            if had_frp_confirm {
                self.model.borrow_mut().frp.pending_confirm = None;
                handled = true;
            }
        }
        if !handled
            && (self.audit_filter_panel_open
                || self.audit_status_menu_open
                || self.audit_decision_menu_open)
        {
            self.audit_filter_panel_open = false;
            self.audit_status_menu_open = false;
            self.audit_decision_menu_open = false;
            handled = true;
        }
        if !handled {
            let mut m = self.model.borrow_mut();
            if m.workspace == Workspace::History && m.audit.selected_id.is_some() {
                m.audit.selected_id = None;
                handled = true;
            }
        }
        handled
    }

    fn focus_profile_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_drag();
        self.stop_caret_blink();
        if self.profile_dialog_return_focus.is_none() {
            self.profile_dialog_return_focus = self.focused_field.take();
        }
        if let Some(field) = self.profile_dialog_return_focus {
            self.cancel_field_composition(FieldRef::Text(field), Some(window));
        }
        let handle = self.root_focus.clone();
        window.focus(&handle, cx);
    }

    fn restore_profile_dialog_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.borrow().keys.profile_dialog.is_some() {
            return;
        }
        if let Some(field) = self.profile_dialog_return_focus.take() {
            self.focused_field = Some(field);
            let handle = self.field_focus(field);
            window.focus(&handle, cx);
        }
    }

    fn reset_workspace_scroll(&mut self) {
        self.workspace_scroll.set_offset(point(px(0.0), px(0.0)));
        self.overview_sessions_scroll
            .set_offset(point(px(0.0), px(0.0)));
        self.overview_approvals_scroll
            .set_offset(point(px(0.0), px(0.0)));
        self.overview_recent_scroll
            .set_offset(point(px(0.0), px(0.0)));
        self.overview_clients_scroll
            .set_offset(point(px(0.0), px(0.0)));
        self.pending_row_reveal = None;
    }

    /// Apply the pending return-from-detail scroll restore. Uses the target
    /// row's pre-detail content position plus the current scroll viewport
    /// bounds (which include any active global banners) so the row stays fully
    /// visible with a 6px safety margin on both edges. A follow-up render
    /// verifies the painted row bounds against the settled viewport and adjusts
    /// again if the banner appeared only in the return frame.
    fn apply_pending_row_reveal(&mut self) -> bool {
        let Some(mut p) = self.pending_row_reveal.clone() else {
            return false;
        };
        {
            let m = self.model.borrow();
            if m.workspace != Workspace::History || m.sessions.detail_open {
                return false;
            }
        }
        let viewport = self.workspace_scroll.bounds();
        let viewport_top = viewport.origin.y.as_f32();
        let viewport_height = viewport.size.height.as_f32();
        if viewport_height <= 0.0 || p.old_scroll_height <= 0.0 {
            self.pending_row_reveal = None;
            return false;
        }
        let safe_top = viewport_top + 6.0;
        let safe_bottom = viewport.bottom().as_f32() - 6.0;
        if !p.applied {
            let Some(old_bounds) = self.session_row_bounds.borrow().get(&p.row_id).copied() else {
                self.pending_row_reveal = None;
                return false;
            };
            // Content coordinates inside workspace-scroll: window y minus the
            // scroll viewport top and the scroll offset at capture time.
            let content_top = old_bounds.top().as_f32() - p.old_scroll_top - p.saved_y;
            let content_bottom = old_bounds.bottom().as_f32() - p.old_scroll_top - p.saved_y;
            let new_max = (p.saved_max_y + (p.old_scroll_height - viewport_height)).max(0.0);
            let mut offset = p.saved_y;
            let bottom = content_bottom + viewport_top + offset;
            if bottom > safe_bottom {
                offset -= bottom - safe_bottom;
            }
            let top = content_top + viewport_top + offset;
            if top < safe_top {
                offset += safe_top - top;
            }
            let bottom = content_bottom + viewport_top + offset;
            if bottom > safe_bottom {
                offset -= bottom - safe_bottom;
            }
            offset = offset.clamp(-new_max, 0.0);
            self.workspace_scroll.set_offset(point(px(0.0), px(offset)));
            p.applied = true;
            p.attempts = 1;
            self.pending_row_reveal = Some(p);
            // Verify against the row bounds painted by this frame.
            return true;
        }
        if p.attempts >= 4 {
            self.pending_row_reveal = None;
            return false;
        }
        let Some(cur_bounds) = self.session_row_bounds.borrow().get(&p.row_id).copied() else {
            self.pending_row_reveal = None;
            return false;
        };
        let prev_offset = self.workspace_scroll.offset().y.as_f32();
        let mut offset = prev_offset;
        let row_top = cur_bounds.top().as_f32();
        let row_bottom = cur_bounds.bottom().as_f32();
        if row_bottom + (offset - prev_offset) > safe_bottom {
            offset -= row_bottom + (offset - prev_offset) - safe_bottom;
        }
        if row_top + (offset - prev_offset) < safe_top {
            offset += safe_top - (row_top + (offset - prev_offset));
        }
        if row_bottom + (offset - prev_offset) > safe_bottom {
            offset -= row_bottom + (offset - prev_offset) - safe_bottom;
        }
        let max_y = self.workspace_scroll.max_offset().y.as_f32();
        offset = offset.clamp(-max_y, 0.0);
        if (offset - prev_offset).abs() > 0.01 {
            self.workspace_scroll.set_offset(point(px(0.0), px(offset)));
            p.attempts += 1;
            self.pending_row_reveal = Some(p);
            return true;
        }
        self.pending_row_reveal = None;
        false
    }

    pub(crate) fn select_workspace(&mut self, cx: &mut Context<Self>, workspace: Workspace) {
        let (changed, specs) = {
            let mut m = self.model.borrow_mut();
            let changed = m.select_workspace(workspace);
            let specs = if changed {
                m.enter_workspace_requests()
            } else {
                Vec::new()
            };
            (changed, specs)
        };
        if changed {
            self.reset_workspace_scroll();
            self.end_drag();
            if let Some(field) = self.active_field_ref() {
                self.cancel_field_composition(field, None);
            }
            self.frp_address_focused = None;
            self.focused_field = None;
            self.stop_caret_blink();
        }
        self.send_auto_refresh_specs(cx, specs);
        cx.notify();
    }

    fn fail_local(&mut self, cx: &mut Context<Self>, workspace: Workspace, message: String) {
        self.model.borrow_mut().record_local_failure(workspace, message);
        self.persist_notifications_if_needed();
        cx.notify();
    }

    fn send_issued_spec(&mut self, cx: &mut Context<Self>, spec: RequestSpec) {
        #[cfg(feature = "acceptance")]
        if self.fixture_no_dispatch {
            return;
        }
        let sidecar = self.slot.current();
        cx.spawn(async move |this, cx| {
            let method = spec.method;
            let params = spec.params.clone();
            let timeout = spec.request_timeout();
            let result = cx
                .background_executor()
                .spawn(async move { sidecar.request_timeout(method, params, timeout) })
                .await;
            let _ = this.update(cx, |view, cx| {
                {
                    let mut model = view.model.borrow_mut();
                    model.apply_response(&spec, result);
                }
                view.persist_notifications_if_needed();
                view.flush_model_requests(cx);
            });
            let _ = this.update_in(cx, |view, window, cx| {
                view.reconcile_frp_focus(window, cx);
            });
        })
        .detach();
    }

    pub(crate) fn send_spec(&mut self, cx: &mut Context<Self>, spec: RequestSpec) {
        let spec = { self.model.borrow_mut().issue_request(spec) };
        self.send_issued_spec(cx, spec);
    }

    pub(crate) fn send_specs(&mut self, cx: &mut Context<Self>, specs: Vec<RequestSpec>) {
        for spec in specs {
            self.send_spec(cx, spec);
        }
    }

    /// Dispatch event/poll/page-entry background refreshes, skipping domains
    /// that already have an auto-refresh request in flight.
    pub(crate) fn send_auto_refresh_specs(
        &mut self,
        cx: &mut Context<Self>,
        specs: Vec<RequestSpec>,
    ) {
        for spec in specs {
            let issued = {
                let mut m = self.model.borrow_mut();
                if m.is_auto_refresh_pending(&spec.kind) {
                    continue;
                }
                m.issue_auto_refresh_request(spec)
            };
            self.send_issued_spec(cx, issued);
        }
    }

    /// Issue requests queued by model state transitions (e.g. profile create
    /// continuation) and repaint once.
    pub(crate) fn flush_model_requests(&mut self, cx: &mut Context<Self>) {
        let specs = self.model.borrow_mut().take_queued_requests();
        if !specs.is_empty() {
            self.send_specs(cx, specs);
        }
        if self.model.borrow().keys.profile_dialog.is_none() {
            self.profile_dialog_return_focus = None;
        }
        cx.notify();
    }

    fn send_opt(
        &mut self,
        cx: &mut Context<Self>,
        workspace: Workspace,
        result: Result<RequestSpec, String>,
    ) {
        match result {
            Ok(spec) => self.send_spec(cx, spec),
            Err(err) => self.fail_local(cx, workspace, err),
        }
    }

    pub(crate) fn run_doctor(&mut self, cx: &mut Context<Self>) {
        self.send_spec(cx, AppModel::doctor_request());
    }

    pub(crate) fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let paused = self
            .model
            .borrow()
            .overview
            .status
            .as_ref()
            .map(|s| s.paused)
            .unwrap_or(false);
        self.send_spec(cx, AppModel::pause_request(!paused));
    }

    pub(crate) fn copy_url(&mut self, cx: &mut Context<Self>) {
        let url = self.model.borrow_mut().copy_connection_url();
        if let Some(url) = url {
            cx.write_to_clipboard(ClipboardItem::new_string(url));
        }
        self.persist_notifications_if_needed();
        cx.notify();
    }

    // ---- keys actions -------------------------------------------------------

    pub(crate) fn keys_refresh(&mut self, cx: &mut Context<Self>) {
        self.send_specs(
            cx,
            vec![
                AppModel::keys_list_request(),
                AppModel::profiles_request().background(),
            ],
        );
    }

    pub(crate) fn toggle_key_wizard(&mut self, cx: &mut Context<Self>) {
        {
            let mut m = self.model.borrow_mut();
            m.keys.show_wizard = !m.keys.show_wizard;
            if !m.keys.show_wizard {
                m.keys.on_wizard_hidden();
            }
        }
        cx.notify();
    }

    pub(crate) fn create_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        self.model.borrow_mut().submit_key_create();
        if self.model.borrow().keys.profile_dialog.is_some() {
            self.focus_profile_dialog(window, cx);
        }
        self.flush_model_requests(cx);
    }

    pub(crate) fn select_key(&mut self, cx: &mut Context<Self>, id: &str) {
        self.model.borrow_mut().keys.select(id);
        cx.notify();
    }

    pub(crate) fn rotate_selected_key(&mut self, cx: &mut Context<Self>) {
        let id = { self.model.borrow().keys.selected_id.clone() };
        if let Some(id) = id {
            self.send_spec(cx, AppModel::key_rotate_request(&id));
        }
    }

    pub(crate) fn toggle_key_disabled(&mut self, cx: &mut Context<Self>, id: &str, disabled: bool) {
        self.send_spec(cx, AppModel::key_toggle_disabled_request(id, disabled));
    }

    pub(crate) fn revoke_selected_key(&mut self, cx: &mut Context<Self>) {
        let id = { self.model.borrow().keys.selected_id.clone() };
        if let Some(id) = id {
            self.revoke_key(cx, &id);
        }
    }

    pub(crate) fn revoke_key(&mut self, cx: &mut Context<Self>, id: &str) {
        self.send_spec(cx, AppModel::key_revoke_request(id));
    }

    pub(crate) fn save_key_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        self.model.borrow_mut().submit_key_update();
        if self.model.borrow().keys.profile_dialog.is_some() {
            self.focus_profile_dialog(window, cx);
        }
        self.flush_model_requests(cx);
    }

    pub(crate) fn copy_secret(&mut self, cx: &mut Context<Self>) {
        let token = self.model.borrow_mut().keys.copy_secret_and_clear();
        if let Some(token) = token {
            cx.write_to_clipboard(ClipboardItem::new_string(token));
            self.model
                .borrow_mut()
                .note_clipboard("已复制一次性 secret 并清除界面显示，请妥善保存。");
        }
        self.persist_notifications_if_needed();
        cx.notify();
    }

    pub(crate) fn clear_secret(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().keys.clear_secret();
        cx.notify();
    }

    pub(crate) fn select_profile_option(
        &mut self,
        cx: &mut Context<Self>,
        field: ProfileField,
        profile_id: &str,
    ) {
        self.model
            .borrow_mut()
            .select_profile_option(field, profile_id);
        cx.notify();
    }

    pub(crate) fn retry_profiles_load(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().retry_profiles_load();
        self.flush_model_requests(cx);
    }

    pub(crate) fn profile_dialog_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let closed = self.model.borrow_mut().cancel_profile_create();
        if closed {
            self.restore_profile_dialog_focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn profile_dialog_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self.model.borrow_mut().profile_dialog_primary();
        if let Some(spec) = spec {
            self.send_spec(cx, spec);
        }
        if self.model.borrow().keys.profile_dialog.is_none() {
            self.restore_profile_dialog_focus(window, cx);
        }
        self.flush_model_requests(cx);
    }

    pub(crate) fn toggle_wizard_advanced(
        &mut self,
        cx: &mut Context<Self>,
        cap: AdvancedCap,
        enabled: bool,
    ) {
        self.model.borrow_mut().keys.set_advanced(cap, enabled);
        cx.notify();
    }

    pub(crate) fn toggle_wizard_ack(&mut self, cx: &mut Context<Self>, checked: bool) {
        self.model.borrow_mut().keys.wizard.advanced_ack = checked;
        cx.notify();
    }

    pub(crate) fn toggle_edit_advanced(
        &mut self,
        cx: &mut Context<Self>,
        cap: AdvancedCap,
        enabled: bool,
    ) {
        self.model.borrow_mut().keys.set_edit_advanced(cap, enabled);
        cx.notify();
    }

    pub(crate) fn toggle_edit_ack(&mut self, cx: &mut Context<Self>, checked: bool) {
        self.model.borrow_mut().keys.edit.advanced_ack = checked;
        cx.notify();
    }

    // ---- 内网穿透 (frp) actions ---------------------------------------------

    fn fail_frp_form(&mut self, cx: &mut Context<Self>, err: FrpFormError) {
        self.model.borrow_mut().record_local_failure_field(
            Workspace::Tunnel,
            Some(err.field),
            err.message,
        );
        self.persist_notifications_if_needed();
        cx.notify();
    }

    #[allow(dead_code)]
    pub(crate) fn frp_refresh(&mut self, cx: &mut Context<Self>) {
        self.send_spec(cx, AppModel::frp_refresh_request());
    }

    pub(crate) fn frp_set_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        tab: FrpTabs,
    ) {
        self.model.borrow_mut().frp.active_tab = tab;
        self.frp_address_focused = None;
        self.sync_frp_tab_stop(tab);
        self.focus_frp_tab_handle(window, cx, tab);
        cx.notify();
    }

    pub(crate) fn frp_open_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frp_set_tab(window, cx, FrpTabs::Config);
    }

    pub(crate) fn root_focus_handle(&self) -> FocusHandle {
        self.root_focus.clone()
    }

    pub(crate) fn frp_tab_focus(&self, tab: FrpTabs) -> FocusHandle {
        self.frp_tab_focus_handles
            .get(&tab)
            .cloned()
            .unwrap_or_else(|| self.root_focus.clone())
    }

    pub(crate) fn frp_services_history_focus(&self) -> FocusHandle {
        self.frp_services_history_focus.clone()
    }

    pub(crate) fn frp_clients_history_focus(&self) -> FocusHandle {
        self.frp_clients_history_focus.clone()
    }

    fn sync_frp_tab_stop(&mut self, active: FrpTabs) {
        if self.frp_tab_stop_tab == Some(active) {
            return;
        }
        for tab in FrpTabs::ALL {
            if let Some(handle) = self.frp_tab_focus_handles.remove(&tab) {
                let handle = handle.tab_stop(tab == active);
                self.frp_tab_focus_handles.insert(tab, handle);
            }
        }
        self.frp_tab_stop_tab = Some(active);
    }

    fn focus_frp_tab_handle(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        tab: FrpTabs,
    ) {
        let handle = self.frp_tab_focus(tab);
        window.focus(&handle, cx);
        self.focused_field = None;
        self.frp_address_focused = None;
        self.frp_focused = Some(FrpFocusTarget::Tab(tab));
    }

    fn frp_focus_for(&self, focused: &FocusHandle) -> Option<FrpFocusTarget> {
        for tab in FrpTabs::ALL {
            if self
                .frp_tab_focus_handles
                .get(&tab)
                .is_some_and(|handle| handle == focused)
            {
                return Some(FrpFocusTarget::Tab(tab));
            }
        }
        if self.frp_services_history_focus == *focused {
            return Some(FrpFocusTarget::ServicesHistory);
        }
        if self.frp_clients_history_focus == *focused {
            return Some(FrpFocusTarget::ClientsHistory);
        }
        None
    }

    fn frp_focus_from_window(&self, window: &Window, cx: &App) -> Option<FrpFocusTarget> {
        let focused = window.focused(cx)?;
        self.frp_focus_for(&focused)
    }

    /// Keep `focused_field` / `frp_focused` / `frp_address_focused` in sync
    /// after keyboard Tab moves focus inside the Tunnel workspace.
    fn sync_tunnel_focus_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = window.focused(cx);
        self.frp_focused = focused.as_ref().and_then(|h| self.frp_focus_for(h));
        if self.frp_focused.is_some() {
            self.focused_field = None;
            self.frp_address_focused = None;
            return;
        }
        let field = focused.as_ref().and_then(|handle| {
            TEXT_FIELDS.iter().copied().find(|id| {
                self.field_focus
                    .get(id)
                    .is_some_and(|candidate| candidate == handle)
            })
        });
        if let Some(field) = field {
            self.focused_field = Some(field);
            self.frp_address_focused = None;
            self.model.borrow_mut().on_field_focused(field);
            self.flush_model_requests(cx);
            return;
        }
        let address = focused
            .as_ref()
            .and_then(|handle| self.frp_address_target_for(handle));
        if let Some((index, field)) = address {
            self.focus_frp_address_from_keyboard(index, field, window, cx);
        } else {
            self.focused_field = None;
            self.frp_address_focused = None;
        }
    }

    fn frp_address_target_for(&self, focused: &FocusHandle) -> Option<(usize, FrpAddressField)> {
        self.frp_address_focus_handles
            .borrow()
            .iter()
            .find_map(|(&(index, field), handle)| (handle == focused).then_some((index, field)))
    }

    /// Make an external-address input reached via Tab the active field so
    /// direct typing and IME composition work without a preceding click.
    fn focus_frp_address_from_keyboard(
        &mut self,
        index: usize,
        field: FrpAddressField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field_ref = FieldRef::FrpAddress { index, field };
        if self.frp_address_focused == Some((index, field)) {
            self.sync_field_edit(field_ref);
            return;
        }
        self.end_drag();
        let previous = self.active_field_ref();
        if let Some(prev) = previous {
            self.cancel_field_composition(prev, Some(window));
        }
        self.focused_field = None;
        self.frp_focused = None;
        self.frp_address_focused = Some((index, field));
        self.sync_field_edit(field_ref);
        self.reset_caret_blink(window, cx);
        self.notify_field_selection_changed(field_ref, window);
    }

    pub(crate) fn frp_tab_key(
        &mut self,
        tab: FrpTabs,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let next = match key {
            "right" => Some(next_frp_tab(tab, 1)),
            "left" => Some(next_frp_tab(tab, -1)),
            _ => None,
        };
        if let Some(next) = next {
            cx.stop_propagation();
            self.frp_set_tab(window, cx, next);
        }
    }

    pub(crate) fn frp_history_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        target: FrpFocusTarget,
    ) {
        let handle = match target {
            FrpFocusTarget::ServicesHistory => self.frp_services_history_focus.clone(),
            FrpFocusTarget::ClientsHistory => self.frp_clients_history_focus.clone(),
            FrpFocusTarget::Tab(tab) => self.frp_tab_focus(tab),
        };
        window.focus(&handle, cx);
        self.focused_field = None;
        self.frp_address_focused = None;
        self.frp_focused = Some(target);
    }

    pub(crate) fn frp_toggle_history(
        &mut self,
        cx: &mut Context<Self>,
        target: FrpFocusTarget,
    ) {
        match target {
            FrpFocusTarget::ServicesHistory => {
                self.model.borrow_mut().frp.toggle_services_history();
            }
            FrpFocusTarget::ClientsHistory => {
                self.model.borrow_mut().frp.toggle_clients_history();
            }
            FrpFocusTarget::Tab(_) => return,
        }
        cx.notify();
    }

pub(crate) fn frp_history_key(
        &mut self,
        target: FrpFocusTarget,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if key == "enter" || key == "space" {
            // Swallow the key so Space never scrolls the workspace, and ignore
            // key-repeat so holding Enter/Space toggles exactly once.
            cx.stop_propagation();
            if !event.is_held {
                self.frp_toggle_history(cx, target);
            }
        }
    }

    /// Move focus back to the selected tab when a refresh or state change
    /// removes the history entry that currently owns keyboard focus.
    pub(crate) fn reconcile_frp_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.model.borrow().frp.active_tab;
        self.sync_frp_tab_stop(active);
        let focused = window.focused(cx);
        let Some(focused) = focused else {
            self.frp_focused = None;
            return;
        };
        let in_tunnel = self.model.borrow().workspace == Workspace::Tunnel;
        if !in_tunnel {
            self.frp_focused = None;
            return;
        }
        if self.frp_focused != Some(FrpFocusTarget::Tab(active)) {
            let services_visible = {
                let m = self.model.borrow();
                in_tunnel
                    && m.frp.active_tab == FrpTabs::Services
                    && !m.frp.history_proxies().is_empty()
            };
            let clients_visible = {
                let m = self.model.borrow();
                in_tunnel
                    && m.frp.active_tab == FrpTabs::Clients
                    && !m.frp.history_clients().is_empty()
            };
            let stale_services =
                self.frp_services_history_focus == focused && !services_visible;
            let stale_clients = self.frp_clients_history_focus == focused && !clients_visible;
            if stale_services || stale_clients {
                self.focus_frp_tab_handle(window, cx, active);
                return;
            }
        }
        self.frp_focused = self.frp_focus_for(&focused);
    }

    /// From the overview's FRP disabled state: open 内网穿透 and land on the
    /// configuration tab where frps can be enabled.
    pub(crate) fn open_tunnel_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_workspace(cx, Workspace::Tunnel);
        self.frp_open_config(window, cx);
    }

    pub(crate) fn frp_toggle_tls_force(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().frp.toggle_tls_force();
        cx.notify();
    }

    pub(crate) fn frp_toggle_apply_start(&mut self, cx: &mut Context<Self>) {
        let mut m = self.model.borrow_mut();
        m.frp.apply_start = !m.frp.apply_start;
        cx.notify();
    }

    pub(crate) fn frp_add_address(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().frp.add_address();
        cx.notify();
    }

    pub(crate) fn frp_remove_address(&mut self, cx: &mut Context<Self>, index: usize) {
        self.model.borrow_mut().frp.remove_address(index);
        self.shift_frp_address_focus_handles_after_remove(index);
        if let Some((focused_index, field)) = self.frp_address_focused {
            if focused_index == index {
                self.frp_address_focused = None;
            } else if focused_index > index {
                self.frp_address_focused = Some((focused_index - 1, field));
            }
        }
        cx.notify();
    }

    /// Keep per-row focus handles aligned with row indices after a removal so
    /// a focused row that shifts up keeps its focus handle.
    fn shift_frp_address_focus_handles_after_remove(&self, index: usize) {
        let mut handles = self.frp_address_focus_handles.borrow_mut();
        let mut shifted = HashMap::with_capacity(handles.len());
        for ((row, field), handle) in handles.drain() {
            if row == index {
                continue;
            }
            let row = if row > index { row - 1 } else { row };
            shifted.insert((row, field), handle);
        }
        *handles = shifted;
    }

    pub(crate) fn frp_toggle_address_enabled(&mut self, cx: &mut Context<Self>, index: usize) {
        self.model.borrow_mut().frp.toggle_address_enabled(index);
        cx.notify();
    }

    pub(crate) fn frp_address_focus(
        &self,
        index: usize,
        field: FrpAddressField,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.ensure_frp_address_focus(index, field, cx)
    }

    fn ensure_frp_address_focus(
        &self,
        index: usize,
        field: FrpAddressField,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if let Some(handle) = self
            .frp_address_focus_handles
            .borrow()
            .get(&(index, field))
            .cloned()
        {
            return handle;
        }
        let handle = cx.focus_handle().tab_stop(true);
        self.frp_address_focus_handles
            .borrow_mut()
            .entry((index, field))
            .or_insert(handle)
            .clone()
    }

    #[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
    pub(crate) fn focus_frp_address(
        &mut self,
        index: usize,
        field: FrpAddressField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_frp_address_impl(index, field, None, window, cx);
    }

    pub(crate) fn focus_frp_address_at(
        &mut self,
        index: usize,
        field: FrpAddressField,
        position: Point<Pixels>,
        extend_selection: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_frp_address_impl(
            index,
            field,
            Some((position, extend_selection, click_count)),
            window,
            cx,
        );
    }

    fn focus_frp_address_impl(
        &mut self,
        index: usize,
        field: FrpAddressField,
        caret_from_point: Option<(Point<Pixels>, bool, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field_ref = FieldRef::FrpAddress { index, field };
        let handle = self.ensure_frp_address_focus(index, field, cx);
        self.end_drag();
        let previous = self.active_field_ref();
        if let Some(prev) = previous {
            self.cancel_field_composition(prev, Some(window));
        }
        let was_active = previous == Some(field_ref);
        let extend_selection = caret_from_point
            .map(|(_, extend, _)| extend)
            .unwrap_or(false);
        let click_count = caret_from_point.map(|(_, _, count)| count).unwrap_or(0);
        let double_click = caret_from_point.is_some() && click_count == 2;
        self.focused_field = None;
        self.frp_address_focused = Some((index, field));
        let value = self.model.borrow().frp.address_text(index, field);
        let mut drag_start: Option<(DragMode, usize)> = None;
        if let Some((position, _, _)) = caret_from_point {
            let double_target = if double_click && !value.is_empty() {
                let char_start = self
                    .char_start_for_field_point(field_ref, &value, position, window)
                    .unwrap_or_else(|| {
                        let boundary = self
                            .index_for_field_point(field_ref, position, window)
                            .unwrap_or(value.len());
                        if boundary >= value.len() {
                            text_edit::prev_boundary(&value, value.len())
                        } else {
                            boundary
                        }
                    });
                text_edit::segment_for_char_start(&value, char_start)
                    .map(|segment| (segment, char_start))
            } else {
                None
            };
            let normal_offset = (!double_click).then(|| {
                self.index_for_field_point(field_ref, position, window)
                    .unwrap_or(value.len())
            });
            let edit = self
                .field_edits
                .entry(field_ref)
                .or_insert_with(|| FieldEdit::new(&value));
            edit.sync(&value);
            edit.clear_composition();
            if double_click && !value.is_empty() {
                if let Some((segment, char_start)) = double_target {
                    edit.selected_range = segment.clone();
                    edit.reversed = false;
                    drag_start = Some((
                        DragMode::Segment {
                            anchor_start: segment.start,
                        },
                        char_start,
                    ));
                } else {
                    edit.set_caret(0);
                }
            } else {
                let offset = normal_offset.unwrap_or(value.len());
                if extend_selection && was_active {
                    edit.select_to(offset);
                } else {
                    edit.set_caret(offset);
                }
                if !double_click {
                    drag_start = Some((DragMode::Char, edit.cursor_offset()));
                }
            }
        } else {
            self.field_edits.insert(field_ref, FieldEdit::new(&value));
        }
        window.focus(&handle, cx);
        if let Some((mode, progress)) = drag_start {
            self.drag = Some(TextDragState {
                field: field_ref,
                mode,
                progress,
                edge: DragEdge::Inside,
                auto_scroll_epoch: 0,
                auto_scroll_task: None,
            });
        }
        self.reset_caret_blink(window, cx);
        self.notify_field_selection_changed(field_ref, window);
        cx.notify();
    }

    pub(crate) fn on_frp_address_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((index, field)) = self.frp_address_focused else {
            return;
        };
        let field_ref = FieldRef::FrpAddress { index, field };
        self.sync_field_edit(field_ref);
        if self
            .field_edits
            .get(&field_ref)
            .is_some_and(|edit| edit.has_marked_text())
        {
            cx.stop_propagation();
            return;
        }
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.cancel_field_composition(field_ref, Some(window));
            self.frp_address_focused = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.handle_edit_key(field_ref, event, window, cx) {
            cx.stop_propagation();
        }
    }

    pub(crate) fn frp_save_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        let result = self.model.borrow().frp_save_draft_request();
        match result {
            Ok(spec) => self.send_spec(cx, spec),
            Err(err) => self.fail_frp_form(cx, err),
        }
        cx.notify();
    }

    pub(crate) fn frp_discard_draft(&mut self, cx: &mut Context<Self>) {
        self.send_spec(cx, AppModel::frp_discard_draft_request());
    }

    pub(crate) fn frp_generate_token(&mut self, cx: &mut Context<Self>) {
        self.send_spec(cx, AppModel::frp_generate_token_request());
    }

    pub(crate) fn frp_copy_token(&mut self, cx: &mut Context<Self>) {
        let token = self.model.borrow_mut().frp.take_one_time_token();
        if let Some(token) = token {
            cx.write_to_clipboard(ClipboardItem::new_string(token));
            self.model
                .borrow_mut()
                .note_clipboard("已复制 frpc 接入令牌并清除界面显示，请妥善保存。");
        }
        self.persist_notifications_if_needed();
        cx.notify();
    }

    pub(crate) fn frp_clear_token(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().frp.clear_one_time_token();
        cx.notify();
    }

    pub(crate) fn frp_begin_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        let validation = self.model.borrow().frp.validate(true);
        if let Err(err) = validation {
            self.fail_frp_form(cx, err);
            return;
        }
        let start = {
            let m = self.model.borrow();
            if m.frp.running { false } else { m.frp.apply_start }
        };
        self.model.borrow_mut().frp.pending_confirm = Some(FrpConfirm::Apply { start });
        cx.notify();
    }

    pub(crate) fn frp_request_confirm(&mut self, cx: &mut Context<Self>, confirm: FrpConfirm) {
        self.model.borrow_mut().frp.pending_confirm = Some(confirm);
        cx.notify();
    }

    pub(crate) fn frp_cancel_confirm(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().frp.pending_confirm = None;
        cx.notify();
    }

    pub(crate) fn frp_confirm_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        let some_confirm = self.model.borrow_mut().frp.pending_confirm.take();
        let Some(confirm) = some_confirm else {
            return;
        };
        let spec_result = match confirm {
            FrpConfirm::Apply { start } => self.model.borrow().frp_apply_request(start),
            FrpConfirm::Restart => Ok(AppModel::frp_restart_request()),
            FrpConfirm::Stop => Ok(AppModel::frp_stop_request()),
            FrpConfirm::RestoreAndStart => Ok(AppModel::frp_restore_and_start_request()),
        };
        match spec_result {
            Ok(spec) => self.send_spec(cx, spec),
            Err(err) => self.fail_frp_form(cx, err),
        }
        cx.notify();
    }

    pub(crate) fn frp_start(&mut self, cx: &mut Context<Self>) {
        self.send_spec(cx, AppModel::frp_start_request());
    }

    // ---- settings actions ---------------------------------------------------

    pub(crate) fn settings_refresh(&mut self, cx: &mut Context<Self>) {
        self.send_specs(
            cx,
            vec![
                AppModel::settings_get_request(),
                AppModel::status_request().background(),
            ],
        );
    }

    pub(crate) fn settings_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        let result = self.model.borrow().settings_update_request();
        self.send_opt(cx, Workspace::Settings, result);
        cx.notify();
    }

    pub(crate) fn set_network_mode(&mut self, cx: &mut Context<Self>, mode: &str) {
        let changed = {
            let mut m = self.model.borrow_mut();
            if m.settings.form.network_mode == mode {
                false
            } else {
                m.settings.apply_network_mode(mode);
                true
            }
        };
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn toggle_listen_host_dropdown(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().settings.toggle_listen_host_dropdown();
        cx.notify();
    }

    pub(crate) fn select_listen_host_preset(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        preset: &str,
    ) {
        self.model
            .borrow_mut()
            .settings
            .choose_listen_host_preset(preset);
        if self.focused_field == Some(TextFieldId::SettingsHost) {
            self.focused_field = None;
            let handle = self.root_focus.clone();
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn select_custom_listen_host(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model
            .borrow_mut()
            .settings
            .choose_custom_listen_host();
        self.focus_field(TextFieldId::SettingsHost, window, cx);
        cx.notify();
    }

    pub(crate) fn apply_url_suggestions(&mut self, cx: &mut Context<Self>) {
        let changed = self.model.borrow_mut().settings.apply_url_suggestions();
        if changed {
            self.model
                .borrow_mut()
                .notify(NotificationLevel::Info, "监听与权限", "已将 URL 建议加入白名单草稿");
            self.persist_notifications_if_needed();
        }
        cx.notify();
    }

    pub(crate) fn set_screenshot_storage(&mut self, cx: &mut Context<Self>, mode: &str) {
        self.model.borrow_mut().settings.form.screenshot_storage = mode.to_string();
        cx.notify();
    }

    pub(crate) fn toggle_dev_allow(&mut self, cx: &mut Context<Self>) {
        let mut m = self.model.borrow_mut();
        m.settings.form.dev_allow_plaintext_remote = !m.settings.form.dev_allow_plaintext_remote;
        cx.notify();
    }

    // ---- audit / history actions -------------------------------------------

    pub(crate) fn audit_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        let (query, stats) = {
            let mut m = self.model.borrow_mut();
            let q = m.audit_query_request();
            let s = m.audit_stats_request().background();
            (q, s)
        };
        self.audit_status_menu_open = false;
        self.audit_decision_menu_open = false;
        self.audit_filter_panel_open = false;
        self.send_specs(cx, vec![query, stats]);
        cx.notify();
    }

    #[allow(dead_code)]
    pub(crate) fn audit_next(&mut self, cx: &mut Context<Self>) {
        let result = self.model.borrow_mut().audit_next_request();
        self.send_opt(cx, Workspace::History, result);
    }

    #[allow(dead_code)]
    pub(crate) fn audit_prev(&mut self, cx: &mut Context<Self>) {
        let result = self.model.borrow_mut().audit_prev_request();
        self.send_opt(cx, Workspace::History, result);
    }

    #[allow(dead_code)]
    pub(crate) fn audit_stats(&mut self, cx: &mut Context<Self>) {
        let spec = self.model.borrow().audit_stats_request();
        self.send_spec(cx, spec);
    }

    pub(crate) fn audit_select(&mut self, cx: &mut Context<Self>, id: &str) {
        {
            let mut m = self.model.borrow_mut();
            if m.audit.selected_id.as_deref() == Some(id) {
                m.audit.selected_id = None;
            } else {
                m.audit.select(id);
            }
        }
        cx.notify();
    }

    pub(crate) fn audit_screenshot(&mut self, cx: &mut Context<Self>, id: &str) {
        self.send_spec(cx, AppModel::screenshot_request(id));
    }

    pub(crate) fn audit_collapse(&mut self, cx: &mut Context<Self>) {
        let had = self.model.borrow_mut().audit.selected_id.take().is_some();
        if had {
            cx.notify();
        }
    }

    pub(crate) fn audit_toggle_detail_section(&mut self, cx: &mut Context<Self>, key: &str) {
        {
            let mut expanded = self.audit_detail_expanded.borrow_mut();
            if expanded.contains(key) {
                expanded.remove(key);
            } else {
                expanded.insert(key.to_string());
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_audit_filter_panel(&mut self, cx: &mut Context<Self>) {
        self.audit_filter_panel_open = !self.audit_filter_panel_open;
        self.audit_status_menu_open = false;
        self.audit_decision_menu_open = false;
        cx.notify();
    }

    pub(crate) fn toggle_audit_status_menu(&mut self, cx: &mut Context<Self>) {
        self.audit_status_menu_open = !self.audit_status_menu_open;
        self.audit_decision_menu_open = false;
        cx.notify();
    }

    pub(crate) fn toggle_audit_decision_menu(&mut self, cx: &mut Context<Self>) {
        self.audit_decision_menu_open = !self.audit_decision_menu_open;
        self.audit_status_menu_open = false;
        cx.notify();
    }

    pub(crate) fn toggle_audit_status(&mut self, cx: &mut Context<Self>, value: &str) {
        self.model.borrow_mut().audit.filter_form.toggle_status(value);
        cx.notify();
    }

    pub(crate) fn toggle_audit_decision(&mut self, cx: &mut Context<Self>, value: &str) {
        self.model.borrow_mut().audit.filter_form.toggle_decision(value);
        cx.notify();
    }

    pub(crate) fn audit_status_select_all(&mut self, cx: &mut Context<Self>) {
        self.model
            .borrow_mut()
            .audit
            .filter_form
            .select_all_statuses();
        cx.notify();
    }

    pub(crate) fn audit_status_clear_selection(&mut self, cx: &mut Context<Self>) {
        self.model
            .borrow_mut()
            .audit
            .filter_form
            .clear_statuses();
        cx.notify();
    }

    pub(crate) fn audit_decision_select_all(&mut self, cx: &mut Context<Self>) {
        self.model
            .borrow_mut()
            .audit
            .filter_form
            .select_all_decisions();
        cx.notify();
    }

    pub(crate) fn audit_decision_clear_selection(&mut self, cx: &mut Context<Self>) {
        self.model
            .borrow_mut()
            .audit
            .filter_form
            .clear_decisions();
        cx.notify();
    }

    /// Clear restores every condition to its default and immediately refreshes
    /// the unfiltered list/stats.
    pub(crate) fn audit_clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_active_field_composition(Some(window)) {
            cx.notify();
        }
        let (query, stats) = {
            let mut m = self.model.borrow_mut();
            m.audit.filter_form.clear();
            let q = m.audit_query_request();
            let s = m.audit_stats_request().background();
            (q, s)
        };
        self.audit_status_menu_open = false;
        self.audit_decision_menu_open = false;
        self.audit_filter_panel_open = false;
        self.send_specs(cx, vec![query, stats]);
        cx.notify();
    }

    /// Manual refresh for the History workspace: re-query the applied filter
    /// plus stats and the sessions/approvals lists.
#[allow(dead_code)]
    pub(crate) fn history_refresh(&mut self, cx: &mut Context<Self>) {
        let specs = {
            let m = self.model.borrow();
            let mut specs = vec![m.audit_manual_refresh_request()];
            specs.push(m.audit_stats_request().background());
            specs.push(AppModel::sessions_list_request().background());
            specs.push(AppModel::approvals_list_request().background());
            specs
        };
        self.audit_status_menu_open = false;
        self.audit_decision_menu_open = false;
        self.audit_filter_panel_open = false;
        self.send_specs(cx, specs);
        cx.notify();
    }

    // ---- sessions / approvals actions --------------------------------------

    #[allow(dead_code)]
    pub(crate) fn sessions_refresh(&mut self, cx: &mut Context<Self>) {
        self.send_specs(
            cx,
            vec![
                AppModel::sessions_list_request(),
                AppModel::approvals_list_request().background(),
            ],
        );
    }

    #[allow(dead_code)]
    pub(crate) fn session_open(&mut self, cx: &mut Context<Self>, id: &str) {
        self.open_session(cx, id);
    }

    /// Open the session detail sub-page (from overview, history or approval
    /// list): switches to the History workspace and loads detail + audit rows.
    pub(crate) fn open_session(&mut self, cx: &mut Context<Self>, id: &str) {
        // The History list is a fixed-viewport layout with its own record
        // list scroll; there is no shared workspace scroll position to restore.
        let save_list_offset = false;
        if save_list_offset {
            let viewport = self.workspace_scroll.bounds();
            self.pending_row_reveal = Some(PendingRowReveal {
                row_id: id.to_string(),
                saved_y: self.workspace_scroll.offset().y.as_f32(),
                old_scroll_top: viewport.origin.y.as_f32(),
                old_scroll_height: viewport.size.height.as_f32(),
                saved_max_y: self.workspace_scroll.max_offset().y.as_f32(),
                applied: false,
                attempts: 0,
            });
        } else {
            self.pending_row_reveal = None;
        }
        let (enter_specs, specs) = {
            let mut m = self.model.borrow_mut();
            let changed = m.select_workspace(Workspace::History);
            let enter = if changed {
                m.enter_workspace_requests()
            } else {
                Vec::new()
            };
            (enter, m.session_open_requests(id))
        };
        // Always enter the detail page at the top so the title bar, back and
        // refresh controls stay visible below the fixed page header.
        self.workspace_scroll.set_offset(point(px(0.0), px(0.0)));
        self.session_detail_scroll
            .set_offset(point(px(0.0), px(0.0)));
        self.session_confirm = None;
        self.session_overlay = None;
        self.send_auto_refresh_specs(cx, enter_specs);
        self.send_specs(cx, specs);
        cx.notify();
    }

    pub(crate) fn close_session_detail(&mut self, cx: &mut Context<Self>) {
        let was_open = self.model.borrow().sessions.detail_open;
        self.session_confirm = None;
        self.session_overlay = None;
        self.model.borrow_mut().close_session_detail();
        if was_open {
            if let Some(pending) = self.pending_row_reveal.clone() {
                self.workspace_scroll.set_offset(point(px(0.0), px(pending.saved_y)));
            } else {
                self.workspace_scroll.set_offset(point(px(0.0), px(0.0)));
            }
        } else {
            self.workspace_scroll.set_offset(point(px(0.0), px(0.0)));
            self.pending_row_reveal = None;
        }
        cx.notify();
    }

    pub(crate) fn set_detail_tab(
        &mut self,
        cx: &mut Context<Self>,
        tab: crate::model::SessionDetailTab,
    ) {
        self.model.borrow_mut().set_detail_tab(tab);
        cx.notify();
    }

    pub(crate) fn refresh_session_detail(&mut self, cx: &mut Context<Self>) {
        let id = self.model.borrow().sessions.selected_session_id.clone();
        if let Some(id) = id {
            let specs = self.model.borrow_mut().session_open_requests(&id);
            self.send_specs(cx, specs);
            cx.notify();
        }
    }

    /// Jump to the history workspace with a specific audit row selected.
    pub(crate) fn view_history_audit(&mut self, cx: &mut Context<Self>, id: &str) {
        let enter_specs = {
            let mut m = self.model.borrow_mut();
            let changed = m.select_workspace(Workspace::History);
            let enter = if changed {
                m.enter_workspace_requests()
            } else {
                Vec::new()
            };
            m.sessions.close_detail();
            m.audit.select(id);
            enter
        };
        self.reset_workspace_scroll();
        self.audit_scroll.set_offset(point(px(0.0), px(0.0)));
        self.send_auto_refresh_specs(cx, enter_specs);
        cx.notify();
    }

    pub(crate) fn session_cancel(&mut self, cx: &mut Context<Self>, id: &str) {
        self.send_spec(cx, AppModel::session_cancel_request(id));
    }

    /// Close/recover require a second confirmation before issuing IPC.
    pub(crate) fn session_close(&mut self, cx: &mut Context<Self>, _id: &str) {
        self.session_confirm = Some(SessionConfirmAction::Close);
        cx.notify();
    }

    pub(crate) fn session_close_confirm(&mut self, cx: &mut Context<Self>, id: &str) {
        self.session_confirm = None;
        self.send_spec(cx, AppModel::session_close_request(id));
        cx.notify();
    }

    pub(crate) fn session_recover(&mut self, cx: &mut Context<Self>, _id: &str) {
        self.session_confirm = Some(SessionConfirmAction::Recover);
        cx.notify();
    }

    pub(crate) fn session_recover_confirm(&mut self, cx: &mut Context<Self>, id: &str) {
        self.session_confirm = None;
        self.send_spec(cx, AppModel::session_recover_request(id));
        cx.notify();
    }

    pub(crate) fn session_confirm_cancel(&mut self, cx: &mut Context<Self>) {
        self.session_confirm = None;
        cx.notify();
    }

    pub(crate) fn session_open_overlay(&mut self, cx: &mut Context<Self>, overlay: SessionOverlay) {
        self.session_overlay = Some(overlay);
        cx.notify();
    }

    pub(crate) fn session_close_overlay(&mut self, cx: &mut Context<Self>) {
        self.session_overlay = None;
        cx.notify();
    }

    pub(crate) fn copy_session_url(&mut self, cx: &mut Context<Self>, url: &str) {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(trimmed.to_string()));
        self.model
            .borrow_mut()
            .note_clipboard(format!("已复制页面 URL：{trimmed}"));
        self.persist_notifications_if_needed();
        cx.notify();
    }

    pub(crate) fn approval_open(&mut self, cx: &mut Context<Self>, id: &str) {
        let now = unix_now();
        let result = self.model.borrow_mut().sessions.open_approval_dialog(id, now);
        if let Err(err) = result {
            self.fail_local(cx, Workspace::History, err);
            return;
        }
        cx.notify();
    }

    pub(crate) fn approval_decide(&mut self, cx: &mut Context<Self>, approve: bool) {
        let result = self.model.borrow().approval_decision_request(approve);
        self.send_opt(cx, Workspace::History, result);
    }

    pub(crate) fn approval_close(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().sessions.close_approval_dialog();
        cx.notify();
    }

    // ---- sidecar lifecycle --------------------------------------------------

    pub(crate) fn attach_events(&self, cx: &mut Context<Self>, sidecar: Arc<Sidecar>) {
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
                    let specs = {
                        let mut m = view.model.borrow_mut();
                        let pushed = m.push_event(&event);
                        if pushed {
                            m.background_specs_for_event(&event)
                        } else {
                            Vec::new()
                        }
                    };
                    view.send_auto_refresh_specs(cx, specs);
                    view.persist_notifications_if_needed();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn restart_sidecar(&mut self, cx: &mut Context<Self>) {
        self.model.borrow_mut().note_sidecar_restarting();
        self.persist_notifications_if_needed();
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
                        {
                            let mut m = view.model.borrow_mut();
                            m.reset_event_stream();
                            m.note_sidecar_restart_submitted();
                        }
                        view.attach_events(cx, next);
                    }
                    Err(err) => view.model.borrow_mut().note_sidecar_restart_failed(&err.to_string()),
                }
                view.persist_notifications_if_needed();
                cx.notify();
            });
        })
        .detach();
    }

    /// Acceptance/state-dump view of the focused text input: field identity,
    /// buffer, caret/selection and active IME composition range (UTF-8 bytes
    /// plus UTF-16 code units).
    #[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
    pub(crate) fn text_input_state_json(&self) -> serde_json::Value {
        let Some(field) = self.active_field_ref() else {
            return serde_json::Value::Null;
        };
        let value = self.field_ref_value(field);
        let Some(edit) = self.field_edits.get(&field) else {
            return json!({
                "field": field.key(),
                "value": value,
                "selected_range": null,
                "marked_range": null,
                "caret_visible": self.caret_visible,
            });
        };
        let selected_utf16 = text_edit::byte_range_to_utf16_range(&value, edit.selected_range.clone());
        let marked_utf16 = edit
            .marked_range
            .as_ref()
            .map(|r| text_edit::byte_range_to_utf16_range(&value, r.clone()));
        let geometry = self.field_geometries.get(&field).map(|g| {
            let line_matches = g.value == value;
            let cursor_byte = text_edit::clamp_boundary(&value, edit.cursor_offset());
            let raw_cursor_x = line_matches.then(|| {
                (g.bounds.left() + g.line.x_for_index(cursor_byte) - g.scroll_x).as_f32()
            });
            let cursor_x = raw_cursor_x.map(|x| {
                x.clamp(
                    g.bounds.left().as_f32(),
                    (g.bounds.right().as_f32() - TEXT_CARET_PAINT_WIDTH)
                        .max(g.bounds.left().as_f32()),
                )
            });
            let caret_bounds =
                line_matches.then(|| bounds_json(g.caret_paint_bounds(cursor_byte, g.bounds)));
            let ime_anchor_bounds = line_matches.then(|| {
                bounds_json(g.bounds_for_byte_range(cursor_byte..cursor_byte, g.bounds))
            });
            json!({
                "left": g.bounds.left().as_f32(),
                "top": g.bounds.top().as_f32(),
                "right": g.bounds.right().as_f32(),
                "bottom": g.bounds.bottom().as_f32(),
                "height": g.bounds.size.height.as_f32(),
                "line_height": g.line_height.as_f32(),
                "line_matches": line_matches,
                "scroll_x": g.scroll_x.as_f32(),
                "viewport_width": g.bounds.size.width.as_f32(),
                "line_width": g.line.width().as_f32(),
                "cursor_x": cursor_x,
                "cursor_x_raw": raw_cursor_x,
                "caret_bounds": caret_bounds,
                "ime_anchor_bounds": ime_anchor_bounds,
            })
        });
        json!({
            "field": field.key(),
            "value": value,
            "text": edit.text,
            "selected_range": [edit.selected_range.start, edit.selected_range.end],
            "selected_utf16": [selected_utf16.start, selected_utf16.end],
            "reversed": edit.reversed,
            "cursor_offset": edit.cursor_offset(),
            "marked_range": edit.marked_range.as_ref().map(|r| vec![r.start, r.end]),
            "marked_utf16": marked_utf16.map(|r| vec![r.start, r.end]),
            "caret_visible": self.caret_visible,
            "geometry": geometry,
        })
    }

    /// Acceptance/state-dump view of the candidate-window rectangle for a
    /// UTF-16 range, computed by the same clipped/scroll-aware path used by
    /// `EntityInputHandler::bounds_for_range`.
    #[cfg_attr(not(feature = "acceptance"), allow(dead_code))]
    pub(crate) fn ime_bounds_json(&self, range_utf16: Range<usize>) -> serde_json::Value {
        let Some(field) = self.active_field_ref() else {
            return serde_json::Value::Null;
        };
        let value = self.field_ref_value(field);
        let Some(geometry) = self.field_geometries.get(&field) else {
            return serde_json::Value::Null;
        };
        if geometry.value != value {
            return serde_json::Value::Null;
        }
        let range = text_edit::clamp_range(
            &value,
            text_edit::utf16_range_to_byte_range(&value, range_utf16),
        );
        bounds_json(geometry.bounds_for_byte_range(range, geometry.bounds))
    }

    fn ime_target_range(
        &self,
        field: FieldRef,
        value: &str,
        range_utf16: Option<Range<usize>>,
    ) -> Range<usize> {
        let range = range_utf16
            .map(|range| text_edit::utf16_range_to_byte_range(value, range))
            .or_else(|| self.field_edits.get(&field).and_then(|e| e.marked_range.clone()))
            .or_else(|| self.field_edits.get(&field).map(|e| e.selected_range.clone()))
            .unwrap_or(value.len()..value.len());
        text_edit::clamp_range(value, range)
    }
}

impl EntityInputHandler for AppView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.active_field_ref()?;
        let value = self.field_ref_value(field);
        let range = text_edit::clamp_range(
            &value,
            text_edit::utf16_range_to_byte_range(&value, range_utf16),
        );
        adjusted_range.replace(text_edit::byte_range_to_utf16_range(&value, range.clone()));
        value.get(range).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.active_field_ref()?;
        let value = self.field_ref_value(field);
        self.sync_field_edit(field);
        let edit = self.field_edits.get(&field)?;
        Some(UTF16Selection {
            range: text_edit::byte_range_to_utf16_range(&value, edit.selected_range.clone()),
            reversed: edit.reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let field = self.active_field_ref()?;
        let value = self.field_ref_value(field);
        let edit = self.field_edits.get(&field)?;
        let marked = edit.marked_range.clone()?;
        Some(text_edit::byte_range_to_utf16_range(&value, marked))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.active_field_ref() else {
            return;
        };
        // The platform unmarks unconfirmed composition (for example on a
        // click outside the input) without delivering a committed candidate.
        // Cancel the pre-edit so raw composing text never becomes model text.
        if self.cancel_field_composition(field, Some(window)) {
            self.reset_caret_blink(window, cx);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field_ref() else {
            return;
        };
        self.sync_field_edit(field);
        let value = self.field_ref_value(field);
        let range = self.ime_target_range(field, &value, range_utf16);
        let sanitized = text_edit::sanitize_single_line_input(new_text);
        let new_value = self.replace_field_range_model(field, range.clone(), &sanitized);
        let caret = (range.start + sanitized.len()).min(new_value.len());
        if let Some(edit) = self.field_edits.get_mut(&field) {
            edit.text = new_value;
            edit.selected_range = caret..caret;
            edit.reversed = false;
            edit.clear_composition();
        }
        self.host_select_all_before_composition = None;
        self.notify_field_text_changed(field, window);
        self.reset_caret_blink(window, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field_ref() else {
            return;
        };
        self.sync_field_edit(field);
        let sanitized = text_edit::sanitize_single_line_input(new_text);
        if sanitized.is_empty() {
            // IME cleared the composition without committing a candidate.
            if self.cancel_field_composition(field, Some(window)) {
                self.reset_caret_blink(window, cx);
                cx.notify();
            }
            return;
        }
        let started_composition = self
            .field_edits
            .get_mut(&field)
            .map(FieldEdit::begin_composition)
            .unwrap_or(false);
        if started_composition && field == FieldRef::Text(TextFieldId::SettingsHost) {
            self.host_select_all_before_composition =
                Some(self.model.borrow().settings.form.host_select_all);
        }
        let value = self.field_ref_value(field);
        let range = self.ime_target_range(field, &value, range_utf16);
        let new_value = self.replace_field_range_model(field, range.clone(), &sanitized);
        let marked_start = range.start;
        let marked_end = marked_start + sanitized.len();
        if let Some(edit) = self.field_edits.get_mut(&field) {
            edit.text = new_value.clone();
            edit.marked_range = Some(marked_start..marked_end);
            let mut selected = marked_end..marked_end;
            if let Some(relative) = new_selected_range_utf16 {
                let base_utf16 = text_edit::byte_to_utf16_offset(&new_value, marked_start);
                let inserted_utf16 = sanitized.encode_utf16().count();
                let start_utf16 = base_utf16 + relative.start.min(inserted_utf16);
                let end_utf16 = base_utf16 + relative.end.min(inserted_utf16);
                let start = text_edit::utf16_to_byte_offset(&new_value, start_utf16);
                let end = text_edit::utf16_to_byte_offset(&new_value, end_utf16);
                selected = start.min(end)..start.max(end);
            }
            edit.selected_range = selected;
            edit.reversed = false;
        }
        self.notify_field_text_changed(field, window);
        self.reset_caret_blink(window, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let field = self.active_field_ref()?;
        let value = self.field_ref_value(field);
        let geometry = self.field_geometries.get(&field)?;
        if geometry.value != value {
            return None;
        }
        let range = text_edit::clamp_range(
            &value,
            text_edit::utf16_range_to_byte_range(&value, range_utf16),
        );
        Some(geometry.bounds_for_byte_range(range, element_bounds))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, element_bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let field = self.active_field_ref()?;
        let value = self.field_ref_value(field);
        let geometry = self.field_geometries.get(&field)?;
        if geometry.value != value {
            return None;
        }
        let index = geometry.byte_index_for_point(&value, position)?;
        Some(text_edit::byte_to_utf16_offset(&value, index))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field_ref() else {
            return;
        };
        self.sync_field_edit(field);
        let value = self.field_ref_value(field);
        let range = text_edit::clamp_range(
            &value,
            text_edit::utf16_range_to_byte_range(&value, range_utf16),
        );
        let before = self
            .field_edits
            .get(&field)
            .map(|edit| (edit.selected_range.clone(), edit.reversed));
        if let Some(edit) = self.field_edits.get_mut(&field) {
            edit.selected_range = range;
            edit.reversed = false;
        }
        let after = self
            .field_edits
            .get(&field)
            .map(|edit| (edit.selected_range.clone(), edit.reversed, edit.cursor_offset()));
        if let (Some(before), Some(after)) = (before, after) {
            if (before.0, before.1) != (after.0.clone(), after.1) {
                if field == FieldRef::Text(TextFieldId::SettingsHost) {
                    self.model
                        .borrow_mut()
                        .settings
                        .form
                        .set_listen_host_cursor(after.2);
                }
                self.reset_caret_blink(window, cx);
            }
        }
        self.notify_field_selection_changed(field, window);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let field = self.active_field_ref()?;
        let value = self.field_ref_value(field);
        Some(value.encode_utf16().count())
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        self.active_field_ref().is_some()
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "acceptance")]
        {
            self.render_count += 1;
            // Bounds are reported per painted frame; drop controls that are no
            // longer rendered (closed menus/panels, navigated-away screens).
            self.control_bounds.borrow_mut().clear();
        }
        self.caret_visible = false;
        self.ensure_appearance_observer(window, cx);
        self.sync_actual_focus(window, cx);
        self.sync_active_field_edit();
        self.persist_notifications_if_needed();
        let reveal_more = self.apply_pending_row_reveal();
        if reveal_more {
            cx.notify();
        }
        {
            let active_tab = self.model.borrow().frp.active_tab;
            self.sync_frp_tab_stop(active_tab);
            self.frp_focused = self.frp_focus_from_window(window, cx);
        }
        let model = self.snapshot();
        let theme = self.theme_state.theme.clone();
        let stopped = !model.sidecar_running && model.sidecar_line.contains("已停止");
        let window_width = window.viewport_size().width.as_f32();
        let window_height = window.viewport_size().height.as_f32();
        // Both the history list and the session-detail sub-page use a fixed
        // viewport; each view owns its own inner scroll container.
        let history_fixed = model.workspace == Workspace::History;

        // A programmatically-opened dropdown may render before its anchor
        // field has been painted once; request one follow-up frame to anchor it.
        let overlay_missing_bounds = model.keys.profile_dropdown.as_ref().is_some_and(|dd| {
            !self.profile_field_bounds.borrow().contains_key(&dd.field)
        });
        if overlay_missing_bounds {
            if !self.profile_overlay_notify_pending {
                self.profile_overlay_notify_pending = true;
                cx.notify();
            }
        } else {
            self.profile_overlay_notify_pending = false;
        }

        let workspace_body: gpui::AnyElement = if history_fixed {
            div()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .overflow_hidden()
                .px(px(22.0))
                .py(px(10.0))
                .child(views::render_workspace(
                    self,
                    &model,
                    &theme,
                    cx,
                    window_width,
                    window_height,
                ))
                .into_any_element()
        } else if model.workspace == Workspace::Overview {
            // PPY-63: Overview owns a fixed viewport; the four lower panels
            // fill the remaining height and scroll internally when needed.
            div()
                .id("workspace-scroll")
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .overflow_hidden()
                .px(px(22.0))
                .py(px(18.0))
                .track_scroll(&self.workspace_scroll)
                .child(views::render_workspace(
                    self,
                    &model,
                    &theme,
                    cx,
                    window_width,
                    window_height,
                ))
                .into_any_element()
        } else {
            div()
                .id("workspace-scroll")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .px(px(22.0))
                .py(px(18.0))
                .child(views::render_workspace(
                    self,
                    &model,
                    &theme,
                    cx,
                    window_width,
                    window_height,
                ))
                .track_scroll(&self.workspace_scroll)
                .into_any_element()
        };

        let content_area = div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(views::shell::page_header(
                self,
                &model,
                &theme,
                window_width,
                cx,
            ))
            .child(workspace_body);

        let toasts = views::notifications::render_toasts(self, &model, &theme, cx);
        let drawer = views::notifications::render_drawer(self, &model, &theme, cx);
        let filter_panel_overlay = if history_fixed {
            views::history::render_filter_panel_overlay(self, &model, &theme, cx, window_width)
        } else {
            None
        };
        let profile_dropdown_overlay =
            self.render_profile_dropdown_overlay(&model, &theme, cx);
        let settings_host_dropdown_overlay =
            self.render_settings_host_dropdown_overlay(&model, &theme, cx, window_height);
        let approval_modal = if model.sessions.dialog.is_some() {
            Some(
                views::approval::render_dialog(self, &model, &theme, cx).into_any_element(),
            )
        } else {
            None
        };
        let profile_modal = if model.keys.profile_dialog.is_some() {
            Some(
                views::profile_picker::render_dialog(self, &model, &theme, cx)
                    .into_any_element(),
            )
        } else {
            None
        };
        let frp_modal = if model.frp.pending_confirm.is_some() {
            Some(
                views::frp::render_confirm_dialog(self, &model, &theme, cx)
                    .into_any_element(),
            )
        } else {
            None
        };

        let root_focus = self.root_focus.clone();
        div()
            .id("app-root")
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(theme.bg))
            .text_color(rgb(theme.text))
            .font_family(theme::ui_font_family())
            .text_size(px(12.0))
            .track_focus(&root_focus)
            .capture_any_mouse_down(cx.listener(
                |view, event: &gpui::MouseDownEvent, _window, cx| {
                    view.on_root_mouse_down(event, cx);
                },
            ))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                view.on_global_key(event, window, cx);
            }))
            .child(views::shell::sidebar(self, &model, &theme, cx))
            .child(content_area)
            .when_some(filter_panel_overlay, |el, overlay| el.child(overlay))
            .child(toasts)
            .child(drawer)
            .when_some(profile_dropdown_overlay, |el, overlay| el.child(overlay))
            .when_some(settings_host_dropdown_overlay, |el, overlay| el.child(overlay))
            .when_some(approval_modal, |el, modal| el.child(modal))
            .when_some(profile_modal, |el, modal| el.child(modal))
            .when_some(frp_modal, |el, modal| el.child(modal))
            .when(stopped, |el| el)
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

    let resolution = crate::locate::resolve_paths();
    let program = resolution.sidecar_program.clone();
    eprintln!(
        "ego-lite-mcp-desktop: starting sidecar from {} (source: {})",
        program.display(),
        resolution.sidecar_source
    );
    if let Some(ego) = &resolution.ego_browser {
        eprintln!(
            "ego-lite-mcp-desktop: resolved ego-browser {} (source: {})",
            ego.display(),
            resolution.ego_source
        );
    } else {
        eprintln!("ego-lite-mcp-desktop: ego-browser not found automatically; configure via environment EGOMCP_EGO_BROWSER_PATH or settings");
    }
    let mut config = SidecarConfig::new(program);
    if let Some(ego) = &resolution.ego_browser {
        config = config.env(
            "EGOMCP_EGO_BROWSER_PATH",
            ego.to_string_lossy().to_string(),
        );
    }
    let sidecar =
        Arc::new(Sidecar::spawn(config.clone()).map_err(|e| format!("spawn sidecar: {e}"))?);
    let slot = Arc::new(SidecarSlot::new(config, sidecar));

    let (command_tx, command_rx) = async_channel::unbounded::<TrayCommand>();
    let (tray, tray_line) = match build_tray(command_tx) {
        Ok(tray) => (Some(tray), "托盘：已创建（显示窗口 / 退出）".to_string()),
        Err(err) => {
            eprintln!("ego-lite-mcp-desktop: tray setup failed: {err}");
            (None, format!("托盘创建失败：{err}"))
        }
    };

    let model: SharedAppModel = Rc::new(RefCell::new(AppModel::new(tray_line)));
    let view = cx.new(|cx| AppView::new(cx, model.clone(), slot.clone()));
    view.update(cx, |view, cx| view.load_persisted_notifications(cx));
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

    if cx.global_mut::<WindowRegistry>().lifecycle.wire_once() {
        view.update(cx, |view, cx| {
            view.attach_events(cx, slot.current());
        });
        wire_status_loop(cx, slot.clone(), model, view);
    }
    show_window(cx);
    Ok(())
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn build_tray(command_tx: async_channel::Sender<TrayCommand>) -> Result<TrayIcon, String> {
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
    let (width, height, rgba) = crate::brand::tray_icon_rgba()?;
    tray_icon::Icon::from_rgba(rgba, width, height).map_err(|e| format!("icon: {e:?}"))
}

pub(crate) fn wire_status_loop(
    cx: &mut App,
    slot: Arc<SidecarSlot>,
    model: SharedAppModel,
    view: Entity<AppView>,
) {
    let _ = model;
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
            let now = unix_now();
            let now_ms = now.saturating_mul(1000);
            async_cx.update(|cx| {
                let _ = view.update(cx, |view, cx| {
                    let specs = {
                        let mut m = view.model.borrow_mut();
                        m.sessions.tick_approval(now);
                        let need_initial = m.apply_status_poll(state_after, result);
                        if need_initial {
                            Some(m.initial_refresh_requests())
                        } else {
                            let poll = m.overview_poll_requests(now_ms);
                            if poll.is_empty() { None } else { Some(poll) }
                        }
                    };
                    if let Some(specs) = specs {
                        view.send_auto_refresh_specs(cx, specs);
                    }
                    view.persist_notifications_if_needed();
                    cx.notify();
                });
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

    let view = cx.global::<AppState>().view.clone();
    cx.global_mut::<WindowRegistry>().lifecycle.on_window_opened();
    let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
    // macOS scheme A: full-size content under a transparent titlebar with
    // native traffic lights moved into the sidebar top-left. Windows keeps
    // the native titlebar (GPUI does not draw Windows caption buttons).
    #[cfg(target_os = "macos")]
    let titlebar = TitlebarOptions {
        title: Some("EgoLite MCP".into()),
        appears_transparent: true,
        // First light center target ~(22, 21) pt: close button top-left inset
        // (16, 15) for the standard 12x12 AppKit button; spacing is native.
        traffic_light_position: Some(point(px(16.0), px(15.0))),
    };
    #[cfg(not(target_os = "macos"))]
    let titlebar = TitlebarOptions {
        title: Some("EgoLite MCP".into()),
        ..Default::default()
    };
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.0), px(720.0))),
            titlebar: Some(titlebar),
            #[cfg(target_os = "macos")]
            app_owns_titlebar_drag: true,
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
    let view = cx.global::<AppState>().view.clone();
    let _ = view.update(cx, |view, _| view.persist_notifications_if_needed());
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

#[cfg(test)]
mod root_click_tests {
    use super::*;
    use gpui::{Modifiers, MouseButton, MouseDownEvent, TestAppContext};

    fn dummy_slot() -> Arc<SidecarSlot> {
        #[cfg(unix)]
        let config = SidecarConfig::new("/usr/bin/true");
        #[cfg(target_os = "windows")]
        let config = SidecarConfig::new("cmd.exe").arg("/C").arg("exit");
        let sidecar = Arc::new(Sidecar::spawn(config.clone()).expect("spawn dummy sidecar"));
        Arc::new(SidecarSlot::new(config, sidecar))
    }

    fn mouse_down_at(x: f32, y: f32) -> MouseDownEvent {
        MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(x), px(y)),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
    }

    #[gpui::test]
    fn clicking_outside_open_profile_dropdown_closes_it_without_panicking(
        cx: &mut TestAppContext,
    ) {
        let model: SharedAppModel = Rc::new(RefCell::new(AppModel::default()));
        let slot = dummy_slot();
        let handle = cx.add_window(|_window, cx| AppView::new(cx, model.clone(), slot.clone()));
        let event = mouse_down_at(640.0, 600.0);
        handle
            .update(cx, |view, _window, cx| {
                view.model
                    .borrow_mut()
                    .keys
                    .open_profile_dropdown(ProfileField::Create);
                assert!(
                    view.model.borrow().keys.profile_dropdown.is_some(),
                    "precondition: profile dropdown is open"
                );

                view.on_root_mouse_down(&event, cx);

                assert!(
                    view.model.borrow().keys.profile_dropdown.is_none(),
                    "outside click must close the profile dropdown"
                );
            })
            .expect("view update");
    }

    #[gpui::test]
    fn clicking_outside_open_listen_host_dropdown_closes_it_without_panicking(
        cx: &mut TestAppContext,
    ) {
        let model: SharedAppModel = Rc::new(RefCell::new(AppModel::default()));
        let slot = dummy_slot();
        let handle = cx.add_window(|_window, cx| AppView::new(cx, model.clone(), slot.clone()));
        let event = mouse_down_at(640.0, 600.0);
        handle
            .update(cx, |view, _window, cx| {
                view.model
                    .borrow_mut()
                    .settings
                    .toggle_listen_host_dropdown();
                assert!(
                    view.model.borrow().settings.listen_host_dropdown_open,
                    "precondition: listen-host dropdown is open"
                );

                view.on_root_mouse_down(&event, cx);

                assert!(
                    !view.model.borrow().settings.listen_host_dropdown_open,
                    "outside click must close the listen-host dropdown"
                );
            })
            .expect("view update");
    }
}
