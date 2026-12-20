//! EgoLite MCP brand icon assets (confirmed proposal 2 — Remote Window).
//!
//! The same SVG source (`design/app-icon.svg`) produces:
//!   * `packaging/icons/EgoLiteMCP.icns` — macOS app bundle icon,
//!   * `packaging/icons/EgoLiteMCP.ico` — embedded Windows executable icon,
//!   * `desktop/assets/app-icon-128.png` — sidebar brand mark in the GPUI shell,
//!   * `desktop/assets/tray-icon-32.png` — native tray icon.
//!
//! The PNGs are derived from the full-bleed crop `design/app-icon-fullbleed.svg`
//! (the rounded tile fills the square), so the sidebar and tray show the icon
//! at the same 32 px footprint the old `E` tile occupied.

/// Full-bleed 128 px PNG used by the sidebar brand mark (32 px logical size).
pub const APP_ICON_PNG: &[u8] = include_bytes!("../assets/app-icon-128.png");
/// Full-bleed 32 px PNG used for the native tray icon.
pub const TRAY_ICON_PNG: &[u8] = include_bytes!("../assets/tray-icon-32.png");

pub const APP_ICON_PNG_SIZE: u32 = 128;
pub const TRAY_ICON_PNG_SIZE: u32 = 32;
/// Sidebar brand mark size in logical pixels (replaces the old gradient `E` tile).
pub const SIDEBAR_ICON_PX: f32 = 32.0;

/// Convert straight RGBA8 bytes to GPUI's straight BGRA byte order.
pub fn swap_rgba_to_bgra(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

/// Decode the tray PNG into the RGBA buffer expected by `tray_icon::Icon::from_rgba`.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn tray_icon_rgba() -> Result<(u32, u32, Vec<u8>), String> {
    let image = image::load_from_memory_with_format(TRAY_ICON_PNG, image::ImageFormat::Png)
        .map_err(|err| format!("decode tray icon: {err}"))?
        .to_rgba8();
    let (width, height) = image.dimensions();
    Ok((width, height, image.into_raw()))
}

/// Full-color sidebar brand mark for `gpui::img(...)`; decoded once per process.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn sidebar_icon_image() -> std::sync::Arc<gpui::RenderImage> {
    use std::sync::{Arc, OnceLock};

    static ICON: OnceLock<Arc<gpui::RenderImage>> = OnceLock::new();
    ICON.get_or_init(|| {
        let mut image = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
            .expect("embedded sidebar app icon must decode")
            .to_rgba8();
        // GPUI's RenderImage expects BGRA byte order (same swap as gpui's
        // decode_static_image_from_decoder).
        swap_rgba_to_bgra(&mut image);
        let frame = image::Frame::new(image);
        Arc::new(gpui::RenderImage::new(vec![frame]))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
        assert_eq!(&bytes[12..16], b"IHDR", "PNG IHDR chunk");
        let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        (width, height)
    }

    #[test]
    fn embedded_png_dimensions_match_brand_spec() {
        assert_eq!(
            png_dimensions(APP_ICON_PNG),
            (APP_ICON_PNG_SIZE, APP_ICON_PNG_SIZE)
        );
        assert_eq!(
            png_dimensions(TRAY_ICON_PNG),
            (TRAY_ICON_PNG_SIZE, TRAY_ICON_PNG_SIZE)
        );
    }

    #[test]
    fn rgba_to_bgra_swaps_red_and_blue_only() {
        let mut pixels = vec![0x2a, 0x55, 0xcc, 0x80, 0xff, 0xff, 0xff, 0xff];
        swap_rgba_to_bgra(&mut pixels);
        assert_eq!(
            pixels,
            vec![0xcc, 0x55, 0x2a, 0x80, 0xff, 0xff, 0xff, 0xff]
        );
    }

    #[test]
    fn packaged_icon_files_have_expected_magic_and_sources_exist() {
        let icns = include_bytes!("../../packaging/icons/EgoLiteMCP.icns");
        assert_eq!(&icns[..4], b"icns", "macOS .icns magic");
        let ico = include_bytes!("../../packaging/icons/EgoLiteMCP.ico");
        assert_eq!(&ico[..4], &[0, 0, 1, 0], "Windows .ico header");
        let svg = include_str!("../../design/app-icon.svg");
        assert!(svg.contains("viewBox=\"0 0 1024 1024\""));
        assert!(svg.contains("translate(228.00 342.19) scale(28.5)"));
        let full = include_str!("../../design/app-icon-fullbleed.svg");
        assert!(full.contains("viewBox=\"76 76 872 872\""));
    }
}
