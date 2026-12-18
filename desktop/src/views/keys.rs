//! API Key workspace: metadata list, creation wizard with default-off advanced
//! switches + risk acknowledgement, one-time secret, disable/rotate/revoke and
//! permission editing.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    button, card, checkbox_row, danger_button, error_box, heading, labeled_field, muted,
    named_id, ok_box, secondary_button, subheading,
};
use crate::app::AppView;
use crate::model::{ADVANCED_CAPS, AppModel, TextFieldId};
use crate::theme;

pub(crate) fn render(view: &AppView, model: &AppModel, cx: &mut Context<AppView>) -> impl IntoElement {
    let keys = &model.keys;
    let mut content = div().flex().flex_col().gap_3().child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(heading("API Key"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        secondary_button("keys-refresh", "刷新列表")
                            .on_click(cx.listener(|view, _, _, cx| view.keys_refresh(cx))),
                    )
                    .child(
                        button(
                            "keys-toggle-wizard",
                            if keys.show_wizard { "收起新建向导" } else { "新建 Key" },
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.toggle_key_wizard(cx))),
                    ),
            ),
    );
    if let Some(err) = &keys.error {
        content = content.child(error_box(err));
    }
    if let Some(ok) = &keys.last_result {
        content = content.child(ok_box(ok));
    }

    // One-time secret panel.
    if let Some(secret) = &keys.one_time_secret {
        content = content.child(
            card()
                .flex()
                .flex_col()
                .gap_2()
                .border_1()
                .border_color(rgb(theme::WARNING))
                .bg(rgb(theme::WARNING_SOFT))
                .child(subheading(secret.title.clone()))
                .child(muted(format!(
                    "Key：{}（{}）· 该 secret 仅显示一次，复制或关闭后将清除，请立即安全保存。",
                    secret.key_name, secret.key_id
                )))
                .child(
                    div()
                        .p_2()
                        .bg(rgb(theme::WHITE))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .rounded_md()
                        .child(secret.token.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            button("keys-copy-secret", "复制并清除显示")
                                .on_click(cx.listener(|view, _, _, cx| view.copy_secret(cx))),
                        )
                        .child(
                            secondary_button("keys-clear-secret", "关闭并清除")
                                .on_click(cx.listener(|view, _, _, cx| view.clear_secret(cx))),
                        ),
                ),
        );
    }

    // Creation wizard.
    if keys.show_wizard {
        let mut wizard = card()
            .flex()
            .flex_col()
            .gap_2()
            .child(subheading("新建 Key 向导"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .child(labeled_field(
                        "Key 名称",
                        view,
                        model,
                        TextFieldId::KeyName,
                        "例如 desktop-key",
                        cx,
                    ))
                    .child(labeled_field(
                        "绑定 Profile（运行时 ID）",
                        view,
                        model,
                        TextFieldId::KeyProfile,
                        "Default",
                        cx,
                    )),
            );
        if !keys.profiles.is_empty() {
            let mut chips = div().flex().flex_row().gap_2();
            for p in &keys.profiles {
                let pid = p.id.clone();
                let selected = keys.wizard.profile == p.id;
                chips = chips.child(
                    super::selectable_chip(
                        named_id("wizard-profile", &p.id),
                        p.id.clone(),
                        selected,
                        cx.listener(move |view, _, _, cx| view.set_wizard_profile(cx, &pid)),
                    ),
                );
            }
            wizard = wizard.child(chips);
        }
        wizard = wizard.child(labeled_field(
            "允许域名（可选，逗号/换行分隔，留空不限）",
            view,
            model,
            TextFieldId::KeyDomains,
            "example.com, *.internal.test",
            cx,
        ));
        wizard = wizard.child(subheading("高级能力（默认全部关闭）"));
        for info in ADVANCED_CAPS {
            let enabled = keys.wizard.advanced.get(info.cap);
            let next = !enabled;
            let cap = info.cap;
            wizard = wizard.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(named_id("wizard-adv", info.key))
                            .w(px(18.0))
                            .h(px(18.0))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .rounded_md()
                            .bg(rgb(if enabled { theme::ACCENT } else { theme::WHITE }))
                            .text_color(rgb(theme::WHITE))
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
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(info.title))
                            .child(muted(info.risk)),
                    ),
            );
        }
        if keys.wizard.advanced.any() {
            wizard = wizard.child(checkbox_row(
                "wizard-ack",
                "我已阅读并确认开启以上高级能力的风险（advanced_ack）",
                keys.wizard.advanced_ack,
                cx,
                |view, cx| view.toggle_wizard_ack(cx, !view.snapshot().keys.wizard.advanced_ack),
            ));
            if !keys.wizard.advanced_ack {
                wizard = wizard.child(error_box("开启任一高级能力前必须勾选风险确认后才能提交。"));
            }
        }
        wizard = wizard.child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(
                    button("keys-create-submit", "创建 Key")
                        .on_click(cx.listener(|view, _, _, cx| view.create_key(cx))),
                )
                .child(
                    secondary_button("keys-create-cancel", "取消")
                        .on_click(cx.listener(|view, _, _, cx| view.toggle_key_wizard(cx))),
                ),
        );
        content = content.child(wizard);
    }

    // Key list.
    let mut list = card().flex().flex_col().gap_2().child(subheading(format!(
        "Key 列表（{} 个）",
        keys.keys.len()
    )));
    if keys.keys.is_empty() {
        list = list.child(muted("暂无 Key；点击“新建 Key”创建。"));
    }
    for key in &keys.keys {
        let id = key.id.clone();
        let selected = keys.selected_id.as_deref() == Some(key.id.as_str());
        let status_color = if key.revoked {
            rgb(theme::DANGER)
        } else if key.disabled {
            rgb(theme::WARNING)
        } else {
            rgb(theme::SUCCESS)
        };
        list = list.child(
            div()
                .id(named_id("key-row", &key.id))
                .p_2()
                .bg(rgb(if selected { theme::ACCENT_SOFT } else { theme::WHITE }))
                .border_1()
                .border_color(rgb(if selected { theme::ACCENT } else { theme::BORDER }))
                .rounded_md()
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap_1()
                .on_click(cx.listener(move |view, _, _, cx| view.select_key(cx, &id)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(key.name.clone()))
                        .child(muted(format!("{} · id {}", key.profile, key.id)))
                        .child(div().text_color(status_color).child(key.status_label()))
                        .child(muted(format!("更新 {}", key.updated_at))),
                )
                .child(muted(format!(
                    "scopes: {} · {}",
                    key.scopes.join(", "),
                    key.advanced.summary()
                )))
                .child(muted(if key.allowed_domains.is_empty() {
                    "允许域名：不限".to_string()
                } else {
                    format!("允许域名：{}", key.allowed_domains.join(", "))
                })),
        );
    }
    content = content.child(list);

    // Selected key actions + permission editor.
    if let Some(key) = keys.selected_key() {
        let key_id = key.id.clone();
        let disabled = key.disabled;
        let mut detail = card()
            .flex()
            .flex_col()
            .gap_2()
            .child(subheading(format!("选中 Key：{}（{}）", key.name, key.id)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        secondary_button(
                            "key-toggle-disabled",
                            if disabled { "启用 Key" } else { "禁用 Key" },
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.toggle_key_disabled(cx, &key_id, !disabled)
                        })),
                    )
                    .child(
                        secondary_button("key-rotate", "轮换 secret")
                            .on_click(cx.listener(|view, _, _, cx| view.rotate_selected_key(cx))),
                    )
                    .child(
                        danger_button("key-revoke", "撤销 Key")
                            .on_click(cx.listener(|view, _, _, cx| view.revoke_selected_key(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .child(labeled_field(
                        "Profile",
                        view,
                        model,
                        TextFieldId::KeyEditProfile,
                        "Default",
                        cx,
                    ))
                    .child(labeled_field(
                        "允许域名（逗号/换行分隔）",
                        view,
                        model,
                        TextFieldId::KeyEditDomains,
                        "留空不限",
                        cx,
                    )),
            );
        for info in ADVANCED_CAPS {
            let enabled = keys.edit.advanced.get(info.cap);
            let next = !enabled;
            let cap = info.cap;
            detail = detail.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(named_id("edit-adv", info.key))
                            .w(px(18.0))
                            .h(px(18.0))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .rounded_md()
                            .bg(rgb(if enabled { theme::ACCENT } else { theme::WHITE }))
                            .text_color(rgb(theme::WHITE))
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
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(info.title))
                            .child(muted(info.risk)),
                    ),
            );
        }
        let needs_ack = keys.edit.advanced.enables_new_over(&key.advanced);
        if keys.edit.advanced.any() {
            detail = detail.child(checkbox_row(
                "edit-ack",
                "我已阅读并确认开启以上高级能力的风险（advanced_ack）",
                keys.edit.advanced_ack,
                cx,
                |view, cx| view.toggle_edit_ack(cx, !view.snapshot().keys.edit.advanced_ack),
            ));
        }
        if needs_ack && !keys.edit.advanced_ack {
            detail = detail.child(error_box("新增开启高级能力前必须勾选风险确认。"));
        }
        detail = detail.child(
            button("key-save-edit", "保存权限")
                .on_click(cx.listener(|view, _, _, cx| view.save_key_edit(cx))),
        );
        content = content.child(detail);
    } else if !keys.keys.is_empty() {
        content = content.child(card().child(muted("点击列表中的 Key 查看元数据并执行禁用/轮换/撤销。")));
    }
    content
}