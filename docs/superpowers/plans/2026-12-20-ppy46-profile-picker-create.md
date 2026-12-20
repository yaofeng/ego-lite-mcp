# PPY-46 Profile 选择与创建 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 按 PPY-46 已确认方案与 UI/UX 设计，实现 sidecar `profile_create` 运行时 op 与 `profiles.create` IPC，以及桌面端 Key 新建/修改表单的 Profile 下拉选择、过滤、重名消歧、新建确认弹窗、失败重试和旧运行时兼容。

**Architecture:** Go 适配脚本新增 `profile_create`（调用 `createProfile(name)` 并返回 `{id,name}`，缺失 API 返回 `profile_create_unsupported`），`internal/app` 新增 `profiles.create` IPC 并在运行时层映射错误；Rust 平台无关模型（`model/keys.rs`、`model/app.rs`）承载 Profile 加载状态、下拉过滤/排序/匹配、确认弹窗、待提交动作与自动续提、Profile 创建失败/不支持/Key 失败保留新 Profile；GPUI 视图（`views/profile_picker.rs`、`views/keys.rs`、`app.rs`）接入共享控件与全屏弹窗；fakeego/harness 补齐 profile_create 以支持回归测试。

**Tech Stack:** Go 1.26、Rust 2024（GPUI 0.3、serde_json）、Cargo/Rust 单测 + macOS 目标 `cargo check`。

**Spec:** 本 Issue 评论中已确认方案（Athena 2026-12-20 04:49）与「最强大脑-1」UI/UX 设计（2026-12-20 04:55）以及 Athena 的开发派工评论（2026-12-20 04:56）。

## Global Constraints

- 绑定提交必须始终使用运行时 Profile ID；显示名仅用于展示/过滤/消歧。
- 新建或修改时输入不存在 Profile，必须先弹确认「Profile “{输入值}” 不存在，是否新建？」，确认后调用 `ego.createProfile(name)`，成功用返回的 `id` 绑定并刷新列表，再自动继续原 Key 创建/保存。
- 取消/关闭/Esc 关闭弹窗并保留输入，不提交 Key；创建失败弹窗切换「无法创建 Profile」并提供「取消」「重试创建」。
- `createProfile` 不可用（旧运行时）展示固定中文提示，提供「关闭」「刷新 Profile 列表」，刷新后回到下拉选择流程。
- 新建 Profile 成功而后续 Key 创建/保存失败时保留新 Profile 及表单选中态，错误提示「Profile 已创建，但 Key 保存失败，请重试当前操作。」且不回滚 Profile。
- Profile 列表加载中/加载失败时提交动作必须等待列表恢复，不得把加载故障当成新 Profile；加载失败提供「重试加载」。
- 下拉排序：默认 Profile 置顶，其余名称大小写不敏感升序，再按 ID 升序；过滤对名称与 ID 大小写不敏感包含匹配；精确匹配唯一名称/ID 解析为 ID；精确实名重名显示「请选择带 ID 的 Profile」。
- 不新增第三方 Go/Rust 依赖；保持现有 IPC 字段、控件 ID（`field-key-profile`、`field-key-edit-profile`、`key-save-edit`、`keys-create-submit`）和现有测试兼容；不执行版本发布/tag 操作。

## Review Focus

- 运行时 `createProfile` 返回的 `id` 与 `name` 不同（如重名或生成 ID）：Key 必须绑定 `id`，表单显示名称，重名选中值带 ID。
- 重名 Profile 精确输入名称时（无 ID）不得提交，也不得弹新建确认；必须提示「请选择带 ID 的 Profile」。
- 用户在列表加载中点击创建/保存后列表返回失败再重试成功：待提交动作应自动续提，而不是丢失或误判为新 Profile。
- 创建 Profile 请求进行中重复点击「新建并继续」/「重试创建」只能发送一次 `profiles.create`。
- 旧运行时 `createProfile` 不存在时返回明确 code 而非泛化 `upstream_unavailable`；桌面端刷新列表后表单输入与其它字段保持。
- 新建 Profile 成功后（或 Key 提交失败后重试时），后台 `profiles.list` 刷新不得覆盖表单选中的新 Profile 或清掉失败提示。

---

### Task 1: 运行时 `profile_create` op 与 fakeego/harness 测试替身

**Files:**
- Modify: `internal/ego/script.go`
- Modify: `internal/session/profiles.go`, `internal/session/session_test.go`
- Modify: `testdata/fakeego/main.go`, `testdata/fakeego/main_test.go`
- Modify: `testdata/egoruntime/harness.js`
- Test: `internal/tools/harness_real_test.go`, `internal/ego/adapter_test.go`

**Interfaces:**
- `script.go` 顶层 switch 新增 `case 'profile_create'`：取 `args.name`（trim，空则 `invalid_params`）；查找 `globalThis.createProfile`（兼容 `globalThis.ego.createProfile`），缺失抛 `code='profile_create_unsupported'`；调用后返回 `data={id,name}`，`id` 缺失/空返回 `upstream_protocol_error`。
- `session.ParseCreatedProfile(data json.RawMessage) (CreatedProfile, error)`，`type CreatedProfile struct { ID, Name string }`；接受 `{id,name}` 或 `{profile:{id,name}}`，trim 后 `ID` 必填，`Name` 空时回退 `ID`。
- fakeego `ok` 场景支持 `profile_create`：返回 `{id,name}`（`FAKEGO_PROFILE_CREATED_ID` 可覆盖 id），将 `{id,name}` 追加到 `FAKEGO_PROFILES_STATE` JSON 文件，`profiles` op 读取该文件合并；`FAKEGO_PROFILE_CREATE_UNSUPPORTED=1` 返回结构化错误 `profile_create_unsupported`；空 name 返回 `invalid_params`。
- harness.js 新增 `createProfile(name)`（`HARNESS_NO_CREATE_PROFILE=1` 时不注册）；生成 `id="profile-<n>"`、`name=name`、`isDefault=false` 并追加 `state.profiles`，记录 `rec('createProfile',{name})`。

- [ ] 写失败测试：`TestGeneratedScriptsAgainstSanitizedRuntimeSamples` 增加 `profile_create` 成功（返回 `{id,name}`、id 非 name、`profiles()` 含新 id、`createProfile` 调用参数正确）与 `HARNESS_NO_CREATE_PROFILE=1` 返回 `OpError{Code:"profile_create_unsupported"}`；`session_test.go` 增加 `ParseCreatedProfile` 形状/错误用例；fakeego 单测覆盖创建+持久化+不支持。
- [ ] 实现上述变更，运行 `go test ./internal/ego/... ./internal/session/... ./internal/tools/... ./testdata/fakeego/...` 通过（node 可用时）。

### Task 2: `profiles.create` IPC 与 Go 回归测试

**Files:**
- Modify: `internal/app/ipc.go`
- Modify: `internal/app/ipc_test.go`（stubEgo 支持 `profile_create`）
- Test: `internal/app/m1_followup_test.go`（或新增 `internal/app/profiles_create_test.go`）、`cmd/egomcp/main_test.go`

**Interfaces:**
- `DispatchIPC` 新增 `case "profiles.create": return a.ipcProfilesCreate(ctx, params)`。
- `ipcProfilesCreate`: 参数 `{ "name": string }`；空/缺失返回 `invalid_params`（不调用运行时）；`egoOps == nil` 返回 `upstream_unavailable`；调用 `RunOp(ctx,"profile_create",{"name":name},15s,nil)`；`profile_create_unsupported` 原样映射为同 code IPC 错误；其它错误经 `session.MapUpstreamError`；`HandedOff` 返回 `profile_unavailable`；解析 `session.ParseCreatedProfile` 后返回 `{"id": id, "name": name}`；协议错误返回 `upstream_protocol_error`。
- stubEgo 默认处理 `profile_create`：将名称加入 `profiles`（确保默认 `Default` 保留）并返回 `{id:name,name:name}`；handler 可覆盖。

- [ ] 写失败测试：成功创建（stub handler 返回不同 `id` 与 `name`，断言 IPC 结果保持 `{id,name}` 并可通过 `keys.create` 绑定该 ID）；空名称不调用运行时；运行时不可用；`profile_create_unsupported`；`HandedOff` -> `profile_unavailable`；fakeego 真实 sidecar IPC 测试（使用 `FAKEGO_PROFILES_STATE` 验证 `profiles.create` 后 `profiles.list` 含新 Profile，以及 `FAKEGO_PROFILE_CREATE_UNSUPPORTED=1` 错误码）。
- [ ] 实现 IPC 与测试替身，运行 `go test ./internal/app/... ./cmd/egomcp/...`。

### Task 3: 桌面端 Profile 模型（下拉、匹配、提交编排、弹窗与失败态）

**Files:**
- Modify: `desktop/src/model/keys.rs`, `desktop/src/model/mod.rs`
- Modify: `desktop/src/model/app.rs`
- Test: `desktop/src/model/keys.rs` tests、`desktop/src/model/app.rs` tests

**Interfaces:**
```rust
pub enum ProfileField { Create, Edit }
pub enum ProfileLoadState { Idle, Loading, Loaded, Failed(String) }
pub enum ProfileMatch { Empty, Resolved { id: String, display: String }, Ambiguous, NotFound }
pub struct ProfileOption { pub profile: ProfileInfo, pub duplicate_name: bool, pub display_label: String }
pub enum KeySubmitAction { CreateKey, UpdateKey { key_id: String } }
pub enum ProfileCreateDialogState { Confirm, Creating, Failed(String), Unsupported }
pub struct ProfileCreateDialog { pub field: ProfileField, pub input: String, pub action: KeySubmitAction, pub state: ProfileCreateDialogState }
pub struct ProfileDropdownState { pub field: ProfileField, pub active_index: Option<usize>, pub hint: Option<String> }
```
- `KeyWizard`/`KeyEditState` 新增 `pub profile_id: Option<String>`（`profile` 继续作为输入框文本）；`KeysState` 新增 `profile_load`、`profile_dropdown`、`profile_dialog`、`pending_submit`、`profile_created_flow`。
- `KeysState` 方法：`profile_text/profile_selected_id/profile_input_mut`、`match_profile(field)`、`sorted_profiles()`/`profile_options(field)`、`open_profile_dropdown(field) -> bool`、`close_profile_dropdown()`、`on_profile_text_changed(field)`、`select_profile(field,id)`、`handle_profile_dropdown_key(field,key) -> bool`、`cancel_profile_create() -> bool`、`start_profile_create() -> Option<RequestSpec>`、`profile_dialog_primary()`（由 AppModel 包装）、`retry_profiles_load` 等；文案常量：`PROFILE_AMBIGUOUS_HINT`、`PROFILE_UNSUPPORTED_TEXT`、`PROFILE_CREATED_KEY_FAILED_TEXT` 等。
- `RequestKind` 新增 `ProfileCreate { name: String }`（`name()` 返回 `"ProfileCreate"`，domain `keys_profiles`）；`AppModel::key_create_request`/`key_update_request` 绑定 Profile ID；新增 `submit_key_create()`、`submit_key_update()`、`start_profile_create()`、`profile_dialog_primary()`、`take_queued_requests()`、`focus_profile_field(field)`（或等价 `open` 逻辑）、`retry_profiles_load()`、`apply_text_key` 对 Profile 字段同步匹配。
- `profiles.create` 成功：解析 `{id,name}` 更新/插入 `profiles`、写回对应表单显示名+ID、关闭弹窗、记录待续提交、队列 `profiles.list` 背景刷新与 `keys.create`/`keys.update` 用户请求；后续 Key 响应失败且属于该流程时使用固定错误文案并保留 Profile；成功则清除标记。`profiles.create` 失败：`profile_create_unsupported`/`method_not_found` -> `Unsupported`，其它 -> `Failed(reason)`，不修改 Key。

- [ ] 写失败模型测试（先于实现）：排序/过滤/重名消歧/精确匹配；多名字重名模糊提示；空列表与空输入校验；加载中/失败等待后自动续提；不存在弹确认（不产生请求）；确认成功用返回 ID 队列 `profiles.list` + `keys.create`/`keys.update`；重复点击只发一次；失败态与重试；不支持态与刷新列表；Key 失败保留新 Profile 与固定提示；取消保留输入不提交；刷新列表不覆盖新选中项。
- [ ] 实现模型变更，运行 `cargo test --manifest-path desktop/Cargo.toml model::keys model::app`（先确认 Linux host 测试通过）。

### Task 4: GPUI Profile 下拉控件与新建确认弹窗

**Files:**
- Create: `desktop/src/views/profile_picker.rs`
- Modify: `desktop/src/views/mod.rs`, `desktop/src/views/keys.rs`, `desktop/src/app.rs`, `desktop/src/acceptance.rs`

**Interfaces:**
- `profile_picker::field(view, model, theme, field: ProfileField, label: &str, id: TextFieldId, cx) -> AnyElement`：复用 `text_field` 样式；标签、辅助文字「输入名称或 Profile ID」、聚焦打开下拉、点击外部/Esc 收起、方向键/Enter 选择、加载/失败（重试加载）/空列表/无匹配/重名两行与「默认」标记/模糊提示；选项与重试按钮通过 `record_control` 记录。
- `profile_picker::render_dialog(view, model, theme, cx) -> AnyElement`：按设计实现 Confirm / Creating / Failed / Unsupported 四态弹窗，按钮 ID `profile-dialog-cancel`/`profile-dialog-confirm`/`profile-dialog-retry`/`profile-dialog-close`/`profile-dialog-refresh`（按状态使用稳定 ID）。
- `AppView` 接线：`focus_field` 打开 Profile 下拉、切换/失焦关闭；`on_field_key` 处理弹窗 Esc 拦截与下拉导航；`create_key`/`save_key_edit` 调用模型提交；`flush_model_requests` 在响应后派发队列请求；`render` 在 `app-root` 末尾挂载 Profile 弹窗并处理全局 Esc；`keys.rs` 用 `profile_picker::field` 替换新建/修改文本框与旧 chip 列表。
- `acceptance.rs` `model_json` 暴露 `profile_load`、`profile_dropdown`（含 options/hint/active_index）、`profile_dialog`；`respond` 后派发模型队列请求；fixture/driver 保持兼容。

- [ ] 完成视图与接线；用 `cargo check --manifest-path desktop/Cargo.toml --target x86_64-apple-darwin --offline`（按仓库既有方式准备 `stitched_shaders.metal` 占位）验证 macOS 目标代码类型检查；运行 `cargo test --manifest-path desktop/Cargo.toml`。
- [ ] 更新/补充 `desktop/tests/real_sidecar_workspaces.rs`（可选）验证 `profiles.create` 经真实 sidecar + fakeego 成功创建并可用于 Key 绑定；保证现有测试不回归。

### Task 5: 集成验证与交付

**Files:**
- Verify: 全量 Go 测试、桌面端 Rust 测试、macOS 目标类型检查；必要时更新 `docs/desktop-management.md` 中 API Key 描述（若改动公开行为）。

- [ ] 运行 `go test ./...`。
- [ ] 运行 `cargo test --manifest-path desktop/Cargo.toml`（必要时 `--offline`）。
- [ ] 构建 fakeego/egomcp 跑通 `desktop/tests/real_sidecar_workspaces.rs` 或等价验证（若工具链可满足）。
- [ ] 检查 `git diff`，提交分支改动（不 tag、不发版），回报改动摘要、测试结果与可验收构建方式。