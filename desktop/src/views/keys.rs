//! API Key 与接入端 workspace: metadata list, creation wizard with default-off
//! advanced switches + risk acknowledgement, one-time secret, disable/rotate/
//! revoke and permission editing. All operations and ElementIds are preserved.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    card_bg, checkbox_row, danger_button, error_box, faint, labeled_field, muted, named_id,
    ok_box, secondary_button, selectable_chip, status_pill, subheading, button,
};
use crate::app::AppView;
use crate::model::{ADVANCED_CAPS, AppModel, StatusTone, TextFieldId};
use crate::theme::Theme;

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let keys = &model.keys;
    let mut content = div().flex().flex_col().gap(px(14.0)).w_full();

    if let Some(err) = &keys.error {
        content = content.child(error_box(err, theme));
    }
    if let Some(ok) = &keys.last_result {
        content = content.child(ok_box(ok, theme));
    }

    // One-time secret panel (amber warning).
    if let Some(secret) = &keys.one_time_secret {
        content = content.child(
            div()
                .p(px(14.0))
                .bg(rgb(theme.approval_bg))
                .border_1()
                .border_color(rgb(theme.approval_border))
                .rounded(px(13.0))
                .flex()
                .flex_col()
                .gap(px(9.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded(px(7.0))
                                .bg(rgb(theme.approval_icon_bg))
                                .text_color(rgb(theme.approval_primary))
                                .text_size(px(12.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("!"),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.approval_title))
                                .child(secret.title.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.approval_reason))
                        .child(format!(
                            "Key：{}（{}）· 该 secret 仅显示一次，复制或关闭后将清除，请立即安全保存。",
                            secret.key_name, secret.key_id
                        )),
                )
                .child(
                    div()
                        .p(px(10.0))
                        .bg(rgb(theme.surface))
                        .border_1()
                        .border_color(rgb(theme.border))
                        .rounded(px(9.0))
                        .text_size(px(12.0))
                        .font_family(crate::theme::mono_font_family())
                        .text_color(rgb(theme.text))
                        .child(secret.token.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            super::approval_primary_button("keys-copy-secret", "复制并清除显示", theme)
                                .on_click(cx.listener(|view, _, _, cx| view.copy_secret(cx))),
                        )
                        .child(
                            secondary_button("keys-clear-secret", "关闭并清除", theme)
                                .on_click(cx.listener(|view, _, _, cx| view.clear_secret(cx))),
                        ),
                ),
        );
    }

    // Creation wizard.
    if keys.show_wizard {
        let mut wizard = card_bg(theme)
            .p(px(15.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(subheading("新建 Key 向导", theme))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(labeled_field(
                        "Key 名称",
                        view,
                        model,
                        theme,
                        TextFieldId::KeyName,
                        "例如 desktop-key",
                        cx,
                    ))
                    .child(labeled_field(
                        "绑定 Profile（运行时 ID）",
                        view,
                        model,
                        theme,
                        TextFieldId::KeyProfile,
                        "Default",
                        cx,
                    )),
            );
        if !keys.profiles.is_empty() {
            let mut chips = div().flex().flex_row().gap(px(6.0));
            for p in &keys.profiles {
                let pid = p.id.clone();
                let selected = keys.wizard.profile == p.id;
                chips = chips.child(selectable_chip(
                    named_id("wizard-profile", &p.id),
                    p.id.clone(),
                    selected,
                    theme,
                    cx.listener(move |view, _, _, cx| view.set_wizard_profile(cx, &pid)),
                ));
            }
            wizard = wizard.child(chips);
        }
        wizard = wizard.child(labeled_field(
            "允许域名（可选，逗号/换行分隔，留空不限）",
            view,
            model,
            theme,
            TextFieldId::KeyDomains,
            "example.com, *.internal.test",
            cx,
        ));
        wizard = wizard.child(subheading("高级能力（默认全部关闭）", theme));
        for info in ADVANCED_CAPS {
            let enabled = keys.wizard.advanced.get(info.cap);
            let next = !enabled;
            let cap = info.cap;
            wizard = wizard.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id(named_id("wizard-adv", info.key))
                            .w(px(18.0))
                            .h(px(18.0))
                            .border_1()
                            .border_color(rgb(theme.border_strong))
                            .rounded(px(4.0))
                            .bg(rgb(if enabled { theme.primary } else { theme.surface }))
                            .text_color(rgb(theme.primary_text))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.toggle_wizard_advanced(cx, cap, next)
                            }))
                            .child(if enabled { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.text))
                                    .child(info.title),
                            )
                            .child(faint(info.risk, theme)),
                    ),
            );
        }
        if keys.wizard.advanced.any() {
            wizard = wizard.child(checkbox_row(
                "wizard-ack",
                "我已阅读并确认开启以上高级能力的风险（advanced_ack）",
                keys.wizard.advanced_ack,
                theme,
                cx,
                |view, cx| view.toggle_wizard_ack(cx, !view.snapshot().keys.wizard.advanced_ack),
            ));
            if !keys.wizard.advanced_ack {
                wizard = wizard.child(error_box("开启任一高级能力前必须勾选风险确认后才能提交。", theme));
            }
        }
        wizard = wizard.child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    button("keys-create-submit", "创建 Key", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.create_key(cx))),
                )
                .child(
                    secondary_button("keys-create-cancel", "取消", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.toggle_key_wizard(cx))),
                ),
        );
        content = content.child(wizard);
    }

    // Main two-column area: list + selected key editor.
    let mut left = div().flex_grow(1.0).min_w(px(0.0)).flex().flex_col().gap(px(10.0));
    let mut list_card = card_bg(theme)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(subheading("API Key 列表", theme))
                .child(faint(format!("{} 个", keys.keys.len()), theme)),
        );
    if keys.keys.is_empty() {
        list_card = list_card.child(
            div()
                .py(px(18.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.0))
                .child(muted("暂无 Key", theme))
                .child(faint("点击右上角“新建 Key”创建第一个接入端密钥。", theme)),
        );
    }
    for key in &keys.keys {
        let id = key.id.clone();
        let selected = keys.selected_id.as_deref() == Some(key.id.as_str());
        let tone = if key.revoked {
            StatusTone::Danger
        } else if key.disabled {
            StatusTone::Warning
        } else {
            StatusTone::Success
        };
        list_card = list_card.child(
            div()
                .id(named_id("key-row", &key.id))
                .p(px(11.0))
                .bg(rgb(if selected { theme.accent_soft } else { theme.surface }))
                .border_1()
                .border_color(rgb(if selected { theme.accent } else { theme.border }))
                .rounded(px(11.0))
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .on_click(cx.listener(move |view, _, _, cx| view.select_key(cx, &id)))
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
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text))
                                        .truncate()
                                        .child(key.name.clone()),
                                )
                                .child(
                                    faint(format!("{} · id {}", key.profile, key.id), theme)
                                        .truncate(),
                                ),
                        )
                        .child(status_pill(key.status_label(), tone, theme).flex_none()),
                )
                .child(faint(
                    format!(
                        "scopes: {} · {} · 更新 {}",
                        key.scopes.join(", "),
                        key.advanced.summary(),
                        key.updated_at
                    ),
                    theme,
                ))
                .child(faint(
                    if key.allowed_domains.is_empty() {
                        "允许域名：不限".to_string()
                    } else {
                        format!("允许域名：{}", key.allowed_domains.join(", "))
                    },
                    theme,
                )),
        );
    }
    left = left.child(list_card);

    if let Some(key) = keys.selected_key() {
        let key_id = key.id.clone();
        let disabled = key.disabled;
        let mut detail = card_bg(theme)
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.text))
                                    .child(format!("选中 Key：{}（{}）", key.name, key.id)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                secondary_button(
                                    "key-toggle-disabled",
                                    if disabled { "启用 Key" } else { "禁用 Key" },
                                    theme,
                                )
                                .flex_none()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.toggle_key_disabled(cx, &key_id, !disabled)
                                })),
                            )
                            .child(
                                secondary_button("key-rotate", "轮换 secret", theme)
                                    .flex_none()
                                    .on_click(cx.listener(|view, _, _, cx| view.rotate_selected_key(cx))),
                            )
                            .child(
                                view.record_control_flex_none(
                                    "key-revoke",
                                    danger_button("key-revoke", "撤销 Key", theme)
                                        .flex_none()
                                        .on_click(cx.listener(|view, _, _, cx| view.revoke_selected_key(cx))),
                                ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(labeled_field(
                        "Profile",
                        view,
                        model,
                        theme,
                        TextFieldId::KeyEditProfile,
                        "Default",
                        cx,
                    ))
                    .child(labeled_field(
                        "允许域名（逗号/换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::KeyEditDomains,
                        "留空不限",
                        cx,
                    )),
            )
            .child(subheading("高级能力权限", theme));
        for info in ADVANCED_CAPS {
            let enabled = keys.edit.advanced.get(info.cap);
            let next = !enabled;
            let cap = info.cap;
            detail = detail.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id(named_id("edit-adv", info.key))
                            .w(px(18.0))
                            .h(px(18.0))
                            .border_1()
                            .border_color(rgb(theme.border_strong))
                            .rounded(px(4.0))
                            .bg(rgb(if enabled { theme.primary } else { theme.surface }))
                            .text_color(rgb(theme.primary_text))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.toggle_edit_advanced(cx, cap, next)
                            }))
                            .child(if enabled { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.text))
                                    .child(info.title),
                            )
                            .child(faint(info.risk, theme)),
                    ),
            );
        }
        let needs_ack = keys.edit.advanced.enables_new_over(&key.advanced);
        if keys.edit.advanced.any() {
            detail = detail.child(checkbox_row(
                "edit-ack",
                "我已阅读并确认开启以上高级能力的风险（advanced_ack）",
                keys.edit.advanced_ack,
                theme,
                cx,
                |view, cx| view.toggle_edit_ack(cx, !view.snapshot().keys.edit.advanced_ack),
            ));
        }
        if needs_ack && !keys.edit.advanced_ack {
            detail = detail.child(error_box("新增开启高级能力前必须勾选风险确认。", theme));
        }
        detail = detail.child(
            view.record_control(
                "key-save-edit",
                button("key-save-edit", "保存权限", theme)
                    .on_click(cx.listener(|view, _, _, cx| view.save_key_edit(cx))),
            ),
        );
        content = content.child(
            div()
                .flex()
                .flex_row()
                .gap(px(14.0))
                .items_start()
                .child(left)
                .child(div().w(px(400.0)).flex_none().min_w(px(0.0)).child(detail)),
        );
    } else {
        content = content.child(left);
        if !keys.keys.is_empty() {
            content = content.child(
                card_bg(theme)
                    .p(px(14.0))
                    .child(muted("点击列表中的 Key 查看元数据并执行禁用/轮换/撤销。", theme)),
            );
        }
    }
    content
}
