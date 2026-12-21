//! 活动历史与会话 workspace (scheme B desktop default, folding to scheme A
//! below 760px): fixed-viewport layout where only the request-record list
//! scrolls. Stats and the merged filter toolbar adapt to content height, the
//! request detail expands inline inside the list, and sessions/approvals live
//! in the right-hand panel (wide) or below the list (narrow).

use gpui::{
    ClickEvent, Context, Div, FontWeight, IntoElement, KeyDownEvent, MouseButton, Stateful, div,
    img, prelude::*, px, rgb,
};

use super::{
    card_bg, error_box, faint, info_box, muted, named_id, secondary_button, status_pill,
    subheading, text_input_overlay,
};
use crate::app::{AppView, FieldRef};
use crate::model::audit::{
    AUDIT_DECISION_VALUES, AUDIT_STATUS_VALUES, AuditFilterForm, audit_match_count_label,
    audit_status_label,
};
use crate::model::overview as ov;
use crate::model::{AppModel, AuditRecord, StatusTone, TextFieldId};
use crate::theme::Theme;

fn warning_box(message: &str, theme: &Theme) -> Div {
    div()
        .p(px(10.0))
        .bg(rgb(theme.warning_soft))
        .text_color(rgb(theme.warning))
        .text_size(px(12.0))
        .border_1()
        .border_color(rgb(theme.warning_border))
        .rounded(px(9.0))
        .child(message.to_string())
}

/// Desktop default scheme A (single-row compact filter bar) applies from this
/// window width upward; narrower windows switch to scheme B (summary bar +
/// expandable filter panel) so every control stays reachable.
const FILTER_SCHEME_A_MIN_WIDTH: f32 = 1120.0;
/// Within scheme B the filter panel uses two columns from this window width
/// upward and folds to a single column below it.
const FILTER_PANEL_TWO_COL_MIN_WIDTH: f32 = 760.0;

fn shorten_text(value: &str, max_chars: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max_chars {
        value.to_string()
    } else {
        let head: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        format!("{head}…")
    }
}

/// Compact in-control input for the filter toolbar: the label is folded into
/// the placeholder/value so it never occupies a second line.
fn compact_filter_text_field(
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
    let display: gpui::SharedString = if empty {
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
        .id(gpui::ElementId::Name(gpui::SharedString::from(format!(
            "field-{}",
            id.key()
        ))))
        .track_focus(&focus)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                view.focus_field_at(id, event.position, event.modifiers.shift, window, cx);
            }),
        )
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            view.on_field_key(id, event, window, cx);
        }))
        .h(px(32.0))
        .w_full()
        .min_w(px(0.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .bg(rgb(theme.surface))
        .text_color(text_color)
        .text_size(px(11.5))
        .border_1()
        .border_color(if focused {
            rgb(theme.focus_ring)
        } else {
            rgb(theme.border)
        })
        .rounded(px(7.0))
        .cursor_text()
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .relative()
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
                    view, cx, field_ref, theme, placeholder, &value,
                )),
        )
}

fn filter_dropdown_control(
    id: &'static str,
    label: String,
    active: bool,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(32.0))
        .w_full()
        .min_w(px(0.0))
        .px(px(9.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .bg(rgb(if active { theme.accent_soft } else { theme.surface }))
        .text_color(rgb(if active { theme.accent } else { theme.text_muted }))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .border_1()
        .border_color(if active { rgb(theme.accent) } else { rgb(theme.border) })
        .rounded(px(7.0))
        .cursor_pointer()
        .on_click(on_click)
        .child(div().min_w(px(0.0)).flex_1().truncate().child(label))
}

fn match_count_block(view: &AppView, total: usize, theme: &Theme) -> impl IntoElement {
    let label = audit_match_count_label(total);
    view.record_control_flex_none(
        "audit-match-count",
        div()
            .flex_none()
            .flex()
            .flex_col()
            .items_end()
            .justify_center()
            .gap(px(0.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child(format!("{label} 条")),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme.text_faint))
                    .child("最多 500 条"),
            ),
    )
}

fn filter_summary_chip(label: String, theme: &Theme) -> Div {
    div()
        .flex_none()
        .px(px(6.0))
        .py(px(2.0))
        .bg(rgb(theme.surface_alt))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(5.0))
        .text_size(px(10.0))
        .text_color(rgb(theme.text_muted))
        .child(label)
}

fn panel_field(label: &str, theme: &Theme, input: impl IntoElement) -> impl IntoElement {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(faint(label, theme))
        .child(input)
}

fn small_text_action(
    id: &'static str,
    label: &'static str,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(8.0))
        .py(px(3.0))
        .bg(rgb(theme.surface))
        .text_color(rgb(theme.text_muted))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(6.0))
        .cursor_pointer()
        .on_click(on_click)
        .child(label)
}

fn filter_option_checkbox(
    view: &AppView,
    id_prefix: &'static str,
    value: &'static str,
    label: &str,
    selected: bool,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let (fg, bg, border) = if selected {
        (theme.accent, theme.accent_soft, theme.accent)
    } else {
        (theme.text_muted, theme.surface, theme.border)
    };
    let chip = div()
        .id(named_id(id_prefix, value))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .px(px(9.0))
        .h(px(28.0))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .border_1()
        .border_color(rgb(border))
        .rounded(px(7.0))
        .cursor_pointer()
        .on_click(on_click)
        .child(
            div()
                .w(px(12.0))
                .h(px(12.0))
                .border_1()
                .border_color(rgb(if selected {
                    theme.accent
                } else {
                    theme.border_strong
                }))
                .rounded(px(3.0))
                .bg(rgb(if selected { theme.accent } else { theme.surface }))
                .text_color(rgb(theme.primary_text))
                .text_size(px(9.0))
                .flex()
                .items_center()
                .justify_center()
                .child(if selected { "✓" } else { "" }),
        )
        .child(label.to_string());
    view.record_control_flex_none(format!("{id_prefix}-{value}"), chip)
}

fn options_header(
    view: &AppView,
    title: &'static str,
    select_all_id: &'static str,
    clear_id: &'static str,
    on_select_all: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_clear: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    theme: &Theme,
) -> impl IntoElement {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(faint(title, theme))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(view.record_control_flex_none(
                    select_all_id,
                    small_text_action(select_all_id, "全选", theme, on_select_all),
                ))
                .child(view.record_control_flex_none(
                    clear_id,
                    small_text_action(clear_id, "清空", theme, on_clear),
                )),
        )
}

fn render_status_options(
    view: &AppView,
    filter: &AuditFilterForm,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let mut options = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for value in AUDIT_STATUS_VALUES {
        let selected = filter.statuses.iter().any(|v| v == value);
        let v = value.to_string();
        options = options.child(filter_option_checkbox(
            view,
            "audit-status-option",
            value,
            audit_status_label(value),
            selected,
            theme,
            cx.listener(move |view, _, _, cx| view.toggle_audit_status(cx, &v)),
        ));
    }
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(options_header(
            view,
            "状态（多选）",
            "audit-status-select-all",
            "audit-status-clear-selection",
            cx.listener(|view, _, _, cx| view.audit_status_select_all(cx)),
            cx.listener(|view, _, _, cx| view.audit_status_clear_selection(cx)),
            theme,
        ))
        .child(options)
}

fn render_decision_options(
    view: &AppView,
    filter: &AuditFilterForm,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let mut options = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for value in AUDIT_DECISION_VALUES {
        let selected = filter.decisions.iter().any(|v| v == value);
        let v = value.to_string();
        options = options.child(filter_option_checkbox(
            view,
            "audit-decision-option",
            value,
            value,
            selected,
            theme,
            cx.listener(move |view, _, _, cx| view.toggle_audit_decision(cx, &v)),
        ));
    }
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(options_header(
            view,
            "决策（多选）",
            "audit-decision-select-all",
            "audit-decision-clear-selection",
            cx.listener(|view, _, _, cx| view.audit_decision_select_all(cx)),
            cx.listener(|view, _, _, cx| view.audit_decision_clear_selection(cx)),
            theme,
        ))
        .child(options)
}

fn stat_tile(label: &str, value: String, tone: StatusTone, theme: &Theme) -> impl IntoElement {
    let (fg, _) = super::tone_colors(theme, tone);
    div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .px(px(10.0))
        .py(px(6.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(11.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(faint(label, theme).truncate())
        .child(
            div()
                .text_size(px(17.0))
                .font_weight(FontWeight::BOLD)
                .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                    "tnum".to_string(),
                    1,
                )])))
                .text_color(rgb(if tone == StatusTone::Neutral { theme.text } else { fg }))
                .truncate()
                .child(value),
        )
}

fn local_hms_ms(ts_ms: i64, utc_offset_seconds: i64) -> String {
    let local = ts_ms / 1000 + utc_offset_seconds;
    let rem = local.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn audit_tone(row: &AuditRecord) -> StatusTone {
    if row.decision == "deny" || row.result_status == "denied" {
        StatusTone::Danger
    } else if row.result_status == "success" {
        StatusTone::Success
    } else if row.result_status == "error"
        || row.result_status == "timeout"
        || row.result_status == "interrupted_unknown"
    {
        StatusTone::Danger
    } else {
        StatusTone::Warning
    }
}

fn render_filter_panel(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    two_col: bool,
) -> impl IntoElement {
    let filter = &model.audit.filter_form;
    let tool_field = panel_field(
        "工具名",
        theme,
        view.record_control_in_wrapper(
            "audit-tool-field",
            div().w_full().min_w(px(0.0)),
            compact_filter_text_field(
                view,
                model,
                theme,
                TextFieldId::AuditTool,
                "全部工具",
                cx,
            ),
        ),
    );
    let key_field = panel_field(
        "Key ID",
        theme,
        view.record_control_in_wrapper(
            "audit-key-field",
            div().w_full().min_w(px(0.0)),
            compact_filter_text_field(
                view,
                model,
                theme,
                TextFieldId::AuditKeyId,
                "输入 Key ID",
                cx,
            ),
        ),
    );
    let session_field = panel_field(
        "会话 ID",
        theme,
        view.record_control_in_wrapper(
            "audit-session-field",
            div().w_full().min_w(px(0.0)),
            compact_filter_text_field(
                view,
                model,
                theme,
                TextFieldId::AuditSessionId,
                "输入会话 ID",
                cx,
            ),
        ),
    );
    let status_active = !filter.statuses.is_empty();
    let status_field = panel_field(
        "状态（多选）",
        theme,
        view.record_control_in_wrapper(
            "audit-status-dropdown",
            div().w_full().min_w(px(0.0)),
            filter_dropdown_control(
                "audit-status-dropdown",
                format!("{} ⌄", filter.status_label()),
                status_active,
                theme,
                cx.listener(|view, _, _, cx| view.toggle_audit_status_menu(cx)),
            ),
        ),
    );
    let decision_active = !filter.decisions.is_empty();
    let decision_field = panel_field(
        "决策（多选）",
        theme,
        view.record_control_in_wrapper(
            "audit-decision-dropdown",
            div().w_full().min_w(px(0.0)),
            filter_dropdown_control(
                "audit-decision-dropdown",
                format!("{} ⌄", filter.decision_label()),
                decision_active,
                theme,
                cx.listener(|view, _, _, cx| view.toggle_audit_decision_menu(cx)),
            ),
        ),
    );

    let mut grid = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(10.0));
    if two_col {
        grid = grid
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w(px(0.0)).child(tool_field))
                    .child(div().flex_1().min_w(px(0.0)).child(key_field)),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w(px(0.0)).child(session_field))
                    .child(div().flex_1().min_w(px(0.0)).child(status_field)),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w(px(0.0)).child(decision_field))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(faint(
                                "修改条件后点击“查询”应用；实时事件不会改写筛选草稿。最多返回 500 条。",
                                theme,
                            )),
                    ),
            );
    } else {
        grid = grid
            .child(tool_field)
            .child(key_field)
            .child(session_field)
            .child(status_field)
            .child(decision_field);
    }

    let mut panel = div()
        .w_full()
        .min_w(px(0.0))
        .p(px(10.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(9.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(subheading("筛选条件", theme))
                .child(faint("修改后点击“查询”", theme)),
        )
        .child(grid);
    if view.audit_status_menu_open {
        panel = panel.child(render_status_options(view, filter, theme, cx));
    }
    if view.audit_decision_menu_open {
        panel = panel.child(render_decision_options(view, filter, theme, cx));
    }
    view.record_control_in_wrapper(
        "audit-filter-panel",
        div().w_full().min_w(px(0.0)),
        panel,
    )
}

fn render_filter_toolbar(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> impl IntoElement {
    let audit = &model.audit;
    let filter = &audit.filter_form;
    let mut card = card_bg(theme)
        .flex_none()
        .w_full()
        .min_w(px(0.0))
        .p(px(8.0))
        .flex()
        .flex_col()
        .gap(px(6.0));

    if window_width >= FILTER_SCHEME_A_MIN_WIDTH {
        let status_active = !filter.statuses.is_empty();
        let decision_active = !filter.decisions.is_empty();
        let row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(view.record_control_in_wrapper(
                "audit-tool-field",
                div().flex_grow(1.2).min_w(px(116.0)),
                compact_filter_text_field(
                    view,
                    model,
                    theme,
                    TextFieldId::AuditTool,
                    "全部工具",
                    cx,
                ),
            ))
            .child(view.record_control_in_wrapper(
                "audit-key-field",
                div().flex_grow(1.1).min_w(px(122.0)),
                compact_filter_text_field(
                    view,
                    model,
                    theme,
                    TextFieldId::AuditKeyId,
                    "输入 Key ID",
                    cx,
                ),
            ))
            .child(view.record_control_in_wrapper(
                "audit-session-field",
                div().flex_grow(1.15).min_w(px(132.0)),
                compact_filter_text_field(
                    view,
                    model,
                    theme,
                    TextFieldId::AuditSessionId,
                    "输入会话 ID",
                    cx,
                ),
            ))
            .child(view.record_control_in_wrapper(
                "audit-status-dropdown",
                div().w(px(108.0)).flex_none(),
                filter_dropdown_control(
                    "audit-status-dropdown",
                    format!("{} ⌄", filter.status_label()),
                    status_active,
                    theme,
                    cx.listener(|view, _, _, cx| view.toggle_audit_status_menu(cx)),
                ),
            ))
            .child(view.record_control_in_wrapper(
                "audit-decision-dropdown",
                div().w(px(108.0)).flex_none(),
                filter_dropdown_control(
                    "audit-decision-dropdown",
                    format!("{} ⌄", filter.decision_label()),
                    decision_active,
                    theme,
                    cx.listener(|view, _, _, cx| view.toggle_audit_decision_menu(cx)),
                ),
            ))
            .child(view.record_control_flex_none(
                "audit-filter-divider",
                div()
                    .flex_none()
                    .w(px(1.0))
                    .h(px(22.0))
                    .bg(rgb(theme.border)),
            ))
            .child(view.record_control_flex_none(
                "audit-query",
                super::button("audit-query", "查询", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.audit_query(window, cx))),
            ))
            .child(view.record_control_flex_none(
                "audit-clear",
                secondary_button("audit-clear", "清除", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.audit_clear_filters(window, cx))),
            ))
            .child(match_count_block(view, audit.page.total, theme));
        card = card.child(row);
        if view.audit_status_menu_open {
            card = card.child(render_status_options(view, filter, theme, cx));
        }
        if view.audit_decision_menu_open {
            card = card.child(render_decision_options(view, filter, theme, cx));
        }
    } else {
        let toggle_label = if view.audit_filter_panel_open {
            "筛选 ⌃"
        } else {
            "筛选 ⌄"
        };
        let toggle = div()
            .id("audit-filter-toggle")
            .flex_none()
            .h(px(32.0))
            .px(px(11.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(if view.audit_filter_panel_open {
                theme.primary
            } else {
                theme.surface
            }))
            .text_color(rgb(if view.audit_filter_panel_open {
                theme.primary_text
            } else {
                theme.text
            }))
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .border_1()
            .border_color(if view.audit_filter_panel_open {
                rgb(theme.primary)
            } else {
                rgb(theme.border_strong)
            })
            .rounded(px(7.0))
            .cursor_pointer()
            .on_click(cx.listener(|view, _, _, cx| view.toggle_audit_filter_panel(cx)))
            .child(toggle_label);

        let mut summary = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.0));
        if !filter.has_active_filters() {
            summary = summary.child(view.record_control_flex_none(
                "audit-filter-summary-empty",
                filter_summary_chip("全部记录".to_string(), theme),
            ));
        } else {
            if !filter.tool.trim().is_empty() {
                summary = summary.child(filter_summary_chip(
                    format!("工具 · {}", shorten_text(filter.tool.trim(), 10)),
                    theme,
                ));
            }
            if !filter.key_id.trim().is_empty() {
                summary = summary.child(filter_summary_chip(
                    format!("Key · {}", ov::short_token(filter.key_id.trim())),
                    theme,
                ));
            }
            if !filter.session_id.trim().is_empty() {
                summary = summary.child(filter_summary_chip(
                    format!("会话 · {}", ov::short_token(filter.session_id.trim())),
                    theme,
                ));
            }
            if !filter.statuses.is_empty() {
                summary = summary.child(filter_summary_chip(
                    format!("状态 · {}", filter.statuses.len()),
                    theme,
                ));
            }
            if !filter.decisions.is_empty() {
                summary = summary.child(filter_summary_chip(
                    format!("决策 · {}", filter.decisions.len()),
                    theme,
                ));
            }
        }

        let row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(view.record_control_flex_none("audit-filter-toggle", toggle))
            .child(view.record_control_in_wrapper(
                "audit-summary",
                div().flex_1().min_w(px(0.0)),
                summary,
            ))
            .child(view.record_control_flex_none(
                "audit-filter-divider",
                div()
                    .flex_none()
                    .w(px(1.0))
                    .h(px(22.0))
                    .bg(rgb(theme.border)),
            ))
            .child(view.record_control_flex_none(
                "audit-query",
                super::button("audit-query", "查询", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.audit_query(window, cx))),
            ))
            .child(view.record_control_flex_none(
                "audit-clear",
                secondary_button("audit-clear", "清除", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.audit_clear_filters(window, cx))),
            ))
            .child(match_count_block(view, audit.page.total, theme));
        card = card.child(row);
    }
    card
}

/// Scheme-B filter panel is drawn as a root-level overlay anchored below the
/// toolbar so opening it never crushes the fixed-viewport request list or the
/// sessions/approvals panel on narrow windows.
pub(crate) fn render_filter_panel_overlay(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> Option<gpui::AnyElement> {
    if window_width >= FILTER_SCHEME_A_MIN_WIDTH || !view.audit_filter_panel_open {
        return None;
    }
    let bounds = (*view.audit_toolbar_bounds.borrow())?;
    let left = bounds.left().as_f32();
    let top = bounds.bottom().as_f32() + 4.0;
    let width = bounds.size.width.as_f32();
    let panel = render_filter_panel(
        view,
        model,
        theme,
        cx,
        window_width >= FILTER_PANEL_TWO_COL_MIN_WIDTH,
    );
    Some(
        div()
            .id("audit-filter-overlay")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .occlude()
            .child(panel)
            .into_any_element(),
    )
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> impl IntoElement {
    let audit = &model.audit;
    let wide = window_width >= 760.0;
    let compact_header = window_width < 900.0;
    let offset = model.utc_offset_seconds();
    let now_ms = model.now_unix_ms();
    let fresh_ids = audit.fresh_ids(now_ms);
    // Content width after the 208px sidebar and 22px horizontal padding on each
    // side. Scheme B keeps a 300px side panel on desktop but narrows it down to
    // 210px for 760-900px windows so the record column stays usable.
    let content_width = (window_width - 208.0 - 44.0).max(0.0);
    let side_width = (content_width * 0.34).clamp(210.0, 300.0);

    let mut root = div()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .overflow_hidden();

    if let Some(hint) = model.history_refresh_hint() {
        root = root.child(view.record_control_in_wrapper(
            "history-auto-refresh-hint",
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            warning_box(&hint, theme).w_full().min_w(px(0.0)),
        ));
    }
    if let Some(err) = &audit.error {
        root = root.child(error_box(err, theme).w_full().min_w(px(0.0)));
    }

    // ---- Realtime header line ----
    let last_updated = if audit.last_refreshed_ms > 0 {
        format!("最近更新 {}", local_hms_ms(audit.last_refreshed_ms, offset))
    } else {
        "等待刷新".to_string()
    };
    let header_meta = if compact_header {
        last_updated.clone()
    } else {
        format!("{last_updated} · 最近 500 条")
    };
    root = root.child(
        div()
            .flex_none()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .min_w(px(0.0))
                    .child(subheading("活动历史与会话", theme).flex_none())
                    .child(status_pill("实时", StatusTone::Success, theme).flex_none())
                    .child(faint(header_meta, theme).truncate()),
            ),
    );

    // ---- Stats tiles ----
    let stats = audit
        .stats
        .clone()
        .unwrap_or_else(|| audit.aggregate_visible_stats());
    let avg = if stats.total > 0 {
        format!("{:.1} ms", stats.avg_duration_ms)
    } else {
        "—".to_string()
    };
    let by_status = stats
        .by_status
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(" · ");
    root = root.child(
        div()
            .flex_none()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(stat_tile(
                        "记录总数",
                        format!("{}", stats.total),
                        StatusTone::Neutral,
                        theme,
                    ))
                    .child(stat_tile(
                        "错误",
                        format!("{}", stats.error_count),
                        StatusTone::Danger,
                        theme,
                    ))
                    .child(stat_tile(
                        "拒绝",
                        format!("{}", stats.denied_count),
                        StatusTone::Warning,
                        theme,
                    ))
                    .child(view.record_control_in_wrapper(
                        "history-stat-avg",
                        div().flex_1().min_w(px(0.0)).flex(),
                        stat_tile("平均耗时", avg, StatusTone::Neutral, theme),
                    )),
            )
            .child(
                faint(
                    if by_status.is_empty() {
                        "状态分布：—".to_string()
                    } else {
                        format!("状态分布：{by_status}")
                    },
                    theme,
                )
                .w_full()
                .min_w(px(0.0))
                .truncate(),
            ),
    );

    // ---- Filter toolbar: scheme A (single-row compact) or scheme B
    // (summary bar + expandable panel) on narrow windows ----
    let toolbar_bounds = view.audit_toolbar_bounds.clone();
    root = root.child(
        div()
            .flex_none()
            .w_full()
            .min_w(px(0.0))
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(bounds) = children.first() {
                    *toolbar_bounds.borrow_mut() = Some(*bounds);
                }
            })
            .child(render_filter_toolbar(view, model, theme, cx, window_width)),
    );

    // ---- Workspace: scheme B (left/right) or scheme A (stacked) ----
    let min_list_h = if wide { 220.0 } else { 0.0 };
    let tool_max_w = if window_width >= 1000.0 { 220.0 } else { 160.0 };
    let records_panel = render_records(
        view,
        model,
        theme,
        cx,
        &fresh_ids,
        offset,
        min_list_h,
        if wide { px(11.0) } else { px(8.0) },
        tool_max_w,
    );
    let sessions_panel = super::sessions::render(view, model, theme, cx, wide);
    let mut workspace = div()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .flex()
        .gap(px(8.0))
        .overflow_hidden();
    if wide {
        workspace = workspace
            .flex_row()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(records_panel),
            )
            .child(
                div()
                    .w(px(side_width))
                    .flex_none()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(sessions_panel),
            );
    } else {
        workspace = workspace
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(records_panel),
            )
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .min_w(px(0.0))
                    .min_h(px(142.0))
                    .flex()
                    .flex_col()
                    .child(sessions_panel),
            );
    }
    root = root.child(workspace);
    root
}

fn audit_status_display(row: &AuditRecord) -> &'static str {
    if row.decision == "deny" || row.result_status == "denied" {
        "拒绝"
    } else if row.result_status == "success" {
        "成功"
    } else if row.result_status == "error" {
        "失败"
    } else if row.result_status == "timeout" {
        "超时"
    } else if row.result_status == "interrupted_unknown" {
        "中断"
    } else if row.result_status.is_empty() {
        "—"
    } else {
        "进行中"
    }
}

fn audit_duration_label(ms: i64) -> String {
    if ms >= 1000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{ms} ms")
    }
}

fn audit_protocol_tag(row: &AuditRecord) -> String {
    let mode = row.transport_mode.to_lowercase();
    if mode.contains("sse") {
        "SSE".to_string()
    } else if mode.contains("websocket") || mode == "ws" || mode.contains("ws-") {
        "WebSocket".to_string()
    } else if !row.transport_mode.is_empty() || !row.protocol_version.is_empty() {
        "HTTP".to_string()
    } else {
        "—".to_string()
    }
}

fn audit_kv(
    view: &AppView,
    row_id: &str,
    key: &'static str,
    label: &str,
    value: String,
    mono: bool,
    theme: &Theme,
) -> impl IntoElement {
    let hint_key = format!("audit-detail-kv-hint-{row_id}-{key}");
    view.record_icon_hint(&hint_key, &value);
    let full_value = value.clone();
    let tip_theme = theme.clone();
    let value_el = div()
        .id(named_id("audit-detail-kv-value", &format!("{row_id}-{key}")))
        .min_w(px(0.0))
        .w_full()
        .truncate()
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme.text))
        .when(mono, |d| d.font_family(crate::theme::mono_font_family()))
        .tooltip(move |_window, cx| {
            let label: gpui::SharedString = full_value.clone().into();
            let theme = tip_theme.clone();
            cx.new(|_| super::TooltipView { label, theme }).into()
        })
        .child(value);
    div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .min_w(px(150.0))
        .flex_1()
        .child(faint(label, theme))
        .child(view.record_control_in_wrapper(
            format!("audit-detail-kv-{row_id}-{key}"),
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            value_el,
        ))
}

fn audit_sep(theme: &Theme) -> Div {
    div()
        .flex_none()
        .text_size(px(10.0))
        .text_color(rgb(theme.text_faint))
        .child("·")
}

fn collapse_summary(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        text.to_string()
    } else {
        let head: String = chars[..max_chars].iter().collect();
        format!("{head}…")
    }
}

fn render_detail_text_block(
    view: &AppView,
    row_id: &str,
    field: &'static str,
    label: &'static str,
    raw: &str,
    is_error: bool,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let key = format!("{row_id}:{field}");
    let expanded = view.audit_detail_expanded.borrow().contains(&key);
    let is_long = raw.chars().count() > 64;
    let shown = if expanded || !is_long {
        raw.to_string()
    } else {
        collapse_summary(raw, 64)
    };
    let text_color = if is_error {
        rgb(theme.danger)
    } else {
        rgb(theme.text_muted)
    };
    let border = if is_error {
        theme.danger
    } else {
        theme.border
    };
    let text_box = div()
        .w_full()
        .min_w(px(0.0))
        .p(px(8.0))
        .bg(rgb(theme.mono_bg))
        .border_1()
        .border_color(rgb(border))
        .rounded(px(7.0))
        .text_size(px(10.5))
        .font_family(crate::theme::mono_font_family())
        .text_color(text_color)
        .child(shown);
    let mut block = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(faint(label, theme))
        .child(view.record_control_in_wrapper(
            format!("audit-detail-text-{row_id}-{field}"),
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            text_box,
        ));
    if is_long {
        let k = key.clone();
        let btn_id = named_id("audit-detail-toggle", &format!("{row_id}-{field}"));
        let btn = div()
            .id(btn_id)
            .flex_none()
            .px(px(8.0))
            .py(px(3.0))
            .bg(rgb(theme.surface))
            .text_color(rgb(theme.text_muted))
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .border_1()
            .border_color(rgb(theme.border))
            .rounded(px(6.0))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _event: &ClickEvent, _window, cx| {
                cx.stop_propagation();
                view.audit_toggle_detail_section(cx, &k);
            }))
            .child(if expanded { "收起" } else { "展开全文" });
        block = block.child(view.record_control_in_wrapper(
            format!("audit-detail-toggle-{row_id}-{field}"),
            div().w_full().min_w(px(0.0)).flex().flex_row().items_center(),
            btn,
        ));
    }
    block
}

fn render_record_item(
    view: &AppView,
    model: &AppModel,
    row: &AuditRecord,
    selected: bool,
    fresh: bool,
    offset: i64,
    tool_max_w: f32,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let rid = row.id.clone();
    let focus = view.audit_row_focus(&row.id, cx);
    let focus_click = focus.clone();
    let rid_click = rid.clone();
    let rid_key = rid.clone();
    let tone = audit_tone(row);
    let (status_fg, _) = super::tone_colors(theme, tone);
    let status_label = audit_status_display(row);
    let tool_label = if row.tool.is_empty() {
        row.mcp_method.clone()
    } else {
        row.tool.clone()
    };
    let key_label = if !row.key_name.is_empty() {
        row.key_name.clone()
    } else if !row.key_id.is_empty() {
        ov::short_token(&row.key_id)
    } else {
        "—".to_string()
    };
    let session_label = if row.browser_session_id.is_empty() {
        "—".to_string()
    } else {
        row.browser_session_id.clone()
    };
    let remote = if row.remote_addr.is_empty() {
        "—".to_string()
    } else {
        row.remote_addr.clone()
    };
    let proto = audit_protocol_tag(row);
    let time_label = ov::format_local_hms(&ts_to_rfc3339(row.ts), offset);
    let duration_label = audit_duration_label(row.duration_ms);
    let (bg, border) = if selected {
        (theme.accent_soft, theme.accent)
    } else if fresh {
        (theme.success_soft, theme.success)
    } else {
        (theme.surface, theme.border)
    };

    let mut card = div()
        .id(named_id("audit-row", &row.id))
        .track_focus(&focus)
        .aria_expanded(selected)
        .aria_label(format!("请求记录 {tool_label} {status_label}"))
        .w_full()
        .min_w(px(0.0))
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .rounded(px(9.0))
        .overflow_hidden()
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_stretch()
        .on_click(cx.listener(move |view, _event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            window.focus(&focus_click, cx);
            view.audit_select(cx, &rid_click);
        }))
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _window, cx| {
            let key = event.keystroke.key.as_str();
            if key == "enter" || key == "space" {
                cx.stop_propagation();
                view.audit_select(cx, &rid_key);
            } else if key == "escape" {
                cx.stop_propagation();
                view.audit_collapse(cx);
            }
        }));
    if selected {
        card = card.child(view.record_control_in_wrapper(
            format!("audit-row-stripe-{}", row.id),
            div()
                .w(px(3.0))
                .flex_none()
                .self_stretch()
                .flex()
                .flex_row(),
            div()
                .w_full()
                .h_full()
                .bg(rgb(theme.accent)),
        ));
    }

    let line1 = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .child(view.record_control_in_wrapper(
            format!("audit-row-status-{}", row.id),
            div().flex_none().flex().flex_row().items_center().gap(px(4.0)),
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .flex_none()
                        .rounded(px(999.0))
                        .bg(rgb(status_fg)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(status_fg))
                        .child(status_label),
                ),
        ))
        .child(view.record_control_in_wrapper(
            format!("audit-row-tool-{}", row.id),
            div().flex_none().min_w(px(0.0)).max_w(px(tool_max_w)),
            div()
                .flex_none()
                .max_w(px(tool_max_w))
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::BOLD)
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text))
                .child(tool_label),
        ))
        .child(div().flex_1().min_w(px(0.0)))
        .child(view.record_control_flex_none(
            format!("audit-row-duration-{}", row.id),
            faint(duration_label, theme)
                .flex_none()
                .whitespace_nowrap(),
        ))
        .child(view.record_control_flex_none(
            format!("audit-row-chevron-{}", row.id),
            div()
                .flex_none()
                .text_size(px(13.0))
                .text_color(rgb(if selected {
                    theme.accent
                } else {
                    theme.text_muted
                }))
                .child(if selected { "⌃" } else { "⌄" }),
        ));

    let tip_remote = remote.clone();
    let tip_theme = theme.clone();
    let line2 = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .overflow_hidden()
        .child(view.record_control_in_wrapper(
            format!("audit-row-time-{}", row.id),
            div().flex_none(),
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
                .child(time_label),
        ))
        .child(audit_sep(theme))
        .child(
            faint(format!("id {}", row.id), theme)
                .flex_none()
                .max_w(px(150.0))
                .truncate(),
        )
        .child(audit_sep(theme))
        .child(
            faint(format!("Key {key_label}"), theme)
                .max_w(px(120.0))
                .truncate(),
        )
        .child(audit_sep(theme))
        .child(
            faint(format!("会话 {session_label}"), theme)
                .max_w(px(150.0))
                .truncate(),
        )
        .child(view.record_control_flex_none(
            format!("audit-row-proto-{}", row.id),
            div()
                .flex_none()
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(rgb(theme.surface_alt))
                .border_1()
                .border_color(rgb(theme.border))
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_muted))
                .child(proto),
        ))
        .child(
            div()
                .id(named_id("audit-row-remote", &row.id))
                .flex_1()
                .min_w(px(24.0))
                .text_size(px(10.5))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
                .truncate()
                .tooltip(move |_window, cx| {
                    let label: gpui::SharedString = tip_remote.clone().into();
                    let theme = tip_theme.clone();
                    cx.new(|_| super::TooltipView { label, theme }).into()
                })
                .child(remote),
        );

    let mut content = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .h(px(64.0))
                .flex_none()
                .px(px(12.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(6.0))
                .child(line1)
                .child(line2),
        );
    if selected {
        content = content.child(view.record_control_in_wrapper(
            format!("audit-detail-{}", row.id),
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            render_detail(view, model, row, theme, cx),
        ));
    }
    card = card.child(content);
    view.record_control_in_wrapper(
        format!("audit-row-card-{}", row.id),
        div().w_full().min_w(px(0.0)).flex().flex_col(),
        card,
    )
}

fn render_records(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    fresh_ids: &[String],
    offset: i64,
    min_list_h: f32,
    card_pad: gpui::Pixels,
    tool_max_w: f32,
) -> gpui::AnyElement {
    let audit = &model.audit;
    let mut list = div()
        .id("audit-list")
        .w_full()
        .min_w(px(0.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .pr(px(4.0));
    if audit.page.items.is_empty() {
        list = list.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .py(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.0))
                .child(muted("暂无记录", theme))
                .child(faint("调整筛选条件后点击“查询”，或等待新的调用产生。", theme)),
        );
    }
    for row in &audit.page.items {
        let selected = audit.selected_id.as_deref() == Some(row.id.as_str());
        let fresh = fresh_ids.iter().any(|id| id == &row.id);
        list = list.child(render_record_item(
            view,
            model,
            row,
            selected,
            fresh,
            offset,
            tool_max_w,
            theme,
            cx,
        ));
    }
    let list = list.track_scroll(&view.audit_scroll);
    let list_wrapped = view.record_control_in_wrapper(
        "audit-list",
        div()
            .w_full()
            .min_w(px(0.0))
            .flex_1()
            .min_h(px(min_list_h))
            .flex()
            .flex_col()
            .overflow_hidden(),
        list,
    );
    card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_hidden()
        .p(card_pad)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    subheading("请求记录（参数/结果摘要已脱敏）", theme)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate(),
                )
                .child(faint(
                    format!(
                        "显示 {} / 匹配 {} 条",
                        audit.page.items.len(),
                        audit.page.total
                    ),
                    theme,
                )
                .flex_none()),
        )
        .child(list_wrapped)
        .into_any_element()
}

fn ts_to_rfc3339(ts_ms: i64) -> String {
    let secs = ts_ms / 1000;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        if m <= 2 { y + 1 } else { y },
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

pub(crate) fn render_detail(
    view: &AppView,
    model: &AppModel,
    row: &AuditRecord,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let remote = if row.remote_addr.is_empty() {
        "—".to_string()
    } else {
        row.remote_addr.clone()
    };
    let proto = audit_protocol_tag(row);
    let key_text = if row.key_id.is_empty() && row.key_name.is_empty() {
        "—".to_string()
    } else if row.key_name.is_empty() {
        row.key_id.clone()
    } else if row.key_id.is_empty() {
        row.key_name.clone()
    } else {
        format!("{} ({})", row.key_name, row.key_id)
    };
    let session_text = if row.browser_session_id.is_empty() {
        "—".to_string()
    } else {
        row.browser_session_id.clone()
    };
    let time_text = format!(
        "{} · {}",
        ov::format_local_hms(&ts_to_rfc3339(row.ts), model.utc_offset_seconds()),
        audit_duration_label(row.duration_ms)
    );
    let mut detail = div()
        .id(named_id("audit-detail-inner", &row.id))
        .w_full()
        .min_w(px(0.0))
        .px(px(12.0))
        .pt(px(10.0))
        .pb(px(12.0))
        .border_t_1()
        .border_color(rgb(theme.border))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .on_click(cx.listener(|_view, _event: &ClickEvent, _window, cx| {
            // Read-only detail content must not bubble to the row toggle.
            cx.stop_propagation();
        }))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .child(audit_kv(
                    view,
                    &row.id,
                    "request_id",
                    "请求 ID",
                    row.id.clone(),
                    true,
                    theme,
                ))
                .child(audit_kv(
                    view,
                    &row.id,
                    "remote",
                    "远端地址",
                    format!("{remote} · {proto}"),
                    true,
                    theme,
                ))
                .child(audit_kv(
                    view,
                    &row.id,
                    "key_session",
                    "Key / 会话",
                    format!("{key_text} · 会话 {session_text}"),
                    true,
                    theme,
                ))
                .child(audit_kv(
                    view,
                    &row.id,
                    "time",
                    "时间 / 耗时",
                    time_text,
                    true,
                    theme,
                )),
        );
    if !row.mcp_method.is_empty() || !row.decision.is_empty() || !row.profile.is_empty() {
        detail = detail.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .child(audit_kv(
                    view,
                    &row.id,
                    "method_decision",
                    "方法 / 决策",
                    format!(
                        "{} · {}",
                        if row.mcp_method.is_empty() { "—" } else { &row.mcp_method },
                        if row.decision.is_empty() { "—" } else { &row.decision }
                    ),
                    true,
                    theme,
                ))
                .child(audit_kv(
                    view,
                    &row.id,
                    "protocol",
                    "协议 / 传输",
                    if row.transport_mode.is_empty() && row.protocol_version.is_empty() {
                        "—".to_string()
                    } else {
                        format!("{} · {}", proto, row.transport_mode)
                    },
                    true,
                    theme,
                ))
                .child(audit_kv(
                    view,
                    &row.id,
                    "profile",
                    "Profile",
                    if row.profile.is_empty() { "—".to_string() } else { row.profile.clone() },
                    false,
                    theme,
                ))
                .child(audit_kv(
                    view,
                    &row.id,
                    "status",
                    "状态",
                    format!(
                        "{}（{}）",
                        audit_status_display(row),
                        if row.result_status.is_empty() { "—" } else { &row.result_status }
                    ),
                    true,
                    theme,
                )),
        );
    }
    if !row.params_redacted.is_empty() {
        detail = detail.child(render_detail_text_block(
            view,
            &row.id,
            "params",
            "输入参数（params_redacted）",
            &row.params_redacted,
            false,
            theme,
            cx,
        ));
    }
    if !row.result_summary.is_empty() {
        detail = detail.child(render_detail_text_block(
            view,
            &row.id,
            "result",
            "输出摘要（result_summary）",
            &row.result_summary,
            false,
            theme,
            cx,
        ));
    }
    if !row.error_code.is_empty() {
        detail = detail.child(render_detail_text_block(
            view,
            &row.id,
            "error",
            "错误信息（error_code）",
            &row.error_code,
            true,
            theme,
            cx,
        ));
    }
    if row.has_screenshot() {
        let shot_id = row.screenshot_id.clone();
        detail = detail.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(view.record_control_flex_none(
                    "audit-load-shot",
                    secondary_button("audit-load-shot", "加载截图预览", theme)
                        .on_click(cx.listener(move |view, _event: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            view.audit_screenshot(cx, &shot_id);
                        })),
                ))
                .child(faint(format!("screenshot_id={}", row.screenshot_id), theme).truncate()),
        );
    }
    if let Some(message) = model.audit.screenshot_error_for(&row.screenshot_id) {
        detail = detail.child(view.record_control_in_wrapper(
            "audit-screenshot-error",
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            error_box(message, theme).w_full().min_w(px(0.0)),
        ));
    }
    if let Some(preview) = &model.audit.screenshot {
        if !row.screenshot_id.is_empty() && row.screenshot_id == preview.id {
            detail = detail.child(view.record_control_in_wrapper(
                "audit-screenshot-preview",
                div().w_full().min_w(px(0.0)).flex().flex_col(),
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        info_box(
                            &format!(
                                "截图 {} · {} · {} 字节",
                                preview.id, preview.mime, preview.size_bytes
                            ),
                            theme,
                        )
                        .w_full()
                        .min_w(px(0.0)),
                    )
                    .child(
                        div()
                            .border_1()
                            .border_color(rgb(theme.border))
                            .rounded(px(9.0))
                            .p(px(4.0))
                            .child(img(preview.path.clone()).max_w(px(260.0))),
                    ),
            ));
        }
    }
    detail
}
