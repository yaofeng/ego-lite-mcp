//! GPUI management views for the four workspaces (macOS / Windows builds).
//!
//! Scheme-1 layout: fixed 208px sidebar + 66px page header + content area.
//! Every view receives `&Theme`; no palette constants or raw colours live in
//! the views.

pub mod approval;
pub mod frp;
pub mod history;
pub mod keys;
pub mod notifications;
pub mod overview;
pub mod profile_picker;
pub mod session_detail;
pub mod sessions;
pub mod settings;
pub mod shell;

use gpui::{
    Bounds, ClickEvent, Context, Div, ElementId, ElementInputHandler, FontWeight, KeyDownEvent,
    MouseButton, Pixels, Render, Rgba, SharedString, ShapedLine, Stateful, TextAlign, TextRun,
    Window, canvas, div, fill, point, prelude::*, px, rgb,
};

use crate::app::{
    AppView, FieldGeometry, FieldRef, TEXT_CARET_PAINT_WIDTH, caret_paint_bounds,
};
use crate::model::{AppModel, RiskLevel, StatusTone, TextFieldId};
use crate::text_edit::{self, FieldEdit};
use crate::theme::Theme;

pub(crate) fn named_id(prefix: &str, value: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("{prefix}-{value}")))
}

pub(crate) fn overlay(theme: &Theme) -> Rgba {
    let r = ((theme.overlay_rgb >> 16) & 0xff) as f32 / 255.0;
    let g = ((theme.overlay_rgb >> 8) & 0xff) as f32 / 255.0;
    let b = (theme.overlay_rgb & 0xff) as f32 / 255.0;
    Rgba {
        r,
        g,
        b,
        a: theme.overlay_alpha,
    }
}

pub(crate) fn card(_theme: &Theme) -> Div {
    div().rounded(px(14.0)).border_1().border_color(rgb(_theme.border))
}

pub(crate) fn card_bg(theme: &Theme) -> Div {
    card(theme).bg(rgb(theme.surface))
}

pub(crate) fn heading(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_size(px(19.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme.text))
        .child(text.into())
}

pub(crate) fn subheading(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.text))
        .child(text.into())
}

pub(crate) fn muted(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_size(px(12.0))
        .text_color(rgb(theme.text_muted))
        .child(text.into())
}

pub(crate) fn faint(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_size(px(11.0))
        .text_color(rgb(theme.text_faint))
        .child(text.into())
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(14.0))
        .py(px(7.0))
        .bg(rgb(theme.primary))
        .text_color(rgb(theme.primary_text))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .rounded(px(8.0))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn secondary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(14.0))
        .py(px(7.0))
        .bg(rgb(theme.surface))
        .text_color(rgb(theme.text))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .border_1()
        .border_color(rgb(theme.border_strong))
        .rounded(px(8.0))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn small_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(11.0))
        .py(px(6.0))
        .bg(rgb(theme.small_button_bg))
        .text_color(rgb(theme.small_button_text))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .border_1()
        .border_color(rgb(theme.small_button_border))
        .rounded(px(7.0))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn approval_primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(18.0))
        .py(px(9.0))
        .bg(rgb(theme.approval_primary))
        .text_color(rgb(theme.approval_primary_text))
        .text_size(px(12.0))
        .font_weight(FontWeight::BOLD)
        .rounded(px(8.0))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn danger_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(14.0))
        .py(px(7.0))
        .bg(rgb(theme.danger))
        .text_color(rgb(0xffffff))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .rounded(px(8.0))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn badge(text: impl Into<SharedString>, fg: u32, bg: u32) -> Div {
    div()
        .px(px(8.0))
        .py(px(2.0))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .rounded(px(999.0))
        .child(text.into())
}

pub(crate) fn tone_colors(theme: &Theme, tone: StatusTone) -> (u32, u32) {
    match tone {
        StatusTone::Success => (theme.success, theme.success_soft),
        StatusTone::Warning => (theme.warning, theme.warning_soft),
        StatusTone::Danger => (theme.danger, theme.danger_soft),
        StatusTone::Neutral => (theme.text_muted, theme.surface_alt),
    }
}

pub(crate) fn status_pill(
    label: impl Into<SharedString>,
    tone: StatusTone,
    theme: &Theme,
) -> Div {
    let (fg, bg) = tone_colors(theme, tone);
    badge(label, fg, bg)
}

pub(crate) fn risk_badge(level: RiskLevel, theme: &Theme) -> Div {
    match level {
        RiskLevel::Info => badge(level.label(), theme.accent, theme.accent_soft),
        RiskLevel::Warning => badge(level.label(), theme.warning, theme.warning_soft),
        RiskLevel::Danger => badge(level.label(), theme.danger, theme.danger_soft),
    }
}

pub(crate) fn error_box(message: &str, theme: &Theme) -> Div {
    div()
        .p(px(10.0))
        .bg(rgb(theme.danger_soft))
        .text_color(rgb(theme.danger))
        .text_size(px(12.0))
        .border_1()
        .border_color(rgb(theme.danger))
        .rounded(px(9.0))
        .child(message.to_string())
}

#[allow(dead_code)]
pub(crate) fn ok_box(message: &str, theme: &Theme) -> Div {
    div()
        .p(px(10.0))
        .bg(rgb(theme.success_soft))
        .text_color(rgb(theme.success))
        .text_size(px(12.0))
        .border_1()
        .border_color(rgb(theme.success))
        .rounded(px(9.0))
        .child(message.to_string())
}

pub(crate) fn info_box(message: &str, theme: &Theme) -> Div {
    div()
        .p(px(10.0))
        .bg(rgb(theme.info_soft))
        .text_color(rgb(theme.info))
        .text_size(px(12.0))
        .border_1()
        .border_color(rgb(theme.info))
        .rounded(px(9.0))
        .child(message.to_string())
}

/// Small clickable text field. Clicking focuses it; key events edit the model
/// buffer via `AppView::on_field_key` (ASCII/Latin typing, backspace).
fn with_alpha(hex: u32, alpha: f32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: alpha,
    }
}

struct TextInputOverlayPrepaint {
    line: ShapedLine,
    line_height: Pixels,
    font_size: Pixels,
    run: TextRun,
    value: String,
    scroll_x: Pixels,
    cursor_x: Pixels,
    selection: Option<(Pixels, Pixels)>,
    marked: Option<(Pixels, Pixels)>,
}

/// Transparent overlay for a single-line input: registers the GPUI
/// `EntityInputHandler` for IME / text input (so the OS composition window can
/// target this field) and paints the horizontally scrolled text, selection
/// highlight, IME composition underline and caret at the model-backed
/// insertion point.
///
/// The surrounding input wrapper is single-line (`truncate`: nowrap + clipped)
/// and its bounds are recorded together with the shaped line and horizontal
/// scroll offset for click-to-caret and IME candidate positioning.
pub(crate) fn text_input_overlay(
    view: &AppView,
    cx: &mut Context<AppView>,
    field: FieldRef,
    theme: &Theme,
    placeholder: &str,
    value: &str,
) -> impl IntoElement {
    let entity = cx.entity();
    let prepaint_entity = entity.clone();
    let focus = view.field_ref_focus(field);
    let edit: Option<FieldEdit> = view.field_edit(field).cloned();
    let value = value.to_string();
    let display: SharedString = if value.is_empty() {
        placeholder.to_string().into()
    } else if field == FieldRef::Text(TextFieldId::SettingsHost) {
        text_edit::single_line_display_text(&value).into()
    } else {
        value.clone().into()
    };
    let caret_color = rgb(theme.accent);
    let marked_color = rgb(theme.accent);
    let selection_color = with_alpha(theme.accent, 0.22);

    canvas(
        move |bounds, window, cx| {
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let line_height = window.pixel_snap(
                style
                    .line_height
                    .to_pixels(font_size.into(), window.rem_size()),
            );
            let run = TextRun {
                len: display.len(),
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(display, font_size, &[run.clone()], None);

            let state = prepaint_entity.read(cx);
            let is_active = state.active_field_ref() == Some(field);
            let previous_scroll = state
                .field_geometries
                .get(&field)
                .map(|g| g.scroll_x)
                .unwrap_or(px(0.0));
            let cursor_edit = edit.as_ref().filter(|e| e.text == value);
            let cursor_byte = cursor_edit
                .map(|e| text_edit::clamp_boundary(&value, e.cursor_offset()))
                .unwrap_or(value.len());
            let visible_width = (bounds.size.width - px(TEXT_CARET_PAINT_WIDTH)).max(px(0.0));
            let max_scroll = (line.width() - visible_width).max(px(0.0));
            let mut scroll_x = px(0.0);
            if field == FieldRef::Text(TextFieldId::SettingsHost) && !is_active && !value.is_empty()
            {
                // Preserve the custom listen-host scroll offset across blur
                // (PPY-53 echo/layout diagnostics keep the tail in view).
                scroll_x = previous_scroll.clamp(px(0.0), max_scroll);
            } else if is_active && !value.is_empty() {
                scroll_x = previous_scroll.clamp(px(0.0), max_scroll);
                let cursor_line_x = line.x_for_index(cursor_byte);
                if cursor_line_x < scroll_x {
                    scroll_x = cursor_line_x;
                } else if cursor_line_x > scroll_x + visible_width {
                    scroll_x = cursor_line_x - visible_width;
                }
                scroll_x = scroll_x.clamp(px(0.0), max_scroll);
            }
            let cursor_x = line.x_for_index(cursor_byte) - scroll_x;
            let (selection, marked) = if let Some(edit) = cursor_edit {
                let selection = if edit.selected_range.is_empty() {
                    None
                } else {
                    let range = text_edit::clamp_range(&value, edit.selected_range.clone());
                    let x0 = line.x_for_index(range.start) - scroll_x;
                    let x1 = line.x_for_index(range.end) - scroll_x;
                    (x1 > x0).then_some((x0, x1))
                };
                let marked = edit.marked_range.as_ref().and_then(|marked| {
                    let range = text_edit::clamp_range(&value, marked.clone());
                    let x0 = line.x_for_index(range.start) - scroll_x;
                    let x1 = line.x_for_index(range.end) - scroll_x;
                    (x1 > x0).then_some((x0, x1))
                });
                (selection, marked)
            } else {
                (None, None)
            };

            TextInputOverlayPrepaint {
                line,
                line_height,
                font_size,
                run,
                value: value.clone(),
                scroll_x,
                cursor_x,
                selection,
                marked,
            }
        },
        move |bounds, prepaint, window, cx| {
            let now = cx.background_executor().now();
            let (is_active, suppress_selection, caret_drawable, drag_on_field) = {
                let view = entity.read(cx);
                let active = view.active_field_ref() == Some(field);
                let suppress = field == FieldRef::Text(TextFieldId::SettingsHost)
                    && view.model.borrow().settings.form.host_select_all
                    && !view.host_select_all_inline;
                let drawable = active
                    && focus.is_focused(window)
                    && view.caret_should_paint_at(window, now);
                let dragging = view.is_dragging_field(field);
                (active, suppress, drawable, dragging)
            };
            let has_selection = prepaint.selection.is_some();
            let caret_visible = caret_drawable && !has_selection;
            entity.update(cx, |view, _cx| {
                view.field_geometries.insert(
                    field,
                    FieldGeometry {
                        line: prepaint.line.clone(),
                        bounds,
                        value: prepaint.value.clone(),
                        scroll_x: prepaint.scroll_x,
                        line_height: prepaint.line_height,
                        font_size: prepaint.font_size,
                        run: prepaint.run.clone(),
                    },
                );
                if is_active {
                    view.caret_visible = caret_visible;
                }
            });

            if is_active {
                window.handle_input(
                    &focus,
                    ElementInputHandler::new(bounds, entity.clone()),
                    cx,
                );

                let clip_left = bounds.left();
                let clip_right = bounds.right();
                if let Some((x0, x1)) = prepaint.selection.filter(|_| !suppress_selection) {
                    let left = (bounds.left() + x0).clamp(clip_left, clip_right);
                    let right = (bounds.left() + x1).clamp(clip_left, clip_right);
                    if right > left {
                        window.paint_quad(fill(
                            Bounds::from_corners(
                                point(left, bounds.top()),
                                point(right, bounds.bottom()),
                            ),
                            selection_color,
                        ));
                    }
                }

                let _ = prepaint.line.paint(
                    point(bounds.left() - prepaint.scroll_x, bounds.top()),
                    prepaint.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );

                if let Some((x0, x1)) = prepaint.marked {
                    let left = (bounds.left() + x0).clamp(clip_left, clip_right);
                    let right = (bounds.left() + x1).clamp(clip_left, clip_right);
                    if right > left {
                        let bottom = bounds.bottom();
                        window.paint_quad(fill(
                            Bounds::from_corners(
                                point(left, (bottom - px(1.5)).max(bounds.top())),
                                point(right, bottom),
                            ),
                            marked_color,
                        ));
                    }
                }

                if caret_visible {
                    let caret_bounds = caret_paint_bounds(
                        bounds,
                        prepaint.line_height,
                        bounds.left() + prepaint.cursor_x,
                    );
                    window.paint_quad(fill(caret_bounds, caret_color));
                }
            }

            if drag_on_field {
                let move_entity = entity.clone();
                window.on_mouse_event(
                    move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let mut was_dragging = false;
                        let _ = move_entity.update(cx, |view, cx| {
                            was_dragging = view.is_dragging_field(field);
                            if was_dragging {
                                view.on_drag_window_mouse_move(event, window, cx);
                            }
                        });
                        if was_dragging {
                            cx.stop_propagation();
                        }
                    },
                );
                let up_entity = entity.clone();
                window.on_mouse_event(
                    move |event: &gpui::MouseUpEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let mut was_dragging = false;
                        let _ = up_entity.update(cx, |view, cx| {
                            was_dragging = view.is_dragging_field(field);
                            if was_dragging {
                                view.on_drag_window_mouse_up(event, window, cx);
                            }
                        });
                        if was_dragging {
                            cx.stop_propagation();
                        }
                    },
                );
            }
        },
    )
    .absolute()
    .inset_0()
}

pub(crate) fn text_field(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let value = model.field_text(id);
    let field_ref = FieldRef::Text(id);
    let focused = view.active_field_ref() == Some(field_ref);
    let focus = view.field_focus(id);
    let empty = value.is_empty();
    let display: SharedString = if empty {
        placeholder.to_string().into()
    } else {
        value.clone().into()
    };
    let text_color = if empty {
        rgb(theme.text_muted)
    } else {
        rgb(theme.text)
    };
    let display_opacity = if focused { 0.0 } else { 1.0 };
    div()
        .id(ElementId::Name(SharedString::from(format!("field-{}", id.key()))))
        .track_focus(&focus)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                view.focus_field_at(
                    id,
                    event.position,
                    event.modifiers.shift,
                    event.click_count,
                    window,
                    cx,
                );
            }),
        )
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            view.on_field_key(id, event, window, cx);
        }))
        .min_w(px(120.0))
        .px(px(10.0))
        .py(px(7.0))
        .bg(rgb(theme.surface))
        .text_color(text_color)
        .text_size(px(12.0))
        .border_1()
        .border_color(if focused {
            rgb(theme.focus_ring)
        } else {
            rgb(theme.border_strong)
        })
        .rounded(px(8.0))
        .cursor_text()
        .child(
            div()
                .relative()
                .w_full()
                .min_w(px(0.0))
                .truncate()
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .truncate()
                        .opacity(display_opacity)
                        .child(display),
                )
                .child(text_input_overlay(
                    view,
                    cx,
                    field_ref,
                    theme,
                    placeholder,
                    &value,
                )),
        )
}

pub(crate) fn labeled_field(
    label: &str,
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(faint(label, theme))
        .child(text_field(view, model, theme, id, placeholder, cx))
}

pub(crate) fn selectable_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let (fg, bg, border) = if selected {
        (theme.accent, theme.accent_soft, theme.accent)
    } else {
        (theme.text_muted, theme.surface, theme.border)
    };
    div()
        .id(id)
        .px(px(11.0))
        .py(px(6.0))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .border_1()
        .border_color(rgb(border))
        .rounded(px(8.0))
        .cursor_pointer()
        .on_click(on_click)
        .child(label.into())
}

pub(crate) fn checkbox_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    theme: &Theme,
    cx: &mut Context<AppView>,
    on_toggle: impl Fn(&mut AppView, &mut Context<AppView>) + 'static + Clone,
) -> Stateful<Div> {
    let cb = cx.listener(move |view, _: &ClickEvent, _window, cx| on_toggle(view, cx));
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .on_click(cb)
        .child(
            div()
                .w(px(16.0))
                .h(px(16.0))
                .border_1()
                .border_color(rgb(theme.border_strong))
                .rounded(px(4.0))
                .bg(rgb(if checked { theme.primary } else { theme.surface }))
                .text_color(rgb(theme.primary_text))
                .flex()
                .items_center()
                .justify_center()
                .child(if checked { "✓" } else { "" }),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme.text))
                .child(label.into()),
        )
}

pub(crate) fn format_remaining(seconds: i64) -> String {
    let s = seconds.max(0);
    format!("{:02}:{:02}", s / 60, s % 60)
}


/// 32px rounded avatar square with two-letter initials and deterministic tone
/// derived from the client name (Claude / Codex / default tokens).
pub(crate) fn avatar(theme: &Theme, name: &str) -> Div {
    let lower = name.to_lowercase();
    let (bg, fg, initials): (u32, u32, SharedString) = if lower.contains("claude") {
        (theme.avatar_claude_bg, theme.avatar_claude_fg, "CC".into())
    } else if lower.contains("codex") {
        (theme.avatar_codex_bg, theme.avatar_codex_fg, "Cx".into())
    } else {
        let first: String = name.chars().take(2).collect();
        (theme.avatar_default_bg, theme.avatar_default_fg, first.into())
    };
    div()
        .w(px(32.0))
        .h(px(32.0))
        .rounded(px(9.0))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(initials)
}

/// Compact tooltip content used by icon-only action buttons.
pub(crate) struct TooltipView {
    label: SharedString,
    theme: Theme,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .bg(rgb(self.theme.text))
            .text_color(rgb(self.theme.bg))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .rounded(px(6.0))
            .child(self.label.clone())
    }
}

/// Small icon-only action button (26x26) with hover tooltip and aria-label.
pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let tip_label = label.clone();
    let tip_theme = theme.clone();
    div()
        .id(id)
        .flex_none()
        .w(px(26.0))
        .h(px(26.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(theme.surface_alt))
        .text_color(rgb(theme.text_muted))
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(7.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme.hover)).text_color(rgb(theme.text)))
        .tooltip(move |_window, cx| {
            let label = tip_label.clone();
            let theme = tip_theme.clone();
            cx.new(|_| TooltipView { label, theme }).into()
        })
        .aria_label(label)
        .role(gpui::Role::Button)
        .child(icon)
}

pub(crate) fn render_workspace(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
    window_height: f32,
) -> gpui::AnyElement {
    match model.workspace {
        crate::model::Workspace::Overview => {
            overview::render(view, model, theme, cx, window_width, window_height).into_any_element()
        }
        crate::model::Workspace::Keys => keys::render(view, model, theme, cx).into_any_element(),
        crate::model::Workspace::Tunnel => frp::render(view, model, theme, cx, window_width).into_any_element(),
        crate::model::Workspace::Settings => {
            settings::render(view, model, theme, cx, window_width).into_any_element()
        }
        crate::model::Workspace::History => {
            if model.sessions.detail_open {
                session_detail::render(view, model, theme, cx, window_width).into_any_element()
            } else {
                history::render(view, model, theme, cx, window_width).into_any_element()
            }
        }
    }
}
