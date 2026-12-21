//! 监听与权限 workspace: unified 「监听模式与接入配置」 panel (mode cards with
//! constraint summaries, live field linkage, URL preview, pre-validation,
//! whitelists), plus data policy and persisted summary.

use gpui::{
    AnyElement, Bounds, Context, ElementId, FontWeight, IntoElement, KeyDownEvent, MouseButton,
    Pixels, ShapedLine, SharedString, TextAlign, canvas, div, fill, point, prelude::*, px, rgb,
};

use super::{
    card_bg, checkbox_row, error_box, faint, icon_button, info_box, risk_badge,
    secondary_button, selectable_chip, subheading,
};
use crate::app::AppView;
use crate::model::{
    AppModel, LISTEN_HOST_CUSTOM_LABEL, NETWORK_MODES, RiskLevel, TextFieldId,
    network_mode_risk, network_mode_summary,
};
use crate::theme::Theme;

const HOST_PRESET_OPTIONS: [(&str, &str); 3] = [
    ("127.0.0.1", "settings-host-loopback"),
    ("0.0.0.0", "settings-host-v4-any"),
    ("::", "settings-host-v6-any"),
];

const HOST_DROPDOWN_TOGGLE_HINT: &str = "选择监听地址";
const HOST_SUGGESTION_HINT: &str = "应用 URL 建议到白名单";
const HOST_CUSTOM_PLACEHOLDER: &str = "输入自定义 IP";
const HOST_INPUT_CARET_WIDTH: f32 = 1.5;
/// Port column width sized for seven 12px digits (~47.4px) plus the shared
/// text field's 10px horizontal padding and 1px border on each side.
const SETTINGS_PORT_COL_WIDTH: f32 = 80.0;

struct HostInputPaint {
    line: ShapedLine,
    line_height: Pixels,
    scroll_x: f32,
    caret_visible_x: f32,
    focused: bool,
}

/// Options panel rendered in the root overlay for the listen-address select:
/// the three existing presets in order followed by the editable custom entry.
pub(crate) fn render_host_dropdown(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let form = &model.settings.form;
    let custom_selected = form.is_custom_listen_host();
    let mut panel = div()
        .id("settings-host-dropdown-panel")
        .w_full()
        .p(px(6.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border_strong))
        .rounded(px(10.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .occlude();
    for (value, id) in HOST_PRESET_OPTIONS {
        let selected = !custom_selected && form.listen_host.trim() == value;
        let value_owned = value.to_string();
        let mut row = div()
            .id(id)
            .px(px(8.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .bg(rgb(if selected { theme.accent_soft } else { theme.surface }))
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .role(gpui::Role::Button)
            .aria_label(format!("监听地址 {value}"))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.select_listen_host_preset(window, cx, &value_owned);
            }))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(if selected { theme.accent } else { theme.text }))
                    .child(value),
            );
        if selected {
            row = row.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme.accent))
                    .child("✓"),
            );
        }
        panel = panel.child(view.record_control(id, row));
    }
    let mut custom_row = div()
        .id("settings-host-custom")
        .px(px(8.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .bg(rgb(if custom_selected {
            theme.accent_soft
        } else {
            theme.surface
        }))
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .role(gpui::Role::Button)
        .aria_label(format!("监听地址 {LISTEN_HOST_CUSTOM_LABEL}"))
        .on_click(cx.listener(|view, _, window, cx| view.select_custom_listen_host(window, cx)))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(if custom_selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if custom_selected {
                    theme.accent
                } else {
                    theme.text
                }))
                .child(LISTEN_HOST_CUSTOM_LABEL),
        );
    if custom_selected {
        custom_row = custom_row.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme.accent))
                .child("✓"),
        );
    }
    panel = panel.child(view.record_control("settings-host-custom", custom_row));
    view.record_control("settings-host-dropdown-panel", panel)
        .into_any_element()
}

fn host_preset_select(
    _view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let value = model.settings.form.listen_host.clone();
    let open = model.settings.listen_host_dropdown_open;
    div()
        .id("settings-host-select")
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(if open {
            theme.accent
        } else {
            theme.border_strong
        }))
        .rounded(px(8.0))
        .cursor_pointer()
        .role(gpui::Role::Button)
        .aria_label(format!("监听地址 {value}，点击选择"))
        .on_click(cx.listener(|view, _, _, cx| view.toggle_listen_host_dropdown(cx)))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme.text))
                .truncate()
                .child(value),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(11.0))
                .text_color(rgb(theme.text_faint))
                .child("▾"),
        )
        .into_any_element()
}

fn host_custom_input(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let form = &model.settings.form;
    let value = form.listen_host.clone();
    let focused = view.focused_field == Some(TextFieldId::SettingsHost);
    let selected_all = focused && form.host_select_all;
    let focus = view.field_focus(TextFieldId::SettingsHost);
    let empty = value.is_empty();
    let text_color = if empty {
        rgb(theme.text_muted)
    } else {
        rgb(theme.text)
    };
    let caret_color = theme.accent;
    let metrics_slot = view.settings_host_input_metrics.clone();
    let value_for_paint = value.clone();
    let cursor_for_paint = form.host_cursor;
    let focused_for_paint = focused;
    let input_canvas = canvas(
        move |bounds, window, _cx| {
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let line_height = window.pixel_snap(
                style
                    .line_height
                    .to_pixels(font_size.into(), window.rem_size()),
            );
            let display_text: SharedString = if value_for_paint.is_empty() {
                HOST_CUSTOM_PLACEHOLDER.into()
            } else if value_for_paint.contains('\n') || value_for_paint.contains('\r') {
                // Keep malformed loaded values on one line; ASCII newline bytes
                // map 1:1 to spaces so byte cursor offsets stay valid.
                value_for_paint
                    .chars()
                    .map(|ch| if matches!(ch, '\n' | '\r') { ' ' } else { ch })
                    .collect::<String>()
                    .into()
            } else {
                value_for_paint.clone().into()
            };
            let cursor_byte = if value_for_paint.is_empty() {
                0
            } else {
                let mut cursor = cursor_for_paint.min(value_for_paint.len());
                while cursor > 0 && !value_for_paint.is_char_boundary(cursor) {
                    cursor -= 1;
                }
                cursor
            };
            let run = style.to_run(display_text.len());
            let line = window
                .text_system()
                .shape_line(display_text, font_size, &[run.clone()], None);
            let text_width = line.width().as_f32();
            let view_width = bounds.size.width.as_f32();
            let caret_x = if value_for_paint.is_empty() {
                0.0
            } else {
                line.x_for_index(cursor_byte).as_f32()
            };
            let previous_scroll = metrics_slot
                .borrow()
                .as_ref()
                .map(|metrics| metrics.scroll_x)
                .unwrap_or(0.0);
            let margin = 4.0_f32.min(view_width / 4.0);
            let max_scroll = (text_width + margin - view_width).max(0.0);
            let mut scroll_x = previous_scroll.clamp(0.0, max_scroll);
            if focused_for_paint {
                if caret_x < scroll_x + margin {
                    scroll_x = (caret_x - margin).clamp(0.0, max_scroll);
                } else if caret_x > scroll_x + view_width - margin {
                    scroll_x = (caret_x + margin - view_width).clamp(0.0, max_scroll);
                }
            }
            let scroll_x = scroll_x.clamp(0.0, max_scroll);
            let caret_visible_x = caret_x - scroll_x;
            *metrics_slot.borrow_mut() = Some(crate::app::SettingsHostInputMetrics {
                content_bounds: bounds,
                text: value_for_paint.clone(),
                line: line.clone(),
                cursor: cursor_byte,
                caret_x,
                caret_visible_x,
                scroll_x,
                text_width,
                view_width,
                font_size,
                run,
            });
            HostInputPaint {
                line,
                line_height,
                scroll_x,
                caret_visible_x,
                focused: focused_for_paint,
            }
        },
        move |bounds, state, window, cx| {
            let origin = point(bounds.origin.x - px(state.scroll_x), bounds.origin.y);
            let _ = state.line.paint(
                origin,
                state.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if state.focused {
                let caret_left = bounds.origin.x + px(state.caret_visible_x);
                let caret_bounds = Bounds::from_corners(
                    point(caret_left, bounds.top() + px(1.5)),
                    point(
                        caret_left + px(HOST_INPUT_CARET_WIDTH),
                        bounds.bottom() - px(1.5),
                    ),
                );
                window.paint_quad(fill(caret_bounds, rgb(caret_color)));
            }
        },
    );
    div()
        .id(ElementId::Name(SharedString::from(
            "settings-host-custom-input",
        )))
        .track_focus(&focus)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                view.focus_field(TextFieldId::SettingsHost, window, cx);
                if let Some(cursor) = view.settings_host_cursor_at(event.position, window) {
                    let mut model = view.model.borrow_mut();
                    model.settings.form.set_listen_host_cursor(cursor);
                    drop(model);
                    view.sync_settings_host_field_edit(window);
                    cx.notify();
                }
            }),
        )
        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
            view.on_field_key(TextFieldId::SettingsHost, event, window, cx);
        }))
        .w_full()
        .min_w(px(0.0))
        .px(px(10.0))
        .py(px(7.0))
        .bg(rgb(if selected_all {
            theme.accent_soft
        } else {
            theme.surface
        }))
        .text_color(text_color)
        .text_size(px(12.0))
        .border_1()
        .border_color(rgb(if focused {
            theme.focus_ring
        } else {
            theme.border_strong
        }))
        .rounded(px(8.0))
        .cursor_text()
        .aria_label("监听地址（自定义 IP）")
        .child(
            div()
                .relative()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .opacity(0.0)
                        .child(SharedString::from("0")),
                )
                .child(
                    input_canvas
                        .absolute()
                        .top(px(0.0))
                        .left(px(0.0))
                        .size_full(),
                ),
        )
}

fn host_custom_control(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    view.record_icon_hint("settings-host-dropdown-toggle", HOST_DROPDOWN_TOGGLE_HINT);
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(view.record_control_in_wrapper(
            "settings-host-custom-input",
            div().flex_1().min_w(px(0.0)).flex().flex_col(),
            host_custom_input(view, model, theme, cx),
        ))
        .child(view.record_control_flex_none(
            "settings-host-dropdown-toggle",
            icon_button(
                "settings-host-dropdown-toggle",
                "▾",
                HOST_DROPDOWN_TOGGLE_HINT,
                theme,
            )
            .on_click(cx.listener(|view, _, _, cx| view.toggle_listen_host_dropdown(cx))),
        ))
        .into_any_element()
}

fn listen_host_field(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let control = if model.settings.form.is_custom_listen_host() {
        host_custom_control(view, model, theme, cx)
    } else {
        host_preset_select(view, model, theme, cx)
    };
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(faint("监听地址（IP）", theme))
        .child(view.record_control_in_wrapper(
            "field-settings-host",
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            view.track_settings_host_bounds(control),
        ))
}

fn risk_colors(theme: &Theme, level: RiskLevel) -> (u32, u32, u32) {
    match level {
        RiskLevel::Info => (theme.accent_soft, theme.accent, theme.accent),
        RiskLevel::Warning => (theme.warning_soft, theme.warning, theme.warning_border),
        RiskLevel::Danger => (theme.danger_soft, theme.danger, theme.danger),
    }
}

fn display_list_value(value: &str) -> String {
    if value.trim().is_empty() {
        "（空）".to_string()
    } else {
        value.to_string()
    }
}

/// Unified settings field: label + input with consistent vertical spacing,
/// full-width input, and recorded bounds (`field-{key}`) for acceptance.
fn settings_field(
    label: &str,
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    settings_field_with_min_input_width(
        label,
        view,
        model,
        theme,
        id,
        placeholder,
        cx,
        None,
    )
}

fn settings_field_with_min_input_width(
    label: &str,
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
    min_input_width: Option<f32>,
) -> impl IntoElement {
    let mut input = super::text_field(view, model, theme, id, placeholder, cx).w_full();
    if let Some(min_width) = min_input_width {
        input = input.min_w(px(min_width));
    }
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(faint(label, theme))
        .child(view.record_control_in_wrapper(
            format!("field-{}", id.key()),
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            input,
        ))
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> impl IntoElement {
    let two_by_two_modes = window_width < 1100.0;
    let settings = &model.settings;
    let form = &settings.form;
    let preview = form.url_preview();
    let validation = form.pre_validate();
    let summary = network_mode_summary(&form.network_mode);
    let risk = network_mode_risk(&form.network_mode);
    let (risk_bg, risk_fg, risk_border) = risk_colors(theme, risk.level);

    let mut content = div().flex().flex_col().gap(px(14.0)).w_full();

    // ---- Unified listen mode / access config panel ----
    let mut config = card_bg(theme)
        .p(px(15.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(subheading("监听模式与接入配置", theme).flex_none())
                .child(view.record_control_in_wrapper(
                    "settings-config-description",
                    div().flex_1().min_w(px(0.0)),
                    faint(
                        "选择模式会立即更新监听 IP、Host 白名单、allowed_origins 与外部接入 URL 草稿，保存后生效",
                        theme,
                    )
                    .w_full()
                    .min_w(px(0.0)),
                )),
        );
    if let Some(err) = &settings.error {
        config = config.child(error_box(err, theme));
    }

    // Mode cards with constraint summaries (uniform height, 4x1 on wide
    // screens and 2x2 below 1100px).
    let mut mode_cards: Vec<gpui::AnyElement> = Vec::with_capacity(NETWORK_MODES.len());
    for mode in NETWORK_MODES {
        let selected = form.network_mode == mode;
        let s = network_mode_summary(mode);
        let r = network_mode_risk(mode);
        let (bg, border) = if selected {
            (theme.accent_soft, theme.accent)
        } else {
            (theme.surface_alt, theme.border)
        };
        let m = mode.to_string();
        let card = div()
            .id(super::named_id("net-mode", mode))
            .w_full()
            .min_w(px(0.0))
            .h(px(116.0))
            .p(px(10.0))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .rounded(px(10.0))
            .overflow_hidden()
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.set_network_mode(cx, &m)))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(risk_badge(r.level, theme).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if selected { theme.accent } else { theme.text }))
                            .truncate()
                            .child(s.title),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text_faint))
                    .line_clamp(2)
                    .child(s.allowed_addresses),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text_faint))
                    .line_clamp(2)
                    .child(s.transport),
            );
        let min_card_w = if two_by_two_modes { 140.0 } else { 170.0 };
        mode_cards.push(
            view.record_control_in_wrapper(
                format!("net-mode-{mode}"),
                div().flex_1().min_w(px(min_card_w)).flex().flex_col(),
                card,
            )
            .into_any_element(),
        );
    }
    let modes = if two_by_two_modes {
        let mut iter = mode_cards.into_iter();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(iter.next().expect("loopback card"))
                    .child(iter.next().expect("vpn card")),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(iter.next().expect("reverse_proxy card"))
                    .child(iter.next().expect("dev_plaintext card")),
            )
    } else {
        let mut row = div().w_full().flex().flex_row().gap(px(8.0));
        for card in mode_cards {
            row = row.child(card);
        }
        row
    };
    config = config.child(modes);

    // Selected mode details + risk.
    config = config.child(
        div()
            .p(px(11.0))
            .bg(rgb(risk_bg))
            .border_1()
            .border_color(rgb(risk_border))
            .rounded(px(10.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(risk_badge(risk.level, theme))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(risk_fg))
                            .child(risk.title),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(risk_fg))
                    .child(risk.body),
            )
            .child(faint(format!("允许监听地址：{}", summary.allowed_addresses), theme))
            .child(faint(format!("传输方式：{} · URL 来源：{}", summary.transport, summary.url_source), theme))
            .child(faint(format!("Host 白名单：{} · Origin：{}", summary.host_role, summary.origin_role), theme)),
    );

    // Live chain preview.
    let local_display = if preview.local_url.is_empty() {
        "（待填写监听地址与端口）".to_string()
    } else {
        preview.local_url.clone()
    };
    config = config.child(
        div()
            .w_full()
            .min_w(px(0.0))
            .p(px(11.0))
            .bg(rgb(theme.mono_bg))
            .rounded(px(9.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(faint("配置链路预览（保存后生效）", theme))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(11.5))
                    .text_color(rgb(theme.text))
                    .child(form.chain_preview_text()),
            ),
    );

    // Effective + local URL rows.
    let effective_url = settings.effective_url();
    let effective_display = if effective_url.is_empty() {
        "未设置可复制的外部接入 URL".to_string()
    } else {
        effective_url.clone()
    };
    let persisted_local = if !settings.local_url.is_empty() {
        settings.local_url.clone()
    } else if !settings.listen_addr.is_empty() {
        format!("http://{}/mcp", settings.listen_addr)
    } else {
        local_display.clone()
    };
    config = config
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(faint("实际接入 URL（当前已生效）", theme))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .px(px(10.0))
                                .py(px(8.0))
                                .bg(rgb(theme.mono_bg))
                                .rounded(px(8.0))
                                .text_size(px(12.5))
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(if effective_url.is_empty() {
                                    theme.warning
                                } else {
                                    theme.text
                                }))
                                .truncate()
                                .child(effective_display),
                        )
                        .child(
                            view.record_control(
                                "settings-copy-url",
                                secondary_button("settings-copy-url", "复制 URL", theme)
                                    .on_click(cx.listener(|view, _, _, cx| view.copy_url(cx))),
                            ),
                        ),
                )
                .child(faint(
                    if persisted_local.is_empty() {
                        "本机服务地址：等待配置".to_string()
                    } else {
                        format!("本机服务地址：{persisted_local}（sidecar 实际绑定位置）")
                    },
                    theme,
                )),
        )
        .child({
            let host_col = div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .child(listen_host_field(view, model, theme, cx));
            let port_col = div()
                .w(px(SETTINGS_PORT_COL_WIDTH))
                .flex_none()
                .flex()
                .flex_col()
                .child(settings_field_with_min_input_width(
                    "监听端口",
                    view,
                    model,
                    theme,
                    TextFieldId::SettingsPort,
                    "38471",
                    cx,
                    Some(0.0),
                ));
            let listen_inputs = div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(host_col)
                .child(port_col);
            let external_field = settings_field(
                "外部接入 URL（反向代理必填 HTTPS，其他模式可选）",
                view,
                model,
                theme,
                TextFieldId::SettingsExternalUrl,
                "https://mcp.example.test/mcp",
                cx,
            );
            let listen_row = if window_width >= 900.0 {
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(listen_inputs),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(external_field),
                    )
            } else {
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(listen_inputs)
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(external_field),
                    )
            };
            view.record_control_in_wrapper(
                "settings-listen-row",
                div().w_full().min_w(px(0.0)).flex().flex_col(),
                listen_row,
            )
        });

    if form.network_mode == "dev_plaintext" {
        config = config.child(view.record_control(
            "dev-allow-remote",
            checkbox_row(
                "dev-allow-remote",
                "我确认允许非回环地址上的开发明文 HTTP（dev_allow_plaintext_remote）",
                form.dev_allow_plaintext_remote,
                theme,
                cx,
                |view, cx| view.toggle_dev_allow(cx),
            ),
        ));
    }

    // Host / Origin whitelist with suggestions.
    let host_suggestion = preview.host_suggestion.clone();
    let origin_suggestion = preview.origin_suggestion.clone();
    let has_suggestion = host_suggestion.is_some() || origin_suggestion.is_some();
    let whitelist_row = if window_width >= 900.0 {
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_hosts（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedHosts,
                        "mcp.example.test",
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_origins（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedOrigins,
                        "https://app.example.test",
                        cx,
                    )),
            )
    } else {
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_hosts（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedHosts,
                        "mcp.example.test",
                        cx,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_origins（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedOrigins,
                        "https://app.example.test",
                        cx,
                    )),
            )
    };
    config = config.child(view.record_control_in_wrapper(
        "settings-whitelist-row",
        div().w_full().min_w(px(0.0)).flex().flex_col(),
        whitelist_row,
    ));
    if has_suggestion {
        let suggestion_text = format!(
            "URL 建议：Host {} · Origin {}",
            host_suggestion.clone().unwrap_or_else(|| "（无）".to_string()),
            origin_suggestion.clone().unwrap_or_else(|| "（无）".to_string())
        );
        view.record_icon_hint("settings-apply-url-suggestions", HOST_SUGGESTION_HINT);
        config = config.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_wrap()
                .child(faint(suggestion_text, theme))
                .child(view.record_control_flex_none(
                    "settings-apply-url-suggestions",
                    icon_button(
                        "settings-apply-url-suggestions",
                        "⇥",
                        HOST_SUGGESTION_HINT,
                        theme,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.apply_url_suggestions(cx))),
                )),
        );
    }

    // Pre-validation result.
    config = match &validation {
        Ok(()) => config.child(info_box(
            "前端预校验通过；保存时 sidecar 仍会做最终校验并尝试绑定监听地址。",
            theme,
        )),
        Err(err) => config.child(error_box(&format!("前端预校验未通过：{err}"), theme)),
    };

    // Mode switch change summary.
    if !settings.mode_changes.is_empty() {
        let mut changes_box = div()
            .p(px(10.0))
            .bg(rgb(theme.surface_alt))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded(px(9.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(faint("模式切换已更新以下字段（尚未保存）", theme));
        for change in &settings.mode_changes {
            changes_box = changes_box.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text))
                    .child(format!(
                        "{}：{} → {}",
                        change.field,
                        display_list_value(&change.before),
                        display_list_value(&change.after)
                    )),
            );
        }
        config = config.child(changes_box);
    }
    content = content.child(view.record_control_in_wrapper(
        "settings-config-panel",
        div().w_full().min_w(px(0.0)),
        config,
    ));

    // Data policy card (unchanged behavior, trimmed layout).
    let shot_row = div()
        .flex_1()
        .min_w(px(300.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(faint("截图存储策略", theme))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(selectable_chip(
                    "shot-mode-session_cache",
                    "session_cache（内存，关闭会话清空）",
                    settings.form.screenshot_storage == "session_cache",
                    theme,
                    cx.listener(|view, _, _, cx| view.set_screenshot_storage(cx, "session_cache")),
                ))
                .child(selectable_chip(
                    "shot-mode-persistent",
                    "persistent（落盘）",
                    settings.form.screenshot_storage == "persistent",
                    theme,
                    cx.listener(|view, _, _, cx| view.set_screenshot_storage(cx, "persistent")),
                ))
                .child(selectable_chip(
                    "shot-mode-none",
                    "none（禁用截图）",
                    settings.form.screenshot_storage == "none",
                    theme,
                    cx.listener(|view, _, _, cx| view.set_screenshot_storage(cx, "none")),
                )),
        );
    let data = card_bg(theme)
        .p(px(15.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(subheading("保留期、截图策略与文件根目录", theme))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_end()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_grow(0.8)
                        .min_w(px(220.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "审计/持久截图保留天数（1..365）",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsRetention,
                            "30",
                            cx,
                        )),
                )
                .child(shot_row),
        )
        .child(settings_field(
            "上传根目录（每行/逗号分隔，绝对路径）",
            view,
            model,
            theme,
            TextFieldId::SettingsUploadRoots,
            "/path/to/uploads",
            cx,
        ))
        .child(settings_field(
            "下载根目录（绝对路径）",
            view,
            model,
            theme,
            TextFieldId::SettingsDownloadRoot,
            "/path/to/downloads",
            cx,
        ))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "最大上传字节",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsMaxUpload,
                            "104857600",
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "单文件下载上限",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsMaxDownloadFile,
                            "104857600",
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "每会话下载上限",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsMaxDownloadSession,
                            "524288000",
                            cx,
                        )),
                ),
        );
    content = content.child(data);

    // Current persisted summary.
    if let Some(current) = &settings.current {
        let ext = if current.external_url.is_empty() {
            "（未设置）"
        } else {
            current.external_url.as_str()
        };
        content = content.child(
            card_bg(theme)
                .p(px(15.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(subheading("当前已生效配置", theme))
                .child(faint(
                    format!(
                        "{}:{} · 模式 {} · 外部接入 URL {} · 保留 {} 天 · 截图 {} · 上传根 {} · 下载根 {}",
                        current.listen_host,
                        current.listen_port,
                        current.network_mode,
                        ext,
                        current.retention_days,
                        current.screenshot_storage,
                        current.upload_roots.join(", "),
                        current.download_root
                    ),
                    theme,
                )),
        );
    } else {
        content = content.child(info_box(
            "尚未加载设置；点击“重新加载”从 sidecar 读取当前配置。",
            theme,
        ));
    }
    content
}
