# PPY-44 GUI 交互修复 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 按 PPY-44 已确认的需求方案与 UI/UX 设计，实现通知消息中心、监听模式联动与外部接入 URL、活动历史实时刷新/筛选合并/方案 B 布局（窄窗口折叠方案 A）。

**Architecture:** Go sidecar 增加持久化 `external_url`、多选审计筛选、500 条上限与 `audit.updated` 事件；Rust 平台无关模型（`model/`、新增 `notifications.rs`）承载通知队列/持久化、模式联动、URL 预览与实时刷新逻辑并用单测覆盖；GPUI 视图（`views/`、`app.rs`，仅 macOS/Windows 编译）按设计重排设置页、历史页、概览、页头消息铃铛与抽屉。保持既有 IPC 字段与控件 ID 兼容。

**Tech Stack:** Go 1.26 (net/http, sqlite store), Rust 2024 (GPUI 0.3, serde_json), Cargo/Rust unit tests + `cargo check --target x86_64-apple-darwin` 交叉类型检查。

**Spec:** 本 issue 评论中「需求分析智能体」方案与「最强大脑-1」UI/UX 设计稿，以及 Athena 确认「方案 B（桌面端左右并列，窄窗口自动折叠为方案 A）」。

## Global Constraints

- 必须保持所有现有 Go/Rust 测试通过；macOS 目标代码需可用 `cargo check --manifest-path desktop/Cargo.toml --target x86_64-apple-darwin --offline` 验证（本机需在 `desktop/target/x86_64-apple-darwin/debug/build/gpui_platform_apple/*/out/stitched_shaders.metal` 放置占位空文件，仅本地生成物不提交）。
- 消息中心最近 100 条、永久保存（重启后保留）；成功/信息 Toast 4s、警告/错误 8s；最多同时 3 条 Toast。
- 活动历史列表最多显示最近 500 条，后端 `audit.query` 上限由 200 提升到 500；去除分页按钮与游标文案，但保留后端游标分页以兼容。
- 窄窗口阈值 760px：`>= 760px` 方案 B（请求记录左、会话/审批右，右侧 300px）；`< 760px` 方案 A（上下堆叠）。
- 请求记录列表是活动历史页唯一滚动容器；详情在列表行内展开。
- 不修改已确认的响应式设计本身；不新增 `url` crate 依赖（URL 解析用纯 Rust 辅助函数），不新增第三方 Rust/Go 依赖。
- 所有用户操作反馈走统一通知 API；页面顶部不再渲染常驻全局横幅，但保留 `last_action/last_error/clipboard_notice` 模型字段以兼容现有测试/验收驱动。

## Review Focus

- 旧版已持久化的 `reverse_proxy` 配置没有 `external_url`：启动时不得失败（`ValidateStored` 宽松），保存更新时必填 HTTPS。
- 监听为 `0.0.0.0` / `::` 且未填外部接入 URL 时不得伪造 `127.0.0.1` 作为可复制 URL；`copy_url` 应提示而不是复制错误地址。
- 后台 `audit.updated` 刷新不能覆盖用户尚未提交的筛选草稿、已选中的展开行与最近一次用户操作反馈。
- 模式切换后立即写入草稿的 `listen_host`、`dev_allow_plaintext_remote`、`allowed_hosts`、`allowed_origins`、`external_url` 必须与当前端口一致，并显示新旧值摘要。
- 通知持久化文件损坏/缺失时不得影响启动（回退为空历史）；旧通知带原时间戳重载后不应再以 Toast 弹出。

---

### Task 1: Go config `external_url` 与接入 URL 语义

**Files:**
- Modify: `internal/config/config.go`, `internal/config/config_test.go`
- Modify: `internal/app/app.go`, `internal/app/ipc.go`, `internal/app/ipc_test.go`, `internal/app/m1_followup_test.go`

**Interfaces:**
- `config.Settings` 新增 `ExternalURL string \`json:"external_url"\``（默认 `""`）。
- `func (s Settings) Validate(dataDir string) error`：`reverse_proxy` 必填 HTTPS `external_url`；非空 `external_url` 必须是 `http`/`https` 且含 host；错误码 `external_url_required` / `invalid_external_url`。
- `func (s Settings) ValidateStored(dataDir string) error`：同规则但允许旧版 `reverse_proxy` 缺少 `external_url`；`app.Open` 使用它。
- `func localServiceURL(s config.Settings) string`（`http://<JoinHostPort>/mcp`）与 `func accessURL(s config.Settings) string`：`external_url` 优先；`reverse_proxy` 未填返回空；`vpn`/`dev_plaintext` 通配监听且未填返回空；`loopback` 返回本机 URL。
- `App.LocalURL() string`；`settings.get`/`settings.update` 返回 `url`、`local_url`、`listen_addr`；`system.status` 返回 `url`、`local_url`、`listen_addr`、`network_mode`；事件载荷带 `url`、`local_url`。

- [ ] 在 `config_test.go` 补 `reverse_proxy_loopback` 使用 `ExternalURL`，新增 `reverse_proxy_missing_external_url`、`reverse_proxy_http_external_url`、`invalid_external_url` 用例及 `ValidateStored` 兼容用例。
- [ ] 实现 config 字段、校验与 `ValidateStored`，更新 `app.Open` 使用 `ValidateStored`。
- [ ] 用 `localServiceURL`/`accessURL` 替换 `advertisedURL` 调用点，更新 `settings.get`、`settings.update`、`ipcStatus` 与事件；新增 Go 测试断言 loopback / vpn+0.0.0.0 / reverse_proxy+external_url 三种 URL 输出与持久化。
- [ ] 运行 `go test ./internal/config/... ./internal/app/...`。

### Task 2: Go 多选审计筛选、500 上限与 `audit.updated`

**Files:**
- Modify: `internal/store/audit.go`, `internal/store/store_test.go`
- Modify: `internal/audit/recorder.go`, `internal/audit/audit_test.go`（或新增测试文件）
- Modify: `internal/app/app.go`, `internal/app/ipc_test.go`

**Interfaces:**
- `store.AuditFilter` 新增 `Statuses []string \`json:"statuses"\``、`Decisions []string \`json:"decisions"\``；`auditWhere` 优先使用 `IN (...)`，保留旧 `Status`/`Decision` 单值筛选。
- `QueryAudit` 上限 `limit > 500` 截断为 500。
- `audit.Recorder.SetOnTerminal(fn func(map[string]any))`；`FinalizeRequest` 成功及 `RecordEvent` 成功后回调 `map[string]any{"id","tool","mcp_method","result_status","decision","session_id","key_id"}`。
- `app.Open` 注册回调转发 `a.emitEvent("audit.updated", data)`。

- [ ] 在 `store_test.go` 补多选 `statuses`/`decisions` 查询与统计、210 条数据 `QueryAudit(Limit: 1000)` 返回 210（证明上限已从 200 提升）、`Limit: 10000` 不超过 500 的测试。
- [ ] 实现 store 变更；实现 recorder 回调并在 `app.Open` 接线；在 `internal/app/ipc_test.go` 新增 `TestAuditUpdatedEventEmittedOnFinalize`（`SetEmit` 捕获 `audit.updated` 与字段）。
- [ ] 运行 `go test ./internal/store/... ./internal/audit/... ./internal/app/...`。

### Task 3: 桌面通知中心模型与持久化

**Files:**
- Create: `desktop/src/notifications.rs`
- Modify: `desktop/src/lib.rs`, `desktop/src/model/app.rs`, `desktop/src/model/mod.rs`

**Interfaces:**
```rust
pub enum NotificationLevel { Success, Info, Warning, Error }
pub struct NotificationItem { pub id: u64, pub level: NotificationLevel, pub source: String, pub body: String, pub created_at_ms: i64, pub read: bool, pub dismissed: bool, pub sticky: bool }
pub struct NotificationCenter { pub items: Vec<NotificationItem>, pub next_id: u64, #[serde(skip)] pub revision: u64 }
impl NotificationCenter {
  pub fn push(&mut self, level: NotificationLevel, source: &str, body: &str, now_ms: i64) -> u64;
  pub fn push_sticky(&mut self, level: NotificationLevel, source: &str, body: &str, now_ms: i64) -> u64;
  pub fn toasts(&self, now_ms: i64) -> Vec<&NotificationItem>;
  pub fn unread_count(&self) -> usize;
  pub fn dismiss(&mut self, id: u64);
  pub fn mark_all_read(&mut self);
  pub fn clear(&mut self);
  pub fn resolve_sticky(&mut self, source: &str);
  pub fn filtered(&self, level: Option<NotificationLevel>) -> Vec<&NotificationItem>;
  pub fn load(path: &Path) -> Self;
  pub fn save(&self, path: &Path) -> std::io::Result<()>;
}
pub const NOTIFICATIONS_FILE: &str = "desktop-notifications.json";
pub const MAX_NOTIFICATIONS: usize = 100;
pub const MAX_TOASTS: usize = 3;
pub fn default_path() -> PathBuf;
```
- `AppModel` 新增 `pub notifications: NotificationCenter`；`now_unix_ms()`；`succeed(kind, msg)`/`fail(kind, msg)` 推送成功/错误通知（source 按工作区：概览 / API Key / 监听与设置 / 活动历史 / 会话与审批）；`record_local_failure` 推送错误；`copy_connection_url` 成功推送信息、空 URL 推送警告（不写入剪贴板）；`note_sidecar_restarting` 推送 sticky 信息，`apply_status_poll` 恢复时 `resolve_sticky("服务")`、停止时推送错误；`push_event` 接受 `audit.updated` 时推送「实时请求」通知（按状态映射级别）。

- [ ] 新建 `notifications.rs` 并写单测：4s/8s TTL、最多 3 条 Toast、100 条保留、sticky 不过期与 resolve、未读/全部已读/清空、级别过滤、保存/加载往返与损坏文件回退、旧通知重载不成为 Toast。
- [ ] 在 `lib.rs` 导出模块；`AppModel` 接入通知并新增单测：用户成功/失败通知、后台响应不通知、`audit.updated` 通知、空 URL 复制警告。
- [ ] 运行 `cargo test --manifest-path desktop/Cargo.toml notifications model::app`。

### Task 4: 监听模式联动、URL 预览/预校验与 `external_url` 表单

**Files:**
- Modify: `desktop/src/model/settings.rs`, `desktop/src/model/app.rs`（`TextFieldId::SettingsExternalUrl`、`copy_connection_url` 等）
- Modify: `desktop/src/model/fixture.rs`, `desktop/src/acceptance.rs`（model_json 新字段）

**Interfaces:**
- `Settings`/`SettingsForm` 新增 `external_url`；`SettingsState` 新增 `local_url: String`、`mode_changes: Vec<FieldChange>`、`apply_network_mode(&mut self, mode: &str) -> bool`、`apply_url_suggestions(&mut self) -> bool`、`url_preview(&self) -> UrlPreview`、`validation_error(&self) -> Option<String>`、`effective_url(&self) -> String`（不再伪造 127.0.0.1）。
- 辅助：`is_loopback_host`、`is_wildcard_host`、`host_suggestion_from_url`、`origin_suggestion_from_url`、`validate_external_url`、`generated_access_url`、`format_host_port`、`network_mode_summary(mode) -> NetworkModeSummary`。
- `SettingsForm::pre_validate(&self) -> Result<(), String>`；`to_patch` 调用它并写入 `external_url`。
- 模式切换写入：loopback→`127.0.0.1` + 关闭 dev + 清空 external_url + 预置本机同端口 hosts/origins；reverse_proxy→`127.0.0.1` + 关闭 dev + 保留 external_url + 用其 host/origin 作为白名单；vpn/dev_plaintext→默认可达 IP `0.0.0.0`（保留已有非回环 IP）、清空 external_url、dev 模式开启 `dev_allow_plaintext_remote`、白名单按地址生成（通配为空）。

- [ ] 在 `model/settings.rs` 补单测：四模式切换后的字段值与变更摘要、端口变化带入白名单、通配监听/未填反向代理预览为空、URL host/origin 建议、预校验错误码、`apply_get_result`/`apply_update_result` 解析 `local_url` 与空 URL。
- [ ] 实现上述模型变更；更新 `fixture.rs` drafts（`audit_status`/`audit_decision` 仍兼容，新增 `settings_external_url`）、`acceptance.rs` model_json（filter 用 `statuses`/`decisions`、form 加 `external_url`、settings 加 `local_url`/`mode_changes`、notifications 摘要）。
- [ ] 运行 `cargo test --manifest-path desktop/Cargo.toml model::settings model::app`。

### Task 5: 审计模型多选筛选、实时刷新与高亮

**Files:**
- Modify: `desktop/src/model/audit.rs`, `desktop/src/model/app.rs`

**Interfaces:**
- `AuditFilter`/`AuditFilterForm` 改为 `statuses: Vec<String>`、`decisions: Vec<String>`；`insert_params` 发送 `statuses`/`decisions` 数组；`AuditFilterForm::{toggle_status,toggle_decision,clear,status_label,decision_label}`；`AuditState.page_size` 默认 500；新增 `new_ids: Vec<String>`、`new_ids_at_ms: i64`、`last_refreshed_ms: i64`、`fresh_ids(now_ms) -> Vec<String>` 与 `PageApplyMode::Refresh`。
- `RequestKind::AuditRefresh`（name `AuditRefresh`，域 `audit_page`）；`AppModel::audit_refresh_request(&self) -> RequestSpec` 使用已应用 `audit.filter`（不是编辑中的 `filter_form`）和当前 `page_size`，origin Background。
- `background_specs_for_event` 对 `audit.updated` 追加 `audit_refresh_request` + background `audit.stats` + overview 刷新；`overview_poll_requests` 每第 8 次 poll（约 12s）追加低频兜底 audit 刷新与统计。
- `apply_inner` 为 `AuditQuery`/`AuditRefresh` 设置 `last_refreshed_ms` 与 `new_ids_at_ms`；`begin_query` 清空 `new_ids`。

- [ ] 更新 `model/audit.rs` 旧单测为 `statuses`/`decisions`，新增切换选择、清除、标签、排序稳定、Refresh 模式计算新增 id 且保留选中行、背景刷新不覆盖已应用筛选的测试。
- [ ] 更新 `model/app.rs` 事件/刷新测试（`test_background_specs_for_events_and_remote_close_sync` 增加 `audit.updated` 断言）并运行 `cargo test --manifest-path desktop/Cargo.toml model::audit model::app`。

### Task 6: 设置页重排、概览信息增强、消息 Toast 与抽屉、页头铃铛

**Files:**
- Modify: `desktop/src/views/settings.rs`
- Modify: `desktop/src/views/overview.rs`
- Create: `desktop/src/views/notifications.rs`
- Modify: `desktop/src/views/mod.rs`, `desktop/src/views/shell.rs`, `desktop/src/app.rs`

**Interfaces:**
- 设置页单一「监听模式与接入配置」面板：4 个模式卡片（`net-mode-{mode}` ID 保留）、约束摘要、链路预览行、本机服务地址/实际接入 URL（`settings-copy-url` 保留；空显示「未设置可复制的外部接入 URL」）、监听 IP 输入框 + 快捷芯片、端口、外部接入 URL 输入框、dev 开关、`allowed_hosts`/`allowed_origins`、「应用 URL 建议到白名单」按钮、预校验结果、模式字段变更摘要；保留数据策略卡与当前配置汇总。
- 概览最近活动行展示时间、工具/方法、会话标题、Key 名、状态、耗时与错误摘要两行布局；空 URL 显示 `未设置可复制的外部接入 URL`。
- 页头新增 `notifications-bell`（未读徽标）与抽屉切换；`app.rs` 移除全局横幅，根节点叠加 Toast（右上，最多 3 条，关闭按钮 `toast-dismiss-{id}`）与右侧消息中心抽屉（`notifications-close`、`notifications-mark-all-read`、`notifications-clear`、级别筛选 chips），渲染时按 revision 变化持久化通知；`start()` 中加载持久化通知。
- 新增 AppView 方法：`toggle_notifications_drawer`、`set_notification_filter`、`dismiss_notification`、`mark_all_notifications_read`、`clear_notifications`、`set_listen_host`、`apply_url_suggestions`、`toggle_audit_status/decision`、`toggle_audit_status/decision_menu`、`audit_clear_filters`、`history_refresh`、`load_persisted_notifications`。

- [ ] 实现 `views/notifications.rs` 与 shell/app 接入；更新 `views/settings.rs`、`views/overview.rs`。
- [ ] `cargo check --manifest-path desktop/Cargo.toml --target x86_64-apple-darwin --offline` 通过。

### Task 7: 活动历史方案 B/A 布局、合并工具栏与行内详情

**Files:**
- Modify: `desktop/src/views/history.rs`, `desktop/src/views/sessions.rs`, `desktop/src/views/mod.rs`, `desktop/src/app.rs`
- Modify: `desktop/src/acceptance.rs`, `desktop/testdata/ui_fixture*.json`（如需）

**Interfaces:**
- `render_workspace(..., window_width: f32)`；`window_width >= 760.0` 采用方案 B（左请求记录 `flex_1`、右会话/审批 `w(300)`），`< 760.0` 采用方案 A（上下堆叠，列表 `min_h(220)`、会话区 `min_h(142)`）。
- 活动历史列表模式外层 `overflow_hidden`，请求记录列表 `overflow_y_scroll` + `min_h(220)` 且使用独立 `ScrollHandle`（`AppView::audit_scroll`）；会话/审批面板不滚动；详情在行内展开。
- 工具栏一行：工具名/Key ID/会话 ID 输入 + 状态下拉（`audit-status-dropdown`，选项 `audit-status-option-{value}`）+ 决策下拉（`audit-decision-dropdown`）+ 查询 `audit-query` + 清除 `audit-clear` + 匹配数；移除分页按钮/游标文案/「筛选与分页」标题；顶部显示实时状态、最近更新时间与刷新入口（页头 `sessions-refresh` 保持并改为刷新历史+会话）。
- `sessions::render(..., dense: bool)` 支持右侧 300px 紧凑布局与方案 A 底部全宽布局，保留现有控件 ID 与授权流程。
- 请求行首行展示时间、工具、请求 ID、状态、耗时；次行展示 Key、会话、远端地址、协议/传输、错误码；`audit_select` 支持再次点击收起。

- [ ] 重写 `views/history.rs`、调整 `views/sessions.rs`、`views/mod.rs`、`app.rs` 渲染与动作（删除全局横幅，历史列表模式不走 `workspace-scroll`）。
- [ ] 同步 `acceptance.rs` 引用与 fixture 序列化；`cargo check --target x86_64-apple-darwin --offline` 通过、`cargo test --offline` 通过。
- [ ] 更新 `docs/desktop-management.md` / `docs/remote-access.md` 简要说明新行为（external_url、通知中心、500 条与布局）。

### Task 8: 全量验证与 PR

- [ ] `CGO_ENABLED=0 go test ./...` 通过。
- [ ] 构建 `bin/egomcp`、`bin/fakeego` 后运行 `cargo test --manifest-path desktop/Cargo.toml --offline`（含真实 sidecar 集成测试，并补充 `audit.updated` 实时刷新断言）。
- [ ] `cargo check --manifest-path desktop/Cargo.toml --target x86_64-apple-darwin --offline` 通过。
- [ ] 提交、推送分支并创建 PR；在本 issue 评论汇报。