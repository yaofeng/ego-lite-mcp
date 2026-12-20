//! Shared Profile picker (input + dropdown) and new-Profile confirmation modal.
//!
//! The input reuses the existing `text_field` look and keeps displaying the
//! human name while the model stores the runtime Profile ID submitted with
//! Key create/update. The dropdown lists live runtime profiles sorted with the
//! default first, disambiguates duplicate names with their full ID, filters by
//! name/ID, and exposes loading/empty/no-match/error states. The modal mirrors
//! the approval dialog overlay/surface/rounded/footer layout.

use gpui::{AnyElement, Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    approval_primary_button, badge, error_box, faint, muted, named_id, overlay, secondary_button,
    text_field,
};
use crate::app::AppView;
use crate::model::{
    AppModel, ProfileCreateDialogState, ProfileField, ProfileLoadState, TextFieldId,
    PROFILE_DIALOG_CONFIRM_HINT, PROFILE_DIALOG_TITLE_CREATE, PROFILE_DIALOG_TITLE_FAILED,
    PROFILE_EMPTY_TEXT, PROFILE_LOAD_FAILED_TEXT, PROFILE_LOADING_TEXT, PROFILE_NO_MATCH_TEXT,
    PROFILE_UNSUPPORTED_TEXT,
};
use crate::theme::Theme;

fn profile_name(profile: &crate::model::ProfileInfo) -> String {
    if profile.name.trim().is_empty() {
        profile.id.clone()
    } else {
        profile.name.trim().to_string()
    }
}

pub(crate) fn field(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    field: ProfileField,
    label: &str,
    placeholder: &str,
    id: TextFieldId,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let keys = &model.keys;
    let open = keys
        .profile_dropdown
        .as_ref()
        .filter(|d| d.field == field)
        .cloned();
    let ok = open.is_some();
    let wrapper_id = named_id("profile-field", field.key());
    let mut wrapper = div()
        .id(wrapper_id)
        .flex()
        .flex_col()
        .gap(px(5.0))
        .min_w(px(280.0))
        .relative()
        .child(faint(label, theme))
        .child(text_field(view, model, theme, id, placeholder, cx))
        .child(faint("输入名称或 Profile ID", theme));
    if ok {
        wrapper = wrapper.on_mouse_down_out(cx.listener(
            |view, _: &gpui::MouseDownEvent, _window, cx| {
                view.close_profile_dropdown(cx);
            },
        ));
    }
    if let Some(dd) = open {
        let panel_id = named_id("profile-dropdown", field.key());
        let mut panel = div()
            .id(panel_id)
            .w_full()
            .p(px(6.0))
            .bg(rgb(theme.surface))
            .border_1()
            .border_color(rgb(theme.border_strong))
            .rounded(px(10.0))
            .flex()
            .flex_col()
            .gap(px(4.0));
        if let Some(hint) = &dd.hint {
            panel = panel.child(
                div()
                    .px(px(6.0))
                    .py(px(3.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme.warning))
                    .child(hint.clone()),
            );
        }
        match &keys.profile_load {
            ProfileLoadState::Loading => {
                panel = panel.child(div().px(px(6.0)).py(px(6.0)).child(muted(PROFILE_LOADING_TEXT, theme)));
            }
            ProfileLoadState::Failed(reason) => {
                let retry_id = named_id("profile-retry-load", field.key());
                let retry_control_id = format!("profile-retry-load-{}", field.key());
                panel = panel.child(
                    div()
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(muted(PROFILE_LOAD_FAILED_TEXT, theme))
                        .child(faint(reason.clone(), theme))
                        .child(view.record_control(
                            retry_control_id,
                            secondary_button(retry_id, "重试加载", theme)
                                .on_click(cx.listener(|view, _, _, cx| view.retry_profiles_load(cx))),
                        )),
                );
            }
            ProfileLoadState::Idle | ProfileLoadState::Loaded => {
                if keys.profiles.is_empty() {
                    panel = panel.child(
                        div()
                            .px(px(6.0))
                            .py(px(6.0))
                            .child(muted(PROFILE_EMPTY_TEXT, theme)),
                    );
                } else {
                    let options = keys.dropdown_profile_options(field);
                    if options.is_empty() {
                        panel = panel.child(
                            div()
                                .px(px(6.0))
                                .py(px(6.0))
                                .child(muted(PROFILE_NO_MATCH_TEXT, theme)),
                        );
                    } else {
                        let list_id = named_id("profile-options", field.key());
                        let mut list = div()
                            .id(list_id)
                            .max_h(px(260.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(2.0));
                        let current_text = keys.profile_text(field).trim().to_lowercase();
                        let selected_id = keys.profile_selected_id(field).map(str::to_string);
                        for (idx, option) in options.iter().enumerate() {
                            let pid = option.profile.id.clone();
                            let active = dd.active_index == Some(idx);
                            let selected = selected_id.as_deref() == Some(pid.as_str())
                                || current_text == option.display_label.to_lowercase();
                            let bg = if active || selected {
                                theme.accent_soft
                            } else {
                                theme.surface
                            };
                            let row_id = named_id(
                                &format!("profile-option-{}", field.key()),
                                &option.profile.id,
                            );
                            let mut main = div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text))
                                        .child(profile_name(&option.profile)),
                                );
                            if option.profile.is_default {
                                main = main.child(badge("默认", theme.accent, theme.accent_soft));
                            }
                            let mut row = div()
                                .id(row_id)
                                .p(px(8.0))
                                .rounded(px(8.0))
                                .bg(rgb(bg))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.select_profile_option(cx, field, &pid);
                                }))
                                .child(main);
                            if option.duplicate_name {
                                row = row.child(faint(option.profile.id.clone(), theme));
                            }
                            let control_id = format!(
                                "profile-option-{}-{}",
                                field.key(),
                                option.profile.id
                            );
                            list = list.child(view.record_control(control_id, row));
                        }
                        panel = panel.child(list);
                    }
                }
            }
        }
        wrapper = wrapper.child(panel);
    }
    wrapper.into_any_element()
}

pub(crate) fn render_dialog(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let Some(dialog) = &model.keys.profile_dialog else {
        return div().into_any_element();
    };
    let state = dialog.state.clone();
    let busy = matches!(state, ProfileCreateDialogState::Creating);
    let title = match state {
        ProfileCreateDialogState::Confirm | ProfileCreateDialogState::Creating => {
            PROFILE_DIALOG_TITLE_CREATE
        }
        ProfileCreateDialogState::Failed(_) | ProfileCreateDialogState::Unsupported => {
            PROFILE_DIALOG_TITLE_FAILED
        }
    };
    let subtitle = match state {
        ProfileCreateDialogState::Unsupported => "需要可用的 createProfile 运行时接口。",
        _ => "Profile 创建是独立持久化操作，Key 尚未提交。",
    };
    let body: AnyElement = match &state {
        ProfileCreateDialogState::Confirm | ProfileCreateDialogState::Creating => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child(dialog.confirm_message()),
            )
            .child(muted(PROFILE_DIALOG_CONFIRM_HINT, theme))
            .into_any_element(),
        ProfileCreateDialogState::Failed(reason) => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child(dialog.failed_message()),
            )
            .child(error_box(reason, theme))
            .into_any_element(),
        ProfileCreateDialogState::Unsupported => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text))
                    .child(PROFILE_UNSUPPORTED_TEXT),
            )
            .into_any_element(),
    };
    let close = view.record_control(
        "profile-dialog-close-x",
        div()
            .id(named_id("profile-dialog", "x"))
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(8.0))
            .bg(rgb(theme.dialog_close_bg))
            .text_color(rgb(theme.dialog_close_fg))
            .text_size(px(13.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .opacity(if busy { 0.6 } else { 1.0 })
            .on_click(cx.listener(|view, _, window, cx| view.profile_dialog_cancel(window, cx)))
            .child("×"),
    );
    let footer_left: AnyElement = match &state {
        ProfileCreateDialogState::Confirm
        | ProfileCreateDialogState::Creating
        | ProfileCreateDialogState::Failed(_) => view
            .record_control(
                "profile-dialog-cancel",
                secondary_button(named_id("profile-dialog", "cancel"), "取消", theme)
                    .opacity(if busy { 0.6 } else { 1.0 })
                    .on_click(cx.listener(|view, _, window, cx| view.profile_dialog_cancel(window, cx))),
            )
            .into_any_element(),
        ProfileCreateDialogState::Unsupported => view
            .record_control(
                "profile-dialog-close",
                secondary_button("profile-dialog-close", "关闭", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.profile_dialog_cancel(window, cx))),
            )
            .into_any_element(),
    };
    let footer_right: AnyElement = match &state {
        ProfileCreateDialogState::Confirm => view
            .record_control(
                "profile-dialog-confirm",
                approval_primary_button("profile-dialog-confirm", "新建并继续", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.profile_dialog_primary(window, cx))),
            )
            .into_any_element(),
        ProfileCreateDialogState::Creating => div()
            .id("profile-dialog-confirm")
            .px(px(18.0))
            .py(px(9.0))
            .bg(rgb(theme.approval_primary))
            .text_color(rgb(theme.approval_primary_text))
            .text_size(px(12.0))
            .font_weight(FontWeight::BOLD)
            .rounded(px(8.0))
            .opacity(0.6)
            .child("正在创建…")
            .into_any_element(),
        ProfileCreateDialogState::Failed(_) => view
            .record_control(
                "profile-dialog-retry",
                approval_primary_button("profile-dialog-retry", "重试创建", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.profile_dialog_primary(window, cx))),
            )
            .into_any_element(),
        ProfileCreateDialogState::Unsupported => view
            .record_control(
                "profile-dialog-refresh",
                approval_primary_button("profile-dialog-refresh", "刷新 Profile 列表", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.profile_dialog_primary(window, cx))),
            )
            .into_any_element(),
    };
    let modal = div()
        .id("profile-create-modal")
        .w(px(500.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(15.0))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .p(px(20.0))
                .flex()
                .flex_col()
                .gap(px(13.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(12.0))
                        .child(
                            div()
                                .w(px(38.0))
                                .h(px(38.0))
                                .flex_none()
                                .rounded(px(11.0))
                                .bg(rgb(theme.approval_icon_bg))
                                .text_color(rgb(theme.approval_primary))
                                .text_size(px(18.0))
                                .font_weight(FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("+"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(18.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme.approval_title))
                                        .child(title),
                                )
                                .child(muted(subtitle, theme)),
                        )
                        .child(close),
                )
                .child(body)
                .child(div().h(px(1.0)).w_full().bg(rgb(theme.border)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(footer_left)
                        .child(footer_right),
                ),
        );
    div()
        .id("profile-dialog-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(overlay(theme))
        .occlude()
        .child(modal)
        .into_any_element()
}