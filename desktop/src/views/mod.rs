//! GPUI management views for the four workspaces (macOS / Windows builds).

pub mod approval;
pub mod history;
pub mod keys;
pub mod overview;
pub mod sessions;
pub mod settings;

use gpui::{
    ClickEvent, Context, Div, ElementId, FontWeight, KeyDownEvent, MouseButton, SharedString,
    Stateful, div, prelude::*, px, rgb,
};

use crate::app::AppView;
use crate::model::{AppModel, RiskLevel, TextFieldId};
use crate::theme;

pub(crate) fn named_id(prefix: &str, value: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("{prefix}-{value}")))
}

pub(crate) fn card() -> Div {
    div()
        .p_3()
        .bg(rgb(theme::SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .rounded_md()
}

pub(crate) fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_lg()
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme::TEXT))
        .child(text.into())
}

pub(crate) fn subheading(text: impl Into<SharedString>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT))
        .child(text.into())
}

pub(crate) fn muted(text: impl Into<SharedString>) -> Div {
    div()
        .text_color(rgb(theme::MUTED))
        .child(text.into())
}

pub(crate) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .bg(rgb(theme::ACCENT))
        .text_color(rgb(theme::WHITE))
        .rounded_md()
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn secondary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .bg(rgb(theme::SURFACE_ALT))
        .text_color(rgb(theme::TEXT))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .rounded_md()
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn danger_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .bg(rgb(theme::DANGER))
        .text_color(rgb(theme::WHITE))
        .rounded_md()
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn success_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .bg(rgb(theme::SUCCESS))
        .text_color(rgb(theme::WHITE))
        .rounded_md()
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn badge(text: impl Into<SharedString>, fg: u32, bg: u32) -> Div {
    div()
        .px_2()
        .py_0p5()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .rounded_md()
        .child(text.into())
}

pub(crate) fn risk_badge(level: RiskLevel) -> Div {
    match level {
        RiskLevel::Info => badge(level.label(), theme::ACCENT, theme::ACCENT_SOFT),
        RiskLevel::Warning => badge(level.label(), theme::WARNING, theme::WARNING_SOFT),
        RiskLevel::Danger => badge(level.label(), theme::DANGER, theme::DANGER_SOFT),
    }
}

pub(crate) fn error_box(message: &str) -> Div {
    div()
        .p_2()
        .bg(rgb(theme::DANGER_SOFT))
        .text_color(rgb(theme::DANGER))
        .border_1()
        .border_color(rgb(theme::DANGER))
        .rounded_md()
        .child(message.to_string())
}

pub(crate) fn ok_box(message: &str) -> Div {
    div()
        .p_2()
        .bg(rgb(theme::SUCCESS_SOFT))
        .text_color(rgb(theme::SUCCESS))
        .border_1()
        .border_color(rgb(theme::SUCCESS))
        .rounded_md()
        .child(message.to_string())
}

pub(crate) fn info_box(message: &str) -> Div {
    div()
        .p_2()
        .bg(rgb(theme::ACCENT_SOFT))
        .text_color(rgb(theme::ACCENT))
        .border_1()
        .border_color(rgb(theme::ACCENT))
        .rounded_md()
        .child(message.to_string())
}

/// Small clickable text field. Clicking focuses it; key events edit the model
/// buffer via `AppView::on_field_key` (ASCII/Latin typing, backspace).
pub(crate) fn text_field(
    view: &AppView,
    model: &AppModel,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let value = model.field_text(id);
    let focused = view.focused_field == Some(id);
    let focus = view.field_focus(id);
    let display: SharedString = if value.is_empty() {
        placeholder.to_string().into()
    } else {
        value.into()
    };
    let text_color = if model.field_text(id).is_empty() {
        rgb(theme::MUTED)
    } else {
        rgb(theme::TEXT)
    };
    div()
        .id(ElementId::Name(SharedString::from(format!("field-{}", id.key()))))
        .track_focus(&focus)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _: &gpui::MouseDownEvent, window, cx| {
                view.focus_field(id, window, cx);
            }),
        )
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _window, cx| {
            view.on_field_key(id, event, cx);
        }))
        .min_w(px(180.0))
        .px_2()
        .py_1()
        .bg(rgb(theme::WHITE))
        .text_color(text_color)
        .border_1()
        .border_color(if focused { rgb(theme::ACCENT) } else { rgb(theme::BORDER) })
        .rounded_md()
        .cursor_text()
        .child(display)
}

pub(crate) fn labeled_field(
    label: &str,
    view: &AppView,
    model: &AppModel,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_color(rgb(theme::MUTED)).child(label.to_string()))
        .child(text_field(view, model, id, placeholder, cx))
}

pub(crate) fn selectable_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let (fg, bg, border) = if selected {
        (theme::WHITE, theme::ACCENT, theme::ACCENT)
    } else {
        (theme::TEXT, theme::SURFACE_ALT, theme::BORDER)
    };
    div()
        .id(id)
        .px_3()
        .py_1()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .border_1()
        .border_color(rgb(border))
        .rounded_md()
        .cursor_pointer()
        .on_click(on_click)
        .child(label.into())
}

pub(crate) fn checkbox_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    cx: &mut Context<AppView>,
    on_toggle: impl Fn(&mut AppView, &mut Context<AppView>) + 'static + Clone,
) -> Stateful<Div> {
    let cb = cx.listener(move |view, _: &ClickEvent, _window, cx| on_toggle(view, cx));
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .on_click(cb)
        .child(
            div()
                .w(px(16.0))
                .h(px(16.0))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .rounded_md()
                .bg(rgb(if checked { theme::ACCENT } else { theme::WHITE }))
                .text_color(rgb(theme::WHITE))
                .flex()
                .items_center()
                .justify_center()
                .child(if checked { "✓" } else { "" }),
        )
        .child(div().child(label.into()))
}

pub(crate) fn render_workspace(
    view: &AppView,
    model: &AppModel,
    cx: &mut Context<AppView>,
 ) -> gpui::AnyElement {
    match model.workspace {
        crate::model::Workspace::Overview => overview::render(view, model, cx).into_any_element(),
        crate::model::Workspace::Keys => keys::render(view, model, cx).into_any_element(),
        crate::model::Workspace::Settings => settings::render(view, model, cx).into_any_element(),
        crate::model::Workspace::History => history::render(view, model, cx).into_any_element(),
    }
}