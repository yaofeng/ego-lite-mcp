//! Task 0 baseline: GPUI window appearance observer wiring.
//!
//! `Window::appearance()` + `Context::observe_window_appearance(window, cb)`
//! are verified here for registration/initial appearance on the test platform.
//!
//! Note (GPUI 0.3.0 source): `TestWindow::simulate_appearance_change` is
//! public, but `TestAppContext::test_window()` is `pub(crate)`, so an external
//! integration test cannot obtain a `TestWindow` to fire the simulated
//! callback. The change path is therefore covered by:
//!   * `ThemeState::apply_system_appearance` unit tests (all variants), and
//!   * the offscreen acceptance driver: `simulate-appearance` invokes the same
//!     observer handler registered for `observe_window_appearance`, then
//!     updates `ThemeState`, notifies and asserts observer counts/redraw.
//!     Real AppKit notification delivery remains a real-system manual item.
//!
//! Run on macOS/Windows: `cargo test --manifest-path desktop/Cargo.toml --test appearance_observer`
//! (on Linux this file compiles to an empty target because GPUI is desktop-only).

#![cfg(any(target_os = "macos", target_os = "windows"))]

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Context, Render, Subscription, TestAppContext, Window, WindowAppearance, div, prelude::*,
};
use ego_lite_mcp_desktop::theme::{SystemAppearance, ThemeMode, ThemePreference, ThemeState};

struct ObserverView {
    initial: WindowAppearance,
    observed: Rc<RefCell<Vec<WindowAppearance>>>,
    _subscription: Subscription,
}

impl ObserverView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = window.appearance();
        let observed = Rc::new(RefCell::new(vec![initial]));
        let sink = observed.clone();
        let subscription = cx.observe_window_appearance(window, move |_view, window, _cx| {
            sink.borrow_mut().push(window.appearance());
        });
        Self {
            initial,
            observed,
            _subscription: subscription,
        }
    }
}

impl Render for ObserverView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn map_appearance(appearance: WindowAppearance) -> SystemAppearance {
    match appearance {
        WindowAppearance::Light => SystemAppearance::Light,
        WindowAppearance::VibrantLight => SystemAppearance::VibrantLight,
        WindowAppearance::Dark => SystemAppearance::Dark,
        WindowAppearance::VibrantDark => SystemAppearance::VibrantDark,
    }
}

#[gpui::test]
fn appearance_observer_registers_and_reads_initial_appearance(cx: &mut TestAppContext) {
    let handle = cx.add_window(ObserverView::new);
    cx.run_until_parked();

    let (initial, observed) = handle
        .read_with(cx, |view, _| (view.initial, view.observed.borrow().clone()))
        .expect("view readable");
    handle
        .update(cx, |view, window, _cx| {
            // First frame exposes the platform appearance directly; the
            // observer registration itself must not panic and records the
            // initial value.
            assert_eq!(window.appearance(), view.initial);
        })
        .expect("update");
    // GPUI's `open_window_sync` defers one initial `appearance_changed`
    // notification after the first frame (`gpui-0.3.0/src/app.rs`), so the
    // observer records the initial value once directly plus once from that
    // initial notification. Both values must match and no further duplicate
    // notifications may fire without a real appearance change.
    assert_eq!(observed.first().copied(), Some(initial));
    assert_eq!(
        observed.len(),
        2,
        "initial read + one delayed initial appearance_changed notification"
    );
    assert!(
        observed.iter().all(|a| *a == initial),
        "all initial notifications carry the platform appearance: {observed:?}"
    );
    cx.run_until_parked();
    let observed_again = handle
        .read_with(cx, |view, _| view.observed.borrow().clone())
        .expect("view readable");
    assert_eq!(
        observed_again, observed,
        "no duplicate initial appearance notifications after the first delivery"
    );

    // Initial appearance maps into the theme state deterministically.
    let initial_sys = map_appearance(initial);
    let state = ThemeState::new(ThemePreference::System, initial_sys);
    let expected = if initial_sys.is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    assert_eq!(state.mode(), expected);

    // Forced preference ignores the platform value; System resolves from it.
    let forced_dark = ThemeState::new(ThemePreference::Dark, initial_sys);
    assert_eq!(forced_dark.mode(), ThemeMode::Dark);
    let forced_light = ThemeState::new(ThemePreference::Light, initial_sys);
    assert_eq!(forced_light.mode(), ThemeMode::Light);
}
