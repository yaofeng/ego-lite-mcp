#![recursion_limit = "512"]
//! EgoLite MCP desktop control panel (M0/S1 prototype).
//!
//! The crate is split so the IPC and sidecar process-management logic can be
//! unit-tested on any host, while the GPUI window and tray integration only
//! compile on macOS and Windows.

pub mod brand;
pub mod build_info;
pub mod instance;
pub mod ipc;
pub mod locate;
pub mod model;
pub mod notifications;
pub mod sidecar;
pub mod sidecar_slot;
pub mod text_edit;
pub mod theme;
pub mod tray_protocol;
pub mod ui_model;
pub mod ui_prefs;

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod app;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod views;

#[cfg(all(target_os = "macos", feature = "acceptance"))]
pub mod acceptance;