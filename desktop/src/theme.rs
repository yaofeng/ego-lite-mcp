//! Semantic theme tokens and light/dark palettes (desktop theme rework).
//!
//! All views take `&Theme`; no view hard-codes palette constants. Token values
//! follow the approved design table and AA contrast checks (`contrast_ratio`).

use serde::{Deserialize, Serialize};

/// User theme preference persisted in `desktop-ui.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn as_str(&self) -> &'static str {
        match self {
            ThemePreference::System => "system",
            ThemePreference::Light => "light",
            ThemePreference::Dark => "dark",
        }
    }
}

/// Effective theme mode after resolving the preference against the platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }
}

/// Platform appearance value mirroring GPUI `WindowAppearance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAppearance {
    Light,
    VibrantLight,
    Dark,
    VibrantDark,
}

impl SystemAppearance {
    pub fn is_dark(&self) -> bool {
        matches!(self, SystemAppearance::Dark | SystemAppearance::VibrantDark)
    }
}

pub fn map_system_mode(appearance: SystemAppearance) -> ThemeMode {
    if appearance.is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    }
}

/// Resolve the effective mode: forced preferences ignore the system value;
/// `System` follows the platform appearance (Vibrant* normalized).
pub fn resolve(preference: ThemePreference, appearance: SystemAppearance) -> ThemeMode {
    match preference {
        ThemePreference::Light => ThemeMode::Light,
        ThemePreference::Dark => ThemeMode::Dark,
        ThemePreference::System => map_system_mode(appearance),
    }
}

/// Platform-independent theme state shared by `AppView` and unit tests: only
/// these three fields change on appearance/preference updates, never
/// `AppModel`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeState {
    pub preference: ThemePreference,
    pub system_mode: ThemeMode,
    pub theme: Theme,
}

impl Default for ThemeState {
    fn default() -> Self {
        Self::new(ThemePreference::System, SystemAppearance::Light)
    }
}

impl ThemeState {
    pub fn new(preference: ThemePreference, appearance: SystemAppearance) -> Self {
        let system_mode = map_system_mode(appearance);
        let mode = resolve(preference, appearance);
        Self {
            preference,
            system_mode,
            theme: Theme::for_mode(mode),
        }
    }

    pub fn mode(&self) -> ThemeMode {
        self.theme.mode
    }

    /// System appearance changed (observer callback). Forced Light/Dark keeps
    /// its effective theme; `system_mode` is tracked for switching back.
    pub fn apply_system_appearance(&mut self, appearance: SystemAppearance) -> bool {
        let new_system = map_system_mode(appearance);
        let new_mode = resolve(self.preference, appearance);
        let changed = new_system != self.system_mode || new_mode != self.theme.mode;
        self.system_mode = new_system;
        if new_mode != self.theme.mode {
            self.theme = Theme::for_mode(new_mode);
        }
        changed
    }

    /// Apply an explicit preference; `appearance` is the system appearance to
    /// follow when the preference is `System`.
    pub fn set_preference(&mut self, preference: ThemePreference, appearance: SystemAppearance) -> bool {
        let new_mode = resolve(preference, appearance);
        let changed = preference != self.preference || new_mode != self.theme.mode;
        self.preference = preference;
        self.system_mode = map_system_mode(appearance);
        if new_mode != self.theme.mode {
            self.theme = Theme::for_mode(new_mode);
        }
        changed
    }
}

/// Semantic colour tokens for both light and dark palettes. Values are 0xRRGGBB.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub mode: ThemeMode,
    pub bg: u32,
    pub surface: u32,
    pub surface_alt: u32,
    pub sidebar: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_muted: u32,
    pub text_faint: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub accent_hover: u32,
    pub primary: u32,
    pub primary_text: u32,
    pub primary_hover: u32,
    pub hover: u32,
    pub pressed: u32,
    pub disabled_bg: u32,
    pub disabled_text: u32,
    pub focus_ring: u32,
    pub success: u32,
    pub success_soft: u32,
    pub warning: u32,
    pub warning_soft: u32,
    pub warning_border: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub info: u32,
    pub info_soft: u32,
    pub overlay_rgb: u32,
    pub overlay_alpha: f32,
    pub shadow_rgb: u32,
    pub shadow_alpha: f32,
    pub approval_bg: u32,
    pub approval_border: u32,
    pub approval_icon_bg: u32,
    pub approval_title: u32,
    pub approval_reason: u32,
    pub approval_primary: u32,
    pub approval_primary_text: u32,
    pub approval_primary_hover: u32,
    pub small_button_bg: u32,
    pub small_button_border: u32,
    pub small_button_text: u32,
    pub avatar_claude_bg: u32,
    pub avatar_claude_fg: u32,
    pub avatar_codex_bg: u32,
    pub avatar_codex_fg: u32,
    pub avatar_default_bg: u32,
    pub avatar_default_fg: u32,
    pub hero_from: u32,
    pub hero_to: u32,
    pub brand_from: u32,
    pub brand_to: u32,
    pub mono_bg: u32,
    pub dialog_reason_bg: u32,
    pub dialog_reason_border: u32,
    pub dialog_reject_bg: u32,
    pub dialog_reject_border: u32,
    pub dialog_reject_text: u32,
    pub dialog_snapshot_bg: u32,
    pub dialog_snapshot_text: u32,
    pub dialog_close_bg: u32,
    pub dialog_close_fg: u32,
}

impl Theme {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }

    pub fn is_dark(&self) -> bool {
        self.mode == ThemeMode::Dark
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: 0xf4f6f9,
            surface: 0xffffff,
            surface_alt: 0xf8fafc,
            sidebar: 0xf9fafb,
            border: 0xe6eaf0,
            border_strong: 0xd0d7e2,
            text: 0x1d2939,
            text_muted: 0x475467,
            text_faint: 0x667085,
            accent: 0x2563eb,
            accent_soft: 0xedf2ff,
            accent_hover: 0x1d4ed8,
            primary: 0x2563eb,
            primary_text: 0xffffff,
            primary_hover: 0x1d4ed8,
            hover: 0xeff3f8,
            pressed: 0xe4eaf2,
            disabled_bg: 0xeef1f5,
            disabled_text: 0x7a8699,
            focus_ring: 0x93b4f5,
            success: 0x067a56,
            success_soft: 0xeaf8f1,
            warning: 0xb45309,
            warning_soft: 0xfff5e6,
            warning_border: 0xf2d4a7,
            danger: 0xc43232,
            danger_soft: 0xfdf0ef,
            info: 0x315b9e,
            info_soft: 0xedf4ff,
            overlay_rgb: 0x121c2d,
            overlay_alpha: 0.42,
            shadow_rgb: 0x0f172a,
            shadow_alpha: 0.10,
            approval_bg: 0xfffbf4,
            approval_border: 0xf0d3aa,
            approval_icon_bg: 0xffedd5,
            approval_title: 0x1d2939,
            approval_reason: 0x6b5b47,
            approval_primary: 0xb45309,
            approval_primary_text: 0xffffff,
            approval_primary_hover: 0x92400e,
            small_button_bg: 0xffffff,
            small_button_border: 0xe5d7c4,
            small_button_text: 0x725d43,
            avatar_claude_bg: 0xf5eadb,
            avatar_claude_fg: 0x9a5b2c,
            avatar_codex_bg: 0xe9f1f8,
            avatar_codex_fg: 0x35617f,
            avatar_default_bg: 0xdfe7f3,
            avatar_default_fg: 0x3c536f,
            hero_from: 0xffffff,
            hero_to: 0xffffff,
            brand_from: 0x4f83ff,
            brand_to: 0x2554d8,
            mono_bg: 0xf3f4f6,
            dialog_reason_bg: 0xf8fafb,
            dialog_reason_border: 0xe9ecf0,
            dialog_reject_bg: 0xffffff,
            dialog_reject_border: 0xdfe4ea,
            dialog_reject_text: 0x475467,
            dialog_snapshot_bg: 0xedf4ff,
            dialog_snapshot_text: 0x315b9e,
            dialog_close_bg: 0xf4f6f8,
            dialog_close_fg: 0x5b6678,
        }
    }

    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: 0x0b1220,
            surface: 0x111b2d,
            surface_alt: 0x16243a,
            sidebar: 0x0e1727,
            border: 0x243349,
            border_strong: 0x33455e,
            text: 0xe8eff8,
            text_muted: 0x93a5ba,
            text_faint: 0x7b8ea5,
            accent: 0x60a5fa,
            accent_soft: 0x172e4e,
            accent_hover: 0x7db8fb,
            primary: 0x2563eb,
            primary_text: 0xffffff,
            primary_hover: 0x1d4ed8,
            hover: 0x1b2a42,
            pressed: 0x223552,
            disabled_bg: 0x1a263b,
            disabled_text: 0x5c7088,
            focus_ring: 0x3b82f6,
            success: 0x3ddc97,
            success_soft: 0x12382f,
            warning: 0xf8bd62,
            warning_soft: 0x352a1b,
            warning_border: 0x574125,
            danger: 0xff8585,
            danger_soft: 0x3a1d21,
            info: 0x9cc2ff,
            info_soft: 0x172e4e,
            overlay_rgb: 0x000000,
            overlay_alpha: 0.58,
            shadow_rgb: 0x000000,
            shadow_alpha: 0.35,
            approval_bg: 0x2d251b,
            approval_border: 0x574125,
            approval_icon_bg: 0x49351e,
            approval_title: 0xf6e6cb,
            approval_reason: 0xc8b69c,
            approval_primary: 0xd88a2d,
            approval_primary_text: 0x1b1308,
            approval_primary_hover: 0xe59a3e,
            small_button_bg: 0x252b33,
            small_button_border: 0x4a443b,
            small_button_text: 0xd7c5aa,
            avatar_claude_bg: 0x38291e,
            avatar_claude_fg: 0xe8b487,
            avatar_codex_bg: 0x1c3348,
            avatar_codex_fg: 0xa8d3ee,
            avatar_default_bg: 0x24364b,
            avatar_default_fg: 0xc2d5e8,
            hero_from: 0x12243a,
            hero_to: 0x111b2d,
            brand_from: 0x2563eb,
            brand_to: 0x0f766e,
            mono_bg: 0x0e1727,
            dialog_reason_bg: 0x0e1727,
            dialog_reason_border: 0x243349,
            dialog_reject_bg: 0x16243a,
            dialog_reject_border: 0x33455e,
            dialog_reject_text: 0xdbe5f0,
            dialog_snapshot_bg: 0x172e4e,
            dialog_snapshot_text: 0x9cc2ff,
            dialog_close_bg: 0x1b2a42,
            dialog_close_fg: 0x93a5ba,
        }
    }
}

/// UI font family per platform (no bundled font files).
pub fn ui_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "PingFang SC"
    }
    #[cfg(target_os = "windows")]
    {
        "Microsoft YaHei UI"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "sans-serif"
    }
}

pub fn mono_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

fn srgb_channel(v: u32) -> f64 {
    let c = (v & 0xff) as f64 / 255.0;
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(rgb: u32) -> f64 {
    let r = srgb_channel(rgb >> 16);
    let g = srgb_channel(rgb >> 8);
    let b = srgb_channel(rgb);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG 2.x contrast ratio between two solid 0xRRGGBB colours.
pub fn contrast_ratio(fg: u32, bg: u32) -> f64 {
    let a = relative_luminance(fg);
    let b = relative_luminance(bg);
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_token(theme: &Theme, name: &str, actual: u32, light: u32, dark: u32) {
        let want = if theme.mode == ThemeMode::Light { light } else { dark };
        assert_eq!(actual, want, "{name}");
    }

    #[test]
    fn palette_tokens_match_light_and_dark_table() {
        let l = Theme::light();
        let d = Theme::dark();
        let rows: &[(&str, u32, u32, u32)] = &[
            ("bg", l.bg, 0xf4f6f9, 0x0b1220),
            ("surface", l.surface, 0xffffff, 0x111b2d),
            ("surface_alt", l.surface_alt, 0xf8fafc, 0x16243a),
            ("sidebar", l.sidebar, 0xf9fafb, 0x0e1727),
            ("border", l.border, 0xe6eaf0, 0x243349),
            ("border_strong", l.border_strong, 0xd0d7e2, 0x33455e),
            ("text", l.text, 0x1d2939, 0xe8eff8),
            ("text_muted", l.text_muted, 0x475467, 0x93a5ba),
            ("text_faint", l.text_faint, 0x667085, 0x7b8ea5),
            ("accent", l.accent, 0x2563eb, 0x60a5fa),
            ("accent_soft", l.accent_soft, 0xedf2ff, 0x172e4e),
            ("accent_hover", l.accent_hover, 0x1d4ed8, 0x7db8fb),
            ("primary", l.primary, 0x2563eb, 0x2563eb),
            ("primary_text", l.primary_text, 0xffffff, 0xffffff),
            ("primary_hover", l.primary_hover, 0x1d4ed8, 0x1d4ed8),
            ("hover", l.hover, 0xeff3f8, 0x1b2a42),
            ("pressed", l.pressed, 0xe4eaf2, 0x223552),
            ("disabled_bg", l.disabled_bg, 0xeef1f5, 0x1a263b),
            ("disabled_text", l.disabled_text, 0x7a8699, 0x5c7088),
            ("success", l.success, 0x067a56, 0x3ddc97),
            ("success_soft", l.success_soft, 0xeaf8f1, 0x12382f),
            ("warning", l.warning, 0xb45309, 0xf8bd62),
            ("warning_soft", l.warning_soft, 0xfff5e6, 0x352a1b),
            ("warning_border", l.warning_border, 0xf2d4a7, 0x574125),
            ("danger", l.danger, 0xc43232, 0xff8585),
            ("danger_soft", l.danger_soft, 0xfdf0ef, 0x3a1d21),
            ("info", l.info, 0x315b9e, 0x9cc2ff),
            ("info_soft", l.info_soft, 0xedf4ff, 0x172e4e),
            ("approval_bg", l.approval_bg, 0xfffbf4, 0x2d251b),
            ("approval_border", l.approval_border, 0xf0d3aa, 0x574125),
            ("approval_icon_bg", l.approval_icon_bg, 0xffedd5, 0x49351e),
            ("approval_title", l.approval_title, 0x1d2939, 0xf6e6cb),
            ("approval_reason", l.approval_reason, 0x6b5b47, 0xc8b69c),
            ("approval_primary", l.approval_primary, 0xb45309, 0xd88a2d),
            ("approval_primary_text", l.approval_primary_text, 0xffffff, 0x1b1308),
            ("approval_primary_hover", l.approval_primary_hover, 0x92400e, 0xe59a3e),
            ("small_button_bg", l.small_button_bg, 0xffffff, 0x252b33),
            ("small_button_border", l.small_button_border, 0xe5d7c4, 0x4a443b),
            ("small_button_text", l.small_button_text, 0x725d43, 0xd7c5aa),
            ("avatar_claude_bg", l.avatar_claude_bg, 0xf5eadb, 0x38291e),
            ("avatar_claude_fg", l.avatar_claude_fg, 0x9a5b2c, 0xe8b487),
            ("avatar_codex_bg", l.avatar_codex_bg, 0xe9f1f8, 0x1c3348),
            ("avatar_codex_fg", l.avatar_codex_fg, 0x35617f, 0xa8d3ee),
            ("avatar_default_bg", l.avatar_default_bg, 0xdfe7f3, 0x24364b),
            ("avatar_default_fg", l.avatar_default_fg, 0x3c536f, 0xc2d5e8),
            ("hero_from", l.hero_from, 0xffffff, 0x12243a),
            ("hero_to", l.hero_to, 0xffffff, 0x111b2d),
            ("brand_from", l.brand_from, 0x4f83ff, 0x2563eb),
            ("brand_to", l.brand_to, 0x2554d8, 0x0f766e),
            ("dialog_reason_bg", l.dialog_reason_bg, 0xf8fafb, 0x0e1727),
            ("dialog_reason_border", l.dialog_reason_border, 0xe9ecf0, 0x243349),
            ("dialog_reject_bg", l.dialog_reject_bg, 0xffffff, 0x16243a),
            ("dialog_reject_border", l.dialog_reject_border, 0xdfe4ea, 0x33455e),
            ("dialog_reject_text", l.dialog_reject_text, 0x475467, 0xdbe5f0),
            ("dialog_snapshot_bg", l.dialog_snapshot_bg, 0xedf4ff, 0x172e4e),
            ("dialog_snapshot_text", l.dialog_snapshot_text, 0x315b9e, 0x9cc2ff),
            ("dialog_close_bg", l.dialog_close_bg, 0xf4f6f8, 0x1b2a42),
            ("dialog_close_fg", l.dialog_close_fg, 0x5b6678, 0x93a5ba),
            ("overlay", l.overlay_rgb, 0x121c2d, 0x000000),
            ("shadow", l.shadow_rgb, 0x0f172a, 0x000000),
            ("focus_ring", l.focus_ring, 0x93b4f5, 0x3b82f6),
            ("mono_bg", l.mono_bg, 0xf3f4f6, 0x0e1727),
        ];
        for &(name, actual_light, want_light, want_dark) in rows {
            assert_token(&l, name, actual_light, want_light, want_dark);
        }
        // Re-check the remaining dark values against the same table.
        let dark_rows: &[(&str, u32, u32)] = &[
            ("bg", d.bg, 0x0b1220), ("surface", d.surface, 0x111b2d), ("surface_alt", d.surface_alt, 0x16243a),
            ("sidebar", d.sidebar, 0x0e1727), ("border", d.border, 0x243349), ("border_strong", d.border_strong, 0x33455e),
            ("text", d.text, 0xe8eff8), ("text_muted", d.text_muted, 0x93a5ba), ("text_faint", d.text_faint, 0x7b8ea5),
            ("accent", d.accent, 0x60a5fa), ("accent_soft", d.accent_soft, 0x172e4e), ("accent_hover", d.accent_hover, 0x7db8fb),
            ("primary", d.primary, 0x2563eb), ("primary_text", d.primary_text, 0xffffff), ("primary_hover", d.primary_hover, 0x1d4ed8),
            ("hover", d.hover, 0x1b2a42), ("pressed", d.pressed, 0x223552), ("disabled_bg", d.disabled_bg, 0x1a263b),
            ("disabled_text", d.disabled_text, 0x5c7088), ("success", d.success, 0x3ddc97), ("success_soft", d.success_soft, 0x12382f),
            ("warning", d.warning, 0xf8bd62), ("warning_soft", d.warning_soft, 0x352a1b), ("warning_border", d.warning_border, 0x574125),
            ("danger", d.danger, 0xff8585), ("danger_soft", d.danger_soft, 0x3a1d21), ("info", d.info, 0x9cc2ff),
            ("info_soft", d.info_soft, 0x172e4e), ("approval_bg", d.approval_bg, 0x2d251b), ("approval_border", d.approval_border, 0x574125),
            ("approval_icon_bg", d.approval_icon_bg, 0x49351e), ("approval_title", d.approval_title, 0xf6e6cb), ("approval_reason", d.approval_reason, 0xc8b69c),
            ("approval_primary", d.approval_primary, 0xd88a2d), ("approval_primary_text", d.approval_primary_text, 0x1b1308), ("approval_primary_hover", d.approval_primary_hover, 0xe59a3e),
            ("small_button_bg", d.small_button_bg, 0x252b33), ("small_button_border", d.small_button_border, 0x4a443b), ("small_button_text", d.small_button_text, 0xd7c5aa),
            ("avatar_claude_bg", d.avatar_claude_bg, 0x38291e), ("avatar_claude_fg", d.avatar_claude_fg, 0xe8b487), ("avatar_codex_bg", d.avatar_codex_bg, 0x1c3348),
            ("avatar_codex_fg", d.avatar_codex_fg, 0xa8d3ee), ("avatar_default_bg", d.avatar_default_bg, 0x24364b), ("avatar_default_fg", d.avatar_default_fg, 0xc2d5e8),
            ("hero_from", d.hero_from, 0x12243a), ("hero_to", d.hero_to, 0x111b2d), ("brand_from", d.brand_from, 0x2563eb),
            ("brand_to", d.brand_to, 0x0f766e), ("dialog_reason_bg", d.dialog_reason_bg, 0x0e1727), ("dialog_reason_border", d.dialog_reason_border, 0x243349),
            ("dialog_reject_bg", d.dialog_reject_bg, 0x16243a), ("dialog_reject_border", d.dialog_reject_border, 0x33455e), ("dialog_reject_text", d.dialog_reject_text, 0xdbe5f0),
            ("dialog_snapshot_bg", d.dialog_snapshot_bg, 0x172e4e), ("dialog_snapshot_text", d.dialog_snapshot_text, 0x9cc2ff), ("dialog_close_bg", d.dialog_close_bg, 0x1b2a42),
            ("dialog_close_fg", d.dialog_close_fg, 0x93a5ba), ("overlay", d.overlay_rgb, 0x000000), ("shadow", d.shadow_rgb, 0x000000),
            ("focus_ring", d.focus_ring, 0x3b82f6), ("mono_bg", d.mono_bg, 0x0e1727),
        ];
        for &(name, actual, want) in dark_rows {
            assert_eq!(actual, want, "dark {name}");
        }
        assert!((l.overlay_alpha - 0.42).abs() < 1e-6);
        assert!((d.overlay_alpha - 0.58).abs() < 1e-6);
    }

    #[test]
    fn theme_preference_resolution_matrix() {
        use ThemeMode::{Dark as DM, Light as LM};
        use ThemePreference::{Dark as PD, Light as PL, System as PS};
        use SystemAppearance::{Dark as AD, Light as AL, VibrantDark as AVD, VibrantLight as AVL};
        for (pref, app, want) in [
            (PS, AL, LM), (PS, AVL, LM), (PS, AD, DM), (PS, AVD, DM),
            (PL, AL, LM), (PL, AD, LM), (PL, AVD, LM),
            (PD, AL, DM), (PD, AVL, DM), (PD, AD, DM),
        ] {
            assert_eq!(resolve(pref, app), want, "pref={pref:?} app={app:?}");
        }
        assert_eq!(ThemePreference::default(), ThemePreference::System);
    }

    #[test]
    fn key_text_contrast_meets_aa() {
        let pairs = |t: &Theme| {
            vec![
                ("text/surface", t.text, t.surface),
                ("text/bg", t.text, t.bg),
                ("text/sidebar", t.text, t.sidebar),
                ("muted/surface", t.text_muted, t.surface),
                ("muted/bg", t.text_muted, t.bg),
                ("muted/surface_alt", t.text_muted, t.surface_alt),
                ("faint/surface", t.text_faint, t.surface),
                ("faint/bg", t.text_faint, t.bg),
                ("faint/surface_alt", t.text_faint, t.surface_alt),
                ("accent/accent_soft", t.accent, t.accent_soft),
                ("success/success_soft", t.success, t.success_soft),
                ("warning/warning_soft", t.warning, t.warning_soft),
                ("danger/danger_soft", t.danger, t.danger_soft),
                ("info/info_soft", t.info, t.info_soft),
                ("approval_title/approval_bg", t.approval_title, t.approval_bg),
                ("approval_reason/approval_bg", t.approval_reason, t.approval_bg),
                ("approval_primary_text/approval_primary", t.approval_primary_text, t.approval_primary),
                ("primary_text/primary", t.primary_text, t.primary),
                ("small_button_text/small_button_bg", t.small_button_text, t.small_button_bg),
                ("dialog_reject_text/dialog_reject_bg", t.dialog_reject_text, t.dialog_reject_bg),
                ("dialog_snapshot_text/dialog_snapshot_bg", t.dialog_snapshot_text, t.dialog_snapshot_bg),
                ("dialog_close_fg/dialog_close_bg", t.dialog_close_fg, t.dialog_close_bg),
            ]
        };
        for theme in [Theme::light(), Theme::dark()] {
            for (name, fg, bg) in pairs(&theme) {
                let ratio = contrast_ratio(fg, bg);
                assert!(ratio >= 4.5, "{:?} {name}: {ratio:.2} < 4.5", theme.mode);
            }
        }
        // Large display numbers on surface use text token, comfortably >= 3.
        assert!(contrast_ratio(Theme::light().text, Theme::light().surface) >= 3.0);
        assert!(contrast_ratio(Theme::dark().text, Theme::dark().surface) >= 3.0);
    }

    #[test]
    fn apply_system_appearance_updates_theme_and_preserves_model() {
        use crate::model::{AppModel, RequestKind};
        use serde_json::json;
        let mut model = AppModel::default();
        model.select_workspace(crate::model::Workspace::History);
        model.keys.show_wizard = true;
        model.keys.wizard.name = "draft-key".into();
        model.keys.wizard.allowed_domains = "example.com".into();
        model.keys.wizard.advanced_ack = true;
        model.keys.edit.profile = "工作".into();
        model.settings.form.listen_port = "38999".into();
        model.settings.form.retention_days = "45".into();
        model.audit.filter_form.tool = "navigate".into();
        model
            .apply_result(
                RequestKind::SessionsList,
                Ok(json!({"sessions": [{"id": "s1", "state": "waiting_user", "ownership": "agentDelegatedToUser", "profile": "工作"}]})),
            );
        model
            .apply_result(
                RequestKind::ApprovalsList,
                Ok(json!({"approvals": [{"id": "appr_1", "session_id": "s1", "key_id": "k1", "reason": "r", "status": "awaiting_user_approval", "created_at": "2026-12-18T15:00:00Z", "expires_at": "2026-12-18T15:02:00Z"}]})),
            );
        let now = crate::model::parse_rfc3339_utc("2026-12-18T15:00:22Z").unwrap();
        model.sessions.open_approval_dialog("appr_1", now).unwrap();
        assert_eq!(model.sessions.dialog.as_ref().unwrap().remaining_seconds, 98);
        let before = model.clone();
        let mut state = ThemeState::new(ThemePreference::System, SystemAppearance::Light);
        assert!(state.apply_system_appearance(SystemAppearance::Dark));
        assert_eq!(state.theme.mode, ThemeMode::Dark);
        assert_eq!(model, before);
        assert_eq!(model.sessions.dialog.as_ref().unwrap().remaining_seconds, 98);
        // T+10s tick then switch theme: remaining only decreases by 10s.
        model.sessions.tick_approval(now + 10);
        let after_tick = model.clone();
        let mut state2 = ThemeState::new(ThemePreference::Dark, SystemAppearance::Dark);
        state2.set_preference(ThemePreference::Light, SystemAppearance::Dark);
        state2.apply_system_appearance(SystemAppearance::VibrantLight);
        assert_eq!(model, after_tick);
        assert_eq!(model.sessions.dialog.as_ref().unwrap().remaining_seconds, 88);
        assert!(!model.sessions.dialog.as_ref().unwrap().expired);
        // Expiry blocks explicit decisions and never auto-decides.
        model.sessions.tick_approval(now + 200);
        assert!(model.sessions.dialog.as_ref().unwrap().expired);
        assert!(model.approval_decision_request(true).is_err());
        assert_eq!(model.sessions.approvals[0].status, "awaiting_user_approval");
    }

    #[test]
    fn forced_preference_ignores_system_change() {
        let mut st = ThemeState::new(ThemePreference::Dark, SystemAppearance::Light);
        assert_eq!(st.mode(), ThemeMode::Dark);
        st.apply_system_appearance(SystemAppearance::Light);
        assert_eq!(st.mode(), ThemeMode::Dark);
        st.apply_system_appearance(SystemAppearance::VibrantLight);
        assert_eq!(st.mode(), ThemeMode::Dark);
        st.set_preference(ThemePreference::Light, SystemAppearance::Dark);
        assert_eq!(st.mode(), ThemeMode::Light);
        st.apply_system_appearance(SystemAppearance::Dark);
        assert_eq!(st.mode(), ThemeMode::Light);
    }

    #[test]
    fn system_preference_follows_system_change() {
        let mut st = ThemeState::new(ThemePreference::System, SystemAppearance::Light);
        assert_eq!(st.mode(), ThemeMode::Light);
        st.apply_system_appearance(SystemAppearance::Dark);
        assert_eq!(st.mode(), ThemeMode::Dark);
        st.apply_system_appearance(SystemAppearance::VibrantLight);
        assert_eq!(st.mode(), ThemeMode::Light);
        st.apply_system_appearance(SystemAppearance::VibrantDark);
        assert_eq!(st.mode(), ThemeMode::Dark);
        // Forced pref then back to system re-reads current appearance.
        st.set_preference(ThemePreference::Light, SystemAppearance::Dark);
        assert_eq!(st.mode(), ThemeMode::Light);
        st.set_preference(ThemePreference::System, SystemAppearance::Dark);
        assert_eq!(st.mode(), ThemeMode::Dark);
    }

    #[test]
    fn theme_state_transitions_preserve_forced_preference() {
        let mut st = ThemeState::new(ThemePreference::System, SystemAppearance::Light);
        assert_eq!(st.mode(), ThemeMode::Light);
        assert!(st.apply_system_appearance(SystemAppearance::Dark));
        assert_eq!(st.mode(), ThemeMode::Dark);
        assert_eq!(st.system_mode, ThemeMode::Dark);
        // Forced light ignores system change.
        assert!(st.set_preference(ThemePreference::Light, SystemAppearance::Dark));
        assert_eq!(st.mode(), ThemeMode::Light);
        st.apply_system_appearance(SystemAppearance::VibrantDark);
        assert_eq!(st.mode(), ThemeMode::Light);
        // Back to system immediately follows current appearance.
        st.set_preference(ThemePreference::System, SystemAppearance::Dark);
        assert_eq!(st.mode(), ThemeMode::Dark);
        // Forced dark on vibrant light.
        st.set_preference(ThemePreference::Dark, SystemAppearance::VibrantLight);
        assert_eq!(st.mode(), ThemeMode::Dark);
        assert_eq!(st.system_mode, ThemeMode::Light);
    }
}
