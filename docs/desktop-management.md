# GPUI 桌面管理端（Task 16–17）

本文件是 M2 桌面管理端的构建命令、实现说明与 Intel Mac 界面验收清单（G2）。
基线：`dd4dd8d`（G1 验收通过），实现提交见本文件末尾“提交记录”。

## 1. 构建命令

```bash
# Go sidecar / 测试页 / fakeego（仓库根目录）
CGO_ENABLED=0 go build -trimpath -o bin/egomcp ./cmd/egomcp
CGO_ENABLED=0 go build -trimpath -o bin/testpage ./cmd/testpage
CGO_ENABLED=0 go build -trimpath -o bin/fakeego ./testdata/fakeego

# Rust 单元测试（任意主机）+ 真实 Go sidecar 多工作区集成测试
cargo test --manifest-path desktop/Cargo.toml
# 说明：tests/real_sidecar_workspaces.rs 需要 bin/egomcp 与 bin/fakeego；
# verify-s1.sh 会先构建它们。环境无 curl 时该用例会显式打印 SKIP 行。

# 交叉类型检查（Linux 上可验证 macOS GPUI 视图代码）
cargo check --manifest-path desktop/Cargo.toml --target x86_64-apple-darwin

# macOS 原生构建（Intel Mac）
cargo build --manifest-path desktop/Cargo.toml
```

启动（测试夹具；真机复测时把 `EGOMCP_EGO_BROWSER_PATH` 指向本机 `ego-browser`）：

```bash
EGOMCP_BIN="$PWD/bin/egomcp" \
EGOMCP_EGO_BROWSER_PATH="$PWD/bin/fakeego" \
./desktop/target/debug/ego-lite-mcp-desktop
```

可选环境变量：`EGOMCP_DATA_DIR=<dir>`（同时用于单实例锁 `desktop.lock` 与 sidecar 数据目录）、
`EGOMCP_DESKTOP_LOCK=<path>`（覆盖桌面端单实例锁文件路径）。

## 2. 代码结构

| 模块 | 内容 |
| --- | --- |
| `desktop/src/instance.rs` | PID 锁文件单实例保护（存活 PID 拒绝第二实例；死 PID/损坏锁自动回收；退出清理） |
| `desktop/src/sidecar.rs` / `sidecar_slot.rs` | NDJSON IPC 客户端、进程生命周期、可替换 `SidecarSlot`（重启失败保留旧实例） |
| `desktop/src/model/{app,keys,settings,frp,audit,sessions}.rs` | 平台无关状态模型：五个工作区（含内网穿透）、请求构造（与真实 Go IPC 参数一致）、结果解析、错误展示、审批倒计时、frp 表单/外部地址校验与一次性 Token |
| `desktop/src/views/{overview,keys,settings,frp,history,sessions,approval,profile_picker}.rs` | GPUI 五个工作区（内网穿透含服务/客户端/配置 tab 与确认框）、审批确认框与共享 Profile 选择/新建确认弹窗 |
| `desktop/src/app.rs` | 窗口/托盘、单实例锁、状态轮询、事件转发（按 seq 去重排序）、操作请求派发与“执行结果”横幅、sidecar 崩溃提示与“重新启动服务” |
| `desktop/src/brand.rs` | 确认后的 Remote Window 应用图标内嵌 PNG（侧栏 32px、托盘 32px）与解码辅助；`packaging/icons/` 存 `.icns`/`.ico` 与说明，`design/app-icon*.svg` 为源文件 |
| `desktop/tests/real_sidecar_workspaces.rs` | 启动真实 `bin/egomcp`，用界面同一套模型请求/应用函数跑完主要工作区 |

### 五个工作区与真实 IPC 方法

1. **概览**：`system.status`、`system.doctor`、`system.pause`；显示版本/pid/活跃子进程/ego-browser 路径、Doctor 版本与问题、接入 URL（复制到剪贴板）、全局暂停/恢复、最近事件（按 seq 严格递增、重复丢弃）。
2. **API Key**：`profiles.list`、`profiles.create`、`keys.list`、`keys.create`、`keys.update`、`keys.rotate`、`keys.revoke`；Profile 为可输入下拉（聚焦展示已有 Profile，默认置顶、名称排序、重名附带 ID 消歧、按名称/ID 过滤，提交始终使用 Profile ID）；输入不存在的 Profile 时先确认「新建 Profile」，调用 `profiles.create`（运行时 `createProfile(name)`）成功后刷新列表并自动继续 Key 创建/保存，失败可重试；旧运行时（< 0.6.4.22）无 `createProfile` 时提示升级或手动创建后刷新；新 Profile 创建成功而后续 Key 保存失败时保留 Profile。四项高级开关默认全关、每项带风险说明；任一高级开关开启后必须勾选 `advanced_ack` 才能提交（本地+服务端双重限制）；创建/轮换的 secret 仅显示一次，复制或关闭即从模型清除；支持禁用/启用、轮换、撤销、权限编辑（Profile/域名/高级能力）。
3. **监听与数据**：`settings.get`、`settings.update`；监听地址/端口、四种 `network_mode` 风险提示（精确文案与等级）、dev 明文确认、保留期、截图策略（session_cache/persistent/none）、上传根目录、下载根目录、大小上限、Host/Origin 白名单；显示实际 URL 与保存结果；校验/绑定错误在界面以红色错误框展示并保留旧配置。
4. **内网穿透**：`frp.get`、`frp.refresh`、`frp.save_draft`、`frp.discard_draft`、`frp.generate_token`、`frp.apply`、`frp.start`、`frp.stop`、`frp.restart`、`frp.restore_and_start`；状态卡（状态/版本/运行计数/启动时间/错误/stale）、接入服务/客户端/服务端配置三个 tab、草稿与已生效配置、多 frpc 对外接入地址增删启停与字段级校验、Token 一次性显示、停止/重启/应用/恢复确认框；详见 `docs/frp-server.md` 与下方 PPY-49 清单。
5. **活动历史与会话**：`audit.query`（工具/Key/会话/状态/决策筛选与游标分页）、`audit.stats`、`screenshots.get`、`sessions.list`、`sessions.get`、`audit.session`、`sessions.cancel`、`sessions.close`、`sessions.recover`、`approvals.list`、`approvals.decide`；统计卡片、请求行（脱敏参数/结果摘要）、截图预览、会话详情与审计、`waiting_user` 高亮、显式授权确认框与倒计时（任何事件都不会自动批准/拒绝；过期不可提交）。

## 3. G2 界面验收清单（Intel Mac）

### A. 壳与进程生命周期（Task 16）

- [ ] **单实例锁**：启动实例 A 后，用相同 `EGOMCP_*` 环境再启动实例 B：B 打印 `another EgoLite MCP desktop instance is already running (pid …)` 并退出，不产生第二个 sidecar；A 的 `pgrep -P <GUI>` 仍只有 1 个 sidecar。
- [ ] **关窗驻留/托盘**：点击窗口关闭按钮：窗口消失，GUI 与 sidecar 存活；轮询可继续；托盘“显示窗口”重新打开同一实时状态（非初始占位）；托盘“退出”后 GUI 退出码 0，无 `egomcp`/`fakeego`/GUI 残留。
- [ ] **sidecar 崩溃提示与重新启动服务**：从 shell `kill <sidecar pid>`；窗口显示 `sidecar: 已停止（…）` 并在页头/概览出现“重新启动服务”；点击后出现新 sidecar pid，状态恢复“sidecar: 运行中”，事件区重新出现 `#1 service.started`，五个工作区自动重新加载；旧事件日志已按新流重置。
- [ ] **强杀 GUI**：`kill -9 <GUI pid>` 后 sidecar 在 2s 内退出（stdin EOF），无残留；下一次启动能回收死 PID 锁文件。
- [ ] **粘贴/复制**：概览“复制 URL”与 key secret “复制并清除显示”写入系统剪贴板。

### B. 概览

- [ ] 显示 `sidecar: 运行中`、版本 `0.1.0-internal.2`、pid、活跃子进程数、ego-browser 路径；点击“刷新状态”出现“执行结果：已刷新状态：…”绿色横幅。
- [ ] “运行 Doctor”显示运行/磁盘/指南版本与兼容结论；不兼容或警告时出现红色问题框列出检查项。
- [ ] “接入 URL”显示 `http://127.0.0.1:<port>/mcp`（或当前设置 URL），“复制 URL”提示已复制。
- [ ] “全局暂停”后状态显示已暂停且再次调用 MCP 被拒绝；点击“恢复服务”恢复；均有执行结果提示。
- [ ] 最近事件按 `#seq event` 展示，重复事件不会重复出现/乱序。

### C. API Key

- [ ] 列表显示名称、id、profile、状态（启用/已禁用/已撤销）、scopes、高级能力摘要、允许域名、更新时间；点击 Key 行高亮并显示权限编辑区。
- [ ] “新建 Key”：名称/profile/允许域名可输入（点击输入框聚焦后键盘输入/退格）；五个高级开关默认全部关闭；每个开关旁显示风险说明；打开任一开关后出现“我已阅读并确认…”勾选框，未勾选点“创建 Key”显示 `advanced_ack_required` 错误且不创建；勾选后创建成功。
- [ ] 创建成功后黄色面板显示一次性 secret 与提示“仅显示一次”；“复制并清除显示”后 secret 面板消失、剪贴板含 token，刷新列表不再出现该 secret。
- [ ] 对选中 Key 执行“禁用 Key”→“启用 Key”：列表状态随之变化；执行“轮换 secret”：出现新的一次性 secret；“撤销 Key”：状态变为已撤销（后续可新建另一 Key 验证，勿撤销测试用主 Key 前先完成 MCP 场景）。
- [ ] 权限编辑：开启原未启用的高级开关时，未勾选风险确认点“保存权限”显示 `advanced_ack_required`；勾选后保存成功并更新列表摘要；关闭高级开关无需 ack。

### D. 监听与数据

- [ ] “重新加载”显示当前配置与“实际接入 URL”；“复制 URL”可用。
- [ ] 四种网络模式按钮切换时风险面板精确变化：
  - `loopback`：提示/低风险：仅本机回环；
  - `vpn`：注意/中风险：VPN/内网明文；
  - `reverse_proxy`：注意/中风险：HTTPS 反向代理；
  - `dev_plaintext`：高风险/局域网明文开发模式，并出现 `dev_allow_plaintext_remote` 确认勾选。
- [ ] 修改保留天数（如 45）、截图策略（如 persistent）、上传/下载根目录后“保存并应用”：绿色执行结果包含新 URL/监听地址，当前已生效配置更新。
- [ ] 输入非法端口（非数字/0）点保存：本地校验错误显示，配置不变。
- [ ] 占用某端口后把监听端口改为该占用端口并保存：显示 `listen_failed` 红色错误，旧配置/旧监听继续生效；改回原端口再次保存成功。
- [ ] 截图策略与文件根目录保存后，后续 MCP 调用的行为随之变化（可结合 `scripts/e2e_m1.py` 或手工会话验证）。

### E. 活动历史与会话

- [ ] 进入活动历史页后自动加载并静默刷新请求记录、统计、会话与审批；统计卡片显示总数、错误/拒绝数、平均耗时与按状态/工具分布，与 `audit.stats` 一致；页头不再提供「刷新」、记录区不再提供「刷新统计」。
- [ ] 活动历史标题行不显示常驻「实时」标签；首次取数前显示「加载中…」，成功刷新后显示「最近更新 HH:MM:SS · 最近 500 条」，失败时保留最近更新时间与失败提示；亮/暗主题一致。
- [ ] 在工具名/Key ID/会话 ID 输入框筛选并选择状态/决策筛选后“查询”：行列表只包含匹配记录，显示总数与“有下一页”；“下一页”/“上一页”使用游标翻页且记录变化正确；后台自动刷新沿用已应用筛选，并保留筛选草稿、展开项与会话选择。
- [ ] 点击记录行：详情显示脱敏 `params_redacted` 与白名单 `result_summary`（不得出现页面正文/求值结果/提取文本/错误消息原文）；`fill` 值、`page_evaluate` 表达式、上传路径等均为脱敏形式。
- [ ] 含 `screenshot_id` 的记录点“加载截图预览”显示真实截图图像及 `id/mime/size`，页面自动刷新时已打开的预览不被重置；原图仍可用时历史记录可直接加载，原图已不存在（`screenshot_not_found`）时在该记录内显示「截图原图已不存在…」提示并保留该行其他操作，不再弹出全局通知或页面横幅；若该记录原有预览仍打开，失败响应会清除该截图的旧预览且不影响另一张已打开截图。
- [ ] “刷新会话与授权”显示会话列表；`waiting_user` 会话以橙色背景/边框高亮；点击会话 ID 加载详情与脱敏审计记录；“取消在途调用”“关闭会话”“恢复会话”显示对应执行结果。
- [ ] 通过真实 MCP 触发 `handoff` 后 `resume_request`：待处理授权请求出现；“打开授权确认框”显示模态样式确认框、会话/审批/理由/过期时间与每秒 1.5s 刷新的剩余倒计时；“授权恢复”/“拒绝恢复”必须显式点击才发送 `approvals.decide`；观察事件流确认不会自动批准或拒绝。
- [ ] 授权恢复成功后对话框消失，显示“已授权恢复…”执行结果，会话变为 `active` 且 `fresh_read_required=true`；拒绝时审批为 `rejected` 且会话保持等待。过期后确认框显示“已过期”，无法提交。

## 4. 测试与验证记录

- Rust 单元测试 39 项（含 `test_event_seq_idempotent_and_ordered`、`test_secret_visible_once_then_cleared`、`test_audit_filter_pagination_matches_sidecar`、`test_stats_aggregation`、`test_network_mode_risk_warnings`、`test_approval_requires_explicit_decide`、`test_advanced_switches_default_off_and_ack_required`、`test_connection_url_copy`，以及 `instance`/`sidecar_slot` 单实例锁与重启测试）。
- 真实 Go sidecar 集成测试：`four_workspaces_drive_real_go_sidecar` 启动 `bin/egomcp` + `bin/fakeego`，通过界面同一套模型请求执行器验证概览/Key/监听与数据/活动历史与会话（含 MCP 会话、handoff/resume 显式审批、截图预览、审计游标分页与统计）。
- `./scripts/verify-s1.sh`（Linux）通过；`cargo check --target x86_64-apple-darwin` 通过（GPUI 管理端视图/壳）。
- Windows 交叉检查（2026-12-19 更新）：使用 Ubuntu 24.04 `llvm-18` 提供的真实 LLVM 18.1.3 `llvm-rc` 在干净 `CARGO_TARGET_DIR` 下执行 `cargo check --target x86_64-pc-windows-msvc`（含 `--tests`）已通过，`gpui.lib` 为真实 1460B `MSVC .res`（含 manifest）；此前“缺 `llvm-rc` 失败”的限制已解除。Windows 原生链接构建与实机运行仍由 Task 21 在 Windows 11 完成（见 `docs/acceptance/windows-11.md`）。
- `scripts/e2e_m1.py` 步骤计数覆盖问题已修复（CDP 分支变量改名，fakeego 输出 `ALL PASS (12 steps)`）。

## 5. 提交记录

- `0a1d867` `fix(e2e): keep outer step counter when inspecting CDP steps`
- `c0d49ea` `feat(desktop): single-instance lock, restartable sidecar slot and tray shell`
- `e64e5ac` `feat(desktop): management state models, approval flow and real sidecar tests`
- 视图/壳整合提交（本文件所在提交）：`feat(desktop): management views and approval flow`

## 6. G2 复测整改（Intel Mac 验收后）

针对 `ff89336` G2 独立验收报告的问题 1–3：

- **统一用户操作反馈与乱序/迟到响应保护**：
  - `RequestSpec` 增加 `origin`（User/Background）和由 `AppModel::issue_request` 分配的单调整数 `seq`；所有用户点击动作产生的请求为 User，事件/轮询/初始加载/附属刷新为 Background。
  - `AppModel` 维护 `last_feedback_seq` 与按状态域的 `domain_seq`：Background 结果只静默更新状态（应用后恢复全局与各工作区的 `last_action/last_error/last_result/error`，不覆盖最近一次用户操作反馈）；User 结果仅在 `seq >= last_feedback_seq` 时更新反馈，迟到的旧 User 响应既不能覆盖新反馈，也不能让对应状态域回退；状态域过期但反馈仍为最新时通过 `derive_feedback` 保留操作结果文案（如恢复/关闭/审批/保存结果）。
  - Key 创建/轮换的一次性 secret 即使在 Background `keys.list` 刷新先到达、User 响应迟到时也会保留并仅显示一次。
  - 概览“刷新状态”发 status(User)+doctor(Background)，反馈保持 `已刷新状态：…`；“运行 Doctor”为 User；暂停/恢复为 User，`service.updated` 触发的 status/settings 后台刷新不覆盖 `服务已全局暂停…/服务已恢复运行`；设置保存为 User，`settings.updated`/`service.updated` 触发的后台 `settings.get` 不覆盖 `已保存并生效：{url}（监听 {addr}）`。
  - 会话恢复/关闭/取消与审批授权/拒绝为 User；事件触发的 `sessions.list/approvals.list/session detail/audit` 后台刷新不再覆盖 `已恢复会话…/已关闭会话…/已取消会话…/已授权恢复…/已拒绝恢复…`。本地校验失败（`record_local_failure`）同样推进反馈序号，防止旧响应覆盖本地错误。
  - 概览状态轮询保留 `overview.last_result/error`，不会清除用户反馈。
- **远程 MCP 关闭会话自动同步**：
  - Go 侧 `session.Manager` 增加统一 `OnEvent` 回调并接入 IPC 事件输出；`session_create`、`handoff`、外部接管检测、`resume_request`（`approval.created`）、`approvals.decide`、`recover`、key 撤销以及 MCP `session_close`（`Lease.Close`）均发出 `session.updated`/`approval.*` 事件。
  - 关闭/撤销会话时取消该会话的待处理审批（状态 `canceled` 并发出 `approval.updated`），避免已关闭会话保留可操作审批。
  - 桌面 `AppModel::background_specs_for_event` 将事件映射为后台刷新：`session.updated` → sessions.list + approvals.list，且当事件属于当前选中会话时追加 sessions.get + audit.session；`approval.*` → approvals.list + sessions.list（选中会话时追加详情/审计）；`keys.updated` → keys.list；`settings.updated`/`service.updated` → status + settings.get。`AppView` 事件转发直接使用该映射，因此远程 MCP 关闭后列表、详情、待审批与已打开确认框自动同步且不覆盖最近用户反馈。
- **新增回归**：
  - Rust 模型单测 `test_feedback_survives_background_refresh_and_late_responses`（恢复/关闭/授权反馈不被后台刷新覆盖；新 User 响应先到、旧 User 成功/错误迟到回退被拒；本地校验失败后旧响应被拒；概览刷新/暂停/设置保存反馈保留；后台错误不覆盖用户反馈）、`test_background_specs_for_events_and_remote_close_sync`（事件→后台刷新映射及远程关闭同步列表/详情/审批/对话框）、`test_one_time_secret_survives_late_response_after_background_keys_refresh`。
  - Go `TestLifecycleEventsEmittedAndPendingApprovalCanceledOnClose`：覆盖 MCP 与 IPC 两类关闭、审批取消、授权/拒绝事件。
  - 真实 Go sidecar 集成测试 `four_workspaces_drive_real_go_sidecar` 新增真实 MCP→桌面联动段：MCP `session_create`/`handoff`/`resume_request`/`session_close` 产生的事件经 `background_specs_for_event` + 真实 IPC 刷新后，自动同步会话列表、选中详情、待审批（关闭后清空且审批 `canceled`）与打开的审批确认框，同时断言最近的用户操作反馈（`已加载会话详情`/`已授权恢复…`/`已关闭会话…`）保持显示。


## 7. G2 定向修复：等待授权判定（会话终态优先）

针对 Intel Mac 复测中 `closed` / `revoked` 会话仍显示等待授权高亮与说明的问题：

- **统一判定**：`SessionRecord::is_waiting_user()` 先检查终态（`closed` / `revoked`），终态直接返回 `false`；非终态才按 `state == waiting_user` 或 `ownership == agentDelegatedToUser` 判定。
- **列表与详情共用展示辅助**：新增 `waiting_indicator()`（列表行高亮标签）与 `waiting_detail_notice()`（详情说明框文案），`views/sessions.rs` 列表行与详情均改用这两个方法；`closed` / `revoked` 即使仍保留旧 `ownership=agentDelegatedToUser`，高亮（橙色背景/边框）、“等待用户授权（高亮）”标签和详情说明框均清除。
- **保留真实控制权记录**：Go 关闭（MCP `Lease.Close` / IPC `CloseSession`）与撤销 Key（`RevokeKeySessions`）保持原 `ownership` 字段不变（如 `agentDelegatedToUser`）；桌面 `SessionRecord.ownership` 原样展示在列表/详情元数据中，仅不参与终态会话的等待授权展示判定。
- **测试**：
  - Rust `test_terminal_states_override_stale_ownership_for_waiting_display`：覆盖 `closed`/`revoked` + `agentDelegatedToUser` 清除 indicator/notice、保留 ownership；`waiting_user`（含不同 ownership）仍显示高亮与说明；`waiting_user_sessions()` 列表过滤一致；详情路径同样生效。
  - Go `TestLifecycleEventsEmittedAndPendingApprovalCanceledOnClose` 增补断言：MCP 关闭、IPC 关闭与 Key 撤销后 `ownership` 保持 `agentDelegatedToUser`，同时发出 `state=closed/revoked` 事件并取消待审批。
  - 真实 sidecar 集成测试远程 MCP `session_close` 段断言：列表与详情 `state=closed` 且 `ownership=agentDelegatedToUser` 保留、`is_waiting_user()==false`、列表高亮与详情说明清除、`waiting_user_sessions()` 为空。


## 界面改版（方案 1 + 亮暗主题）

桌面端已按定稿方案 1 改版：208px 侧栏 + 66px 页头 + 概览/API Key 与接入端/监听与权限/内网穿透/活动历史与会话五工作区、会话详情子页、620px 居中授权模态框；支持“跟随系统 / 浅色 / 深色”三态并持久化到 `desktop-ui.json`（默认跟随系统）。语义主题令牌、对比度门槛、外观观察者、审批框事件处理（主题切换保留草稿/焦点/倒计时；远程关闭会话或撤销 Key 取消审批时自动关框并清除等待提示）与验收工具见 `docs/desktop-theme.md` 与 `docs/acceptance/desktop-theme.md`。


## 应用图标与品牌标识（2026-12-20）

- **最终图标**：用户确认的方案 2「Remote Window / 远程之窗」调整版——全窗口蓝色浏览器卡片（顶部红绿灯/地址栏）、白色 Ego-Lite 官方三镜片路径、窗口内部右下角远程圆环。源文件：`design/app-icon.svg`（1024 透明留白，macOS）与 `design/app-icon-fullbleed.svg`（裁切 76..948，Windows/侧栏/托盘）。
- **APP 图标**：
  - macOS：`packaging/icons/EgoLiteMCP.icns` + `Info.plist` `CFBundleIconFile=EgoLiteMCP`；`scripts/build-macos.sh` / `scripts/package-internal.sh` 复制到 `Contents/Resources/EgoLiteMCP.icns`；`smoke-sidecar.sh` / `verify-platform.sh` 静态校验 plist 键与 `icns` 魔数，缺失或非法即失败。
  - Windows：`packaging/icons/EgoLiteMCP.ico` 由 `desktop/build.rs` 生成 `.rc` 资源并经 `embed-resource` 链接进 `EgoLiteMCP.exe`（`cargo:rustc-link-arg-bins`），在 Windows 构建与 Linux `llvm-rc` 交叉检查中均验证生成 `MSVC .res`。
- **主界面左上角图标**：`desktop/src/views/shell.rs` 品牌位改为 `gpui::img(brand::sidebar_icon_image())` 32×32 全彩内嵌 PNG（`desktop/assets/app-icon-128.png`，2x 清晰），替换原渐变大写 `E`；不依赖 GPUI AssetSource，离屏验收驱动同样渲染。亮/暗主题下均显示同一图标。
- **托盘图标**：`desktop/src/app.rs::build_tray_icon` 改为 `brand::tray_icon_rgba()` 解码 `desktop/assets/tray-icon-32.png` 后交给 `tray_icon::Icon::from_rgba`，替换原手绘蓝底白 `E` 圆标。
- **验证**：`cargo test`（新增 `brand::tests` 校验内嵌 PNG 尺寸与 `.icns`/`.ico` 格式/来源）、`scripts/test-package-scripts.sh`（新增缺图标静态失败回归）、`cargo check --target x86_64-pc-windows-msvc`（真实 `llvm-rc` 编译图标资源）；资产清单与生成说明见 `packaging/icons/README.md`。真机 Dock/资源管理器/托盘视觉与新版侧栏截图仍按 Task 21 真机验收清单复核。

## PPY-44 GUI 交互修复（通知中心 / 监听联动 / 实时历史 / 布局）

对应需求 PPY-44，按已确认的需求方案与 UI/UX 设计实现：

- **统一通知与消息中心**：用户操作反馈、复制 URL、Key 操作、监听失败、sidecar 生命周期与实时请求完成统一进入 `AppModel.notifications`（`desktop/src/notifications.rs`）。成功/信息 Toast 4s、警告/错误 8s，进行中任务为 sticky 直至完成/失败；临时 Toast 采用旧的右上角浮动样式（340px 宽，距顶 74px、距右 18px，最多 3 条纵向堆叠，逐条关闭），悬浮覆盖工作区而不占用页面布局空间；共享页头 `notifications-bell` 复用现有 26×26 图标按钮样式（铃铛图标，未读时显示数量角标；悬停提示与无障碍名称均为「消息中心」），点击打开右侧消息中心抽屉，保留最近 100 条并永久保存到 `desktop-notifications.json`（与 `desktop-ui.json` 同目录，支持按级别过滤、全部标记已读、清空历史；损坏/缺失文件回退为空历史）。页面顶部不再渲染常驻全局横幅。
- **监听模式与接入配置**：设置页合并为单一「监听模式与接入配置」面板。四种模式以卡片 + 约束摘要呈现；选中模式立即改写草稿中的监听 IP、`dev_allow_plaintext_remote`、`external_url`、`allowed_hosts`、`allowed_origins`，并展示字段新旧值摘要。面板提供本机服务地址/实际接入 URL、外部接入 URL 输入、Host/Origin 建议写入、前端预校验与配置链路预览（保存时 sidecar 仍做最终校验）。通配监听（`0.0.0.0` / `::`）未填外部接入 URL 或 `reverse_proxy` 未填 `external_url` 时显示「未设置可复制的外部接入 URL」，不再伪造 `127.0.0.1`。
- **接入 URL 与监听模式联动**：sidecar 持久化 `settings.external_url`（`reverse_proxy` 更新必填 HTTPS，启动时兼容旧版缺失字段）；`settings.get` / `settings.update` / `system.status` 同时返回客户端接入 `url` 与 sidecar 本机绑定 `local_url`。
- **最近活动与请求记录实时刷新**：`audit.updated` 在审计记录进入终态（HTTP 请求完成或本地 IPC 审计事件写入）时发出；桌面端收到事件后后台刷新已应用筛选的请求列表、统计与概览最近活动（不覆盖筛选草稿、选中行或最近用户反馈）。停留页面时每 4 次状态轮询（约 6s）静默刷新当前页：概览指标、内网穿透 `frp.get`、活动历史请求记录/统计/会话/审批；切换到其他页后停止对应页轮询，事件与轮询共享后台请求路径并按请求类型合并去重。新增记录短暂高亮。概览最近活动展示时间、工具/方法、会话标题、Key 名、状态、耗时与错误摘要；请求记录行展示时间、工具、请求 ID、状态、耗时、Key、会话、远端地址、协议/传输与错误码，详情在列表行内展开。
- **筛选工具栏合并与 500 条上限**：去掉「筛选与分页」标题、上一页/下一页与游标文案；工具名、Key ID、会话 ID、状态多选下拉、决策多选下拉、查询、清除与匹配总数合并为一个工具栏。桌面端单次查询最近 500 条，sidecar `audit.query` 上限同步提升到 500；后端游标分页保留兼容。
- **活动历史固定视口布局**：活动历史页不再整页滚动，仅请求记录列表内部滚动（独立 ScrollHandle）；会话/审批使用紧凑行，不设独立滚动容器，全部会话与审批控件保持在窗口内可达。桌面端（窗口宽度 ≥ 760px）默认方案 B：请求记录在左、会话/审批在右；侧栏在宽屏为 300px，在 760–900px 窄桌面临时收窄至 210px 左右以保证左列请求记录可读。窄窗口（< 760px）自动折叠为方案 A：请求记录在上、会话/审批在下（最小高度 142px）。窗口最小宽度调整为 720px，使方案 A 折叠可实际触发；720×720 时请求记录列表保留可滚动空间且会话/审批全部可见。活动历史页进入时自动加载，停留时定时静默刷新，页头「刷新」与记录区「刷新」「刷新统计」按钮均已移除；后台刷新使用已应用筛选，不提交未查询草稿，并保留展开项与会话选择。内网穿透页同样在进入时读取状态、停留时定时静默刷新服务与客户端，移除了页头「刷新状态」「服务端配置」，通过页面内「服务端配置」标签进入配置，刷新期间保留正在编辑的草稿。后台刷新成功不弹通知；连续失败 2 次在对应页面显示状态提示并在成功后清除。


## PPY-44 验收修复（D-01..D-04 / T-01..T-03）

- **D-01**：会话/审批面板重排为宽度受约束的紧凑布局（`w_full + min_w(0) + truncate`，无独立滚动），修复右侧面板横向溢出裁剪；`audit-list` 通过非滚动 wrapper 记录真实 bounds。
- **D-02**：历史页在 720–1000px 宽度下无横向裁剪：统计行改为 4 个可收缩卡片 + 独立状态分布行，工具栏/行内容自动换行，侧栏宽度在 760–900px 自适应收窄（≥桌面宽度恢复 300px）；<760px 方案 A 下 720×720 仍保证请求列表可滚动且会话/审批全部在窗口内。概览页同步支持窄窗折行/堆叠。
- **D-03**：消息中心遮罩层增加 GPUI `.occlude()`，打开时阻止点击穿透到底层控件；Toast 恢复为根层右上角绝对定位浮动（不占 `content_area` 文档流空间），仅卡片自身处理关闭按钮点击，不影响底层工作区滚动与布局。
- **D-04**：配置链路预览空 URL 使用「待配置」占位（`SettingsForm::chain_preview_text()`），复制按钮空态文案不再拼入链路。
- **T-01**：`acceptance` 驱动宽度下限由 800 调整为 600；`ui-theme-acceptance.py` 新增 PPY-44 功能用例（通知 TTL/持久化/抽屉阻断、模式联动/external_url、多选筛选/500、`audit.updated` 后台刷新）与 720/759/760/900/1000 响应式布局用例。
- **T-02**：`audit-list`、审计下拉/查询/清除/选项、模式卡片、抽屉按钮/chips、toast 关闭、设置建议按钮/快捷地址/勾选框、审批按钮、会话选择等控件均记录 bounds。
- **T-03**：Go 测试 `freeAddr` 改为 `0.0.0.0:0` 探测端口并对 wildcard 绑定做重试，降低并行测试端口竞争。

## PPY-44 回归复测修复（R-01 / R-02 / N-01）

- **R-01/R-03**：概览页在窗口宽度 <925px 时指标卡改为 2×2 布局；`≥925px` 保持单行 4 卡（900–924px 临界宽度也使用 2×2，避免第 4 张卡辅助文案被截断）。卡片内数值与辅助文案受 `min_w(0) + truncate` 约束，文案不再溢出卡片边框，720/760/800px 下全部卡片位于窗口内。`run_overview_responsive_layouts` 补充 720/720×720/760/800/899/900/924/925 × normal/stress 的验收断言（卡片、数值、辅助文案均在卡片/窗口内，窄窗 2×2、宽窗单行）。
- **R-02**：活动历史请求记录行时间戳恢复自然宽度 + `whitespace_nowrap`（单行不折行）；工具名列宽自适应（1280 宽屏最大 220px、窄窗 160px，长工具名如 `resume_request` 在桌面端完整显示）。
- **N-01**：审批模态框 `approval-reject`、`approval-cancel`（及 `approval-close-expired`）均注册 `control_bounds`，补充验收断言。

## 概览「服务已就绪」卡片图标操作（2026-12-20）

- 概览页 Hero 卡片的 4 个操作改为 26×26 小型纯图标按钮（`views::icon_button`），均带 GPUI `.tooltip(...)` 悬停提示与 `.role(Button).aria_label(...)` 无障碍标签：
  - **复制**（`ov-copy-url`，图标 `❐`）：紧邻 MCP 接入地址右侧 inline 显示，tooltip/aria-label 为「复制接入地址」，点击/剪贴板/空 URL 告警逻辑不变。
  - **刷新状态**（`ov-refresh`，`↻`，tooltip「刷新状态」）、**运行 Doctor 诊断**（`ov-doctor`，`✚`，tooltip「运行 Doctor 诊断」）、**暂停/恢复服务**（`ov-pause`，运行中 `‖`「暂停服务」，暂停后 `▶`「恢复服务」；sidecar 停止时显示 `ov-restart` `⟳`「重新启动服务」）作为紧凑操作组固定在卡片右上角。
- 状态摘要、风险提示与 URL 显示逻辑保持不变；窄窗口下操作组不溢出且 4 个按钮均在窗口内可点击。
- 验收：验收驱动 `theme.icon_hints` 暴露图标按钮的 tooltip/aria-label 元数据，`control_bounds` 记录 `overview-url` 及 4 个按钮；`scripts/ui-theme-acceptance.py` 新增 `run_overview_icon_actions`（1280/720/760/800 宽度，检查尺寸、位置 inline/右上角、点击行为与暂停/恢复提示切换）。

## 消息中心抽屉与设置页布局优化（2026-12-20）

- **消息中心抽屉**：
  - 「全部标记已读」（`☑`）与「清空历史」（`⌫`）改为 26×26 小型纯图标按钮，与关闭按钮（`×`）一起位于抽屉标题栏右侧（关闭按钮最右），保留 tooltip / aria-label 与原有点击行为，移除原第二行操作栏。
  - 状态筛选「全部（中性灰 `≡`）/ 成功（绿 `✓`）/ 信息（蓝 `ⓘ`）/ 警告（琥珀 `⚠`）/ 错误（红 `✕`）」在文字前显示对应颜色图标，选中态使用对应强调色；整行右对齐（`justify_end + flex_wrap`，换行时仍右对齐）。
- **设置页「监听模式与接入配置」**：
  - 4 个监听模式卡片统一固定高度（116px、统一内边距、说明最多 2 行 `line_clamp`），宽屏 `≥1100px` 4 列单行、`<1100px` 2×2 折行；同一行等高、底边对齐，选中边框不撑高卡片，文字不贴底/不溢出。
  - 新增统一 `settings_field`（标签 + 8px 间距 + 全宽输入框，记录 `field-*` bounds）。监听地址 / 监听端口 / 快捷监听地址同一行按比例分配列宽（快捷 chips 两端对齐铺满列宽）；外部接入 URL 独占整行；`allowed_hosts` 与 `allowed_origins` 并排等宽（`≥900px`）并在窄窗（`<900px`）自动折为等宽整行；数据策略区同步使用统一字段间距并记录布局。
  - 验收脚本新增 `run_settings_layout`（1280/1100/900/760/720 × normal/stress，含 720×720），断言模式卡片等高与 4×1/2×2、字段行对齐、外部 URL 整行、白名单等宽/折行、所有字段可滚动可达。

## 活动历史筛选工具栏优化（2026-12-20）

用户确认采用「桌面端方案 A + 窄窗口方案 B」的筛选工具栏布局：

- **方案 A（窗口宽度 `≥1120px`，桌面默认单行紧凑筛选栏）**：
  - 标签折叠为控件内前缀/占位符：`全部工具`、`输入 Key ID`、`输入会话 ID`，状态/决策下拉分别显示 `全部状态` / `全部决策`，有选择时显示 `状态 · N` / `决策 · N`（选中态使用强调色边框与浅底）。
  - 五个筛选控件保持单行 32px 高度；筛选区与操作区使用 1px 竖分隔线分组，右侧固定「查询 / 清除 / 匹配数」；匹配数超过 500 显示 `500+ 条`，下方保留「最多 500 条」提示。
  - 状态/决策多选下拉内提供逐项复选框及「全选 / 清空」，选项变化实时更新草稿。
- **方案 B（窗口宽度 `<1120px`，摘要栏 + 悬浮筛选面板）**：
  - 摘要栏固定保留「筛选」开关、已选条件摘要（无筛选显示「全部记录」；否则显示 `工具 · …`、`Key · …`、`会话 · …`、`状态 · N`、`决策 · N`，窄窗自动折行）、分隔线及「查询 / 清除 / 匹配数」。
  - 点击「筛选」在工具栏下方以根级悬浮层（`.occlude()`）展开筛选面板，不会压缩固定视口的请求记录列表与会话/审批区；`≥760px` 为两列网格（工具/Key、会话/状态、决策），`<760px` 自动折为单列，字段带完整标签。
  - 面板内状态/决策多选包含「全选 / 清空」与逐项复选框；查询或清除后自动收起面板，Esc/再次点击「筛选」关闭并同步收起下拉。
- **统一行为**：查询应用当前筛选草稿并刷新列表/统计；实时事件只更新已应用筛选结果，不改写草稿；清除恢复全部默认值并立即刷新未筛选列表/统计。`acceptance.rs` 暴露 `audit.labels` 与 `audit_filter_panel_open` / 菜单状态，并在每帧重新收集 `control_bounds`（关闭后的面板/下拉不再残留旧 bounds）。
- **验收**：`scripts/ui-theme-acceptance.py` 新增 `run_audit_filter_toolbar`（1280 方案 A 单行/分隔线/排序/500+ 上限；720×720 方案 B 摘要、悬浮面板不压缩列表、单列、全选/清空、查询摘要与清除刷新；新增 `1280x800-scheme-a-filter-toolbar.png`、`720x720-scheme-b-filter-panel.png`、`720x720-scheme-b-summary-active.png` 截图）并扩展 `run_responsive_layouts` 覆盖 720–1120px（含 1119/1120 临界宽度、760 两列/单列切换与 720×720 悬浮面板可达性）。

## PPY-44 复测收尾修复（R-04 / R-05 / R-06 / R-07）

- **R-04（Esc 关闭浮层）**：`AppView::handle_escape()` 在原有 Profile 弹窗/下拉之后覆盖筛选浮层：按 Esc 同步关闭方案 A 状态/决策多选下拉，以及方案 B 筛选面板与其内部已展开的下拉（关闭面板后不残留展开的下拉状态与旧 `control_bounds`）；再次点击筛选、查询、清除行为保持不变。`run_audit_filter_toolbar` 新增方案 A 下拉与方案 B 面板/面板+下拉的 Esc 断言。
- **R-05（概览复制按钮 inline）**：`overview-url` 外层不再使用 `flex_1` 撑满整行，文本容器按内容宽度显示并在空间不足时截断；复制图标紧邻 URL 文本后（间距 6px），长 URL 压力夹具下同样截断并保持按钮在窗口内可达。`run_overview_icon_actions` 将间距断言收紧至 `<=8.5px` 并新增 `1280x800-copy-inline.png` 截图与压力夹具（1280/720）断言。
- **R-06（白名单 900px 断点）**：设置页 `allowed_hosts` / `allowed_origins` 改为严格按窗口宽度断点：`≥900px` 并排等宽（`flex_1`），`<900px` 折为等宽整行（`flex_col` 全宽）。`run_settings_layout` 新增 899/820px 用例与 `whitelist_wrap_threshold_900` 断言。
- **R-07（设置页说明文字换行）**：顶部「监听模式与接入配置」说明文字改为 `flex_1 + min_w(0) + w_full` 约束宽度，720px 下在卡片内折为两行，不再溢出右边框；验收驱动记录 `settings-config-panel` / `settings-config-description` bounds，`run_settings_layout` 新增 `config_description_inside_panel`、窄窗换行断言与 `720x800-settings-config-wrapped.png` 截图。

## 请求记录行与会话详情页重构（2026-12-20）

按已确认设计稿重构活动历史请求记录行与会话详情页：

- **请求记录行**：
  - 折叠态固定两行（内容高 64px，含边框 66px）：第一行状态圆点 + 状态文字（成功/失败/拒绝/超时/中断/进行中）+ 工具名 + 右侧耗时与展开箭头；第二行时间 · 请求 ID · Key · 会话 · 协议标签（`HTTP` / `SSE` / `WebSocket`）+ 远端地址（超长省略并带悬浮完整提示）。
  - 点击整行选中并展开内联详情（浅主题色背景 + 左侧 3px 强调线 + 向上箭头，同一时间仅展开一条）；详情含请求 ID/远端地址/Key/会话/时间耗时/方法决策/协议传输/Profile/状态键值信息，以及输入参数、输出摘要、错误摘要（>64 字默认折叠为摘要，可「展开全文/收起」），保留截图预览按钮与图片。
  - 行支持键盘焦点：Enter/Space 展开/收起，Esc 收起（全局 Esc 在筛选浮层关闭后同样收起详情）；`aria-expanded` 表达状态；展开仅改变列表项高度，列表容器滚动责任不变。验收记录 `audit-row-card-*`/`audit-row-status-*`/`audit-row-duration-*`/`audit-row-proto-*`/`audit-row-stripe-*`/`audit-detail-*`/`audit-detail-toggle-*` bounds。
- **会话详情页**：
  - 固定视口：页面外层不再滚动（`scroll.max_y = 0`），仅左侧内容区使用独立 `session-detail-scroll` 滚动，右侧上下文栏在 `≥1000px` 为 300px、`760–999px` 为 240px 固定可见；宽度 `<760px` 时右侧收起为 34px 上下文摘要，会话信息与页面预览通过遮挡覆盖层打开，关闭后保留左侧滚动位置。
  - 头部压缩为 56px：轻量「‹ 活动历史」返回导航、标题、状态胶囊、会话短 ID、刷新图标与右侧更新时间；移除 100px 摘要条与「已加载会话详情」提示条（模型仍保留加载结果用于通知/兼容断言）。
  - 独立 44px 会话操作栏：取消在途调用（警示色描边；无在途调用或已关闭时禁用，关闭态标签/提示显示无在途调用/已结束）、关闭会话（中性描边，仅运行中显示）、恢复会话（主按钮，仅已关闭显示）；关闭/恢复保留二次确认对话框，取消不发送 IPC；待处理授权倒计时与「审核授权」入口保持在操作栏左侧。
  - 44px 四等宽标签栏 + 2px 活动下划线（活动时间线 / 工具调用 / 页面与快照 / 审计详情），工具调用与页面与快照带数量徽标；切换标签不发 IPC。
  - 左栏活动卡片包含状态色时间线圆点、工具名、状态胶囊、决策、时间/耗时、请求 ID/Key/会话/远端/协议信息与参数/结果摘要；右栏「会话信息」展示会话 ID/状态/Key/来源/快照/创建与最近活动时间，「页面预览」提供快照加载、占位预览、页面 URL、复制与在默认浏览器打开。
  - 确认/信息/预览浮层与背景均使用 `.occlude()`，明暗主题全部沿用现有语义 token。
- **验收**：`scripts/ui-theme-acceptance.py` 新增 `run_row_and_detail_redesign`（请求记录行折叠/选中/唯一展开/长文本折叠/键盘/滚动责任/截图；会话详情 1280/1100/720 的固定视口、头部/操作栏/标签栏尺寸、四等宽标签与徽标、左右独立滚动、窄窗摘要与覆盖层、关闭/恢复二次确认与关闭后按钮切换，以及 `1280x800-record-row-selected.png`、`720x720-record-row-collapsed.png`、`1280x800-session-detail-redesigned-{light,dark}.png`、`720x720-session-detail-narrow.png`、`720x720-session-preview-overlay.png` 截图）；`acceptance.rs` 布局 JSON 新增 `detail_scroll`，主题 JSON 暴露 `session_confirm`/`session_overlay`/`audit_detail_expanded`；既有历史详情导航/主题切换/响应式/压力断言同步更新为固定视口与 `detail_scroll`。

### 请求记录行与会话详情页复测修复（R-08 / R-09 / R-10 / R-11）

- **R-08**：会话详情操作栏在 760–999px 将左侧「浏览器任务 · Key」改为 `flex_1 + min_w(0) + truncate` 可收缩标题（窄屏隐藏），取消/关闭/恢复及授权按钮保持 `flex_none` 完整可见；实测 760/800/900/999/1000（普通与长 Key 压力夹具）及 760px 关闭态恢复按钮均在操作栏与窗口内可点击。
- **R-11**：时间线卡片头部拆为工具名优先行（`flex_1 + min_w(72)` 截断，保证工具名可见）与状态/耗时分列，时间/决策移至第二行可换行；截图按钮移入内容列不再挤压工具名；760/800px 工具名完整可见。
- **R-09**：请求记录展开详情的只读内容区域阻止点击冒泡（根节点 `stop_propagation`），点击键值区/参数摘要文本不再误收起当前行。
- **R-10**：详情「展开全文/收起」包在 `flex_row` 记录容器内恢复内容宽度（实测 44px，不再整宽拉伸）；键值区改为 `min_w(150) + flex_wrap` 响应式列数（1280 为 4 列、720 为 2 列），键值文本全部带悬浮完整值 tooltip，Key/会话摘要含完整 Key ID 与会话 ID。
- **文档/验收**：`docs/desktop-management.md` 右侧栏宽度口径修正为 `≥1000px` 300px、`760–999px` 240px；`run_row_and_detail_redesign` 增加会话详情 760/800/900/999/1000（普通与压力夹具）宽度矩阵、操作栏按钮 x 轴 bounds 与点击可达断言、760px 关闭态恢复按钮断言、工具名可见性、键值响应式列数/tooltip 与只读内容点击不折叠断言，并新增 760/800px 截图。


## PPY-49 内网穿透（2026-12-21）

- **侧栏与页头**：新增「内网穿透」工作区（位于「监听与权限」与「活动历史与会话」之间）；进入页面时后台读取 `frp.get`，停留时定时静默刷新，`frp.updated` 事件触发后台 `frp.get` 刷新并与在途轮询合并去重，不覆盖最近用户操作反馈；页头不提供手动刷新/配置按钮，通过页面内「服务端配置」标签进入配置，刷新期间保留草稿、标签与焦点。
- **状态与监控**：状态 `未启用/启动中/运行中/已停止/启动失败`；展示 frps 版本、本次启动时间、在线客户端/已注册服务/已下线代理（本次运行）计数、draft 同步状态、表单未保存提示、最近错误与快照 stale 提示；首次启用显示引导卡；启动失败提供「恢复上次可用配置并启动」。
- **接入服务 tab**：列为 服务名/协议/访问入口/所属客户端/客户端连接/代理状态；访问入口明确标注「业务可达性：未检测」；空态区分 frps 未启动与运行中无服务；下方为已脱敏最近运行记录。
- **客户端 tab**：列为 客户端/连接状态/来源地址/上线·断开/已注册全部/关联服务；显示本次运行连接过的客户端（含已断开），frps 重启后清空。
- **服务端配置 tab**：frps 本地监听地址/端口、代理监听地址、允许端口范围、HTTP/HTTPS 入口、仅 TLS 客户端、Token 一次性面板（复制/关闭均清除界面显示）、多条 frpc 对外接入地址（启用/名称/主机/端口，可添加/移除）、保存草稿/还原草稿/校验并应用（未运行时可选应用后启动）、字段级错误内联、失败回滚恢复。停止/重启/应用/恢复均弹出确认模态框。
- **Token 安全**：接入 Token 与 MCP API Key 独立；`frp.generate_token` 仅在当次响应返回明文（迟到响应也不落盘）；状态/事件/日志/活动历史仅见脱敏占位；MCP `frp_access_info` 仅对具备 `frp_credentials` 高级能力的 Key 返回明文，默认 Key 得到 `null` 与 `<restricted>` TOML。
- **测试**：`desktop/src/model/frp.rs` 单测覆盖状态解析/标签/表单与外部地址字段级校验/Token 一次性；`desktop/src/model/app.rs` 覆盖 frp 请求构造、字段错误、后台刷新、一次性 Token 与 `frp.credentials` Key 校验；`desktop/src/model/keys.rs` 覆盖第五项高级能力默认关闭与 ack 要求；真实 Go sidecar 集成测试 `four_workspaces_drive_real_go_sidecar` 新增「PASS workspace.tunnel」段（`frp.get` → `frp.save_draft` → `frp.generate_token` 一次性/脱敏 → 本地与服务端字段级端口冲突 → `frp.apply` 并启动 → `frp.stop`），同时验证 IPC 错误 `field` 保留。

### 手动验收清单（内网穿透）

- [ ] 首次进入显示「未启用」与首次启用引导；侧栏顺序为 概览/API Key 与接入端/监听与权限/内网穿透/活动历史与会话。
- [ ] 服务端配置 tab：生成 Token 后一次性面板显示 `egofrp_…`；复制或关闭后面板消失，仅显示脱敏状态；重新进入/刷新页面不再出现明文。
- [ ] 填写本机监听地址（如 `127.0.0.1`）、端口、允许端口范围，添加两条启用的外部接入地址（不同 host/port），点击「校验并应用」并确认；状态变为「运行中」。
- [ ] 分别输入通配监听地址、非法端口、越界端口范围、空主机的外部地址、与监听冲突的外部地址：错误定位到对应字段且不改变已生效配置；保存草稿不重启运行中的 frps。
- [ ] 使用 MCP 客户端分别以默认 Key 与开启 `frp_credentials` 的 Key 调用 `frp_access_info`：默认 Key 返回全部生效地址与端口/TLS/认证方式但 token 为 `null`、TOML 为 `<restricted>`；授权 Key 返回明文 token 与每个地址可直接使用的 `config_toml`；撤销 `frp_credentials` 后下一次调用立即不再返回明文。
- [ ] 用返回的 `config_toml` 启动 frpc 连接并注册一个 TCP 代理：接入服务 tab 显示服务名/协议/访问入口（标注业务可达性未检测）/所属客户端/客户端连接/代理状态；客户端 tab 显示连接状态与上线时间，frps 重启后离线记录清空。
- [ ] 停止/重启/应用时出现确认框，取消不发送请求；确认后状态与结果提示正确。
- [ ] 活动历史中 `frp_access_info` 记录的参数/结果摘要与错误文本均不含 `egofrp_` 明文；桌面日志/事件/状态响应中同样不含明文。
### PPY-49 验收修复（F-01 / F-02 / O-01，2026-12-21）

- **F-01（客户端归属）**：`internal/frp/manager.go::clientCacheKey` 对未配置 `clientID` 的 frpc（frps 以 `runID` 作为有效 `ClientID`）改用 `runID` 缓存身份，不再回退到主机名；同一主机多个未配置 `clientID` 的 frpc 不再互相覆盖，断开其中一个后保留该客户端及其离线代理的归属（「所属客户端」显示名称、「客户端连接」显示已断开），其他客户端保持在线。新增真实内嵌 frps/frpc 回归 `TestEmbeddedFrpsSameHostClientsWithoutClientID`。
- **F-02（浮动通知）**：全局临时通知恢复为旧版右上角浮动样式：`desktop/src/views/notifications.rs` 的 Toast 栈挂在根层绝对定位（top 74px / right 18px / width 340px，纵向堆叠最多 3 条，逐条关闭），不占用 `content_area` 布局空间；共享页头铃铛按钮、未读角标与消息中心抽屉保持不变。`fixture.rs` 支持可选 `frp`/`notifications` 种子，新增 `frp-token-panel`、`frp-error-banner`、`frp-metric-*` 与 `history-stat-avg` 布局记录；`scripts/ui-theme-acceptance.py::run_notification_layout_regression` 在 720×800 与 1280×800 下验证浮动几何、不挤压页面滚动、工作区滚动时位置固定、铃铛/未读角标/消息中心（打开、标记已读、关闭、筛选、逐条关闭与历史保留）交互，以及窄窗下工作区内容仍可阅读。
- **页面自动刷新与手动刷新入口移除**：进入内网穿透页读取 `frp.get`，进入活动历史页读取请求记录/统计/会话/审批；停留时每 4 次状态轮询（约 6s）静默刷新当前页，离开页面立即停止该页轮询；后台请求与事件刷新共享同一路径并按请求类型合并在途重复请求。后台刷新成功不产生通知，连续失败 2 次以页面状态提示（`frp-auto-refresh-hint` / `history-auto-refresh-hint`）呈现，成功后清除。移除页头「刷新状态」「服务端配置」「刷新」及记录区「刷新」「刷新统计」按钮；内网穿透通过页面内「服务端配置」标签配置，刷新保留草稿/标签/焦点；历史刷新使用已应用筛选并保留展开项与会话选择。
- **截图历史预览修复**：`screenshots.get` 失败（含 `screenshot_not_found`）只在对应记录内显示内联提示（`audit-screenshot-error`），不再弹出全局通知或 `audit.error` 页面横幅；原图仍存在的历史记录可正常加载并显示预览，自动刷新不会重置已打开预览（`audit-screenshot-preview` 仅在当前展开行匹配预览 id 时渲染）。若原图被删除后重新加载同一截图，失败响应清除该截图的旧预览（`AuditState.screenshot` 仅在与错误 id 匹配时清除），活动历史与会话详情共用的预览状态同步回退到占位卡片且不影响另一张已打开截图；迟到的旧失败响应不会清除较新的预览。真实 Go sidecar 集成测试验证持久化原图读取、刷新后预览保持、删除原图后 `screenshot_not_found` 仅内联显示且清除旧预览、无通知/横幅。
- **O-01（错误去重）**：FRP 请求失败的展示文案去掉内部 IPC 错误码前缀（`frp_apply_failed:` 等），保留字段定位（`frp.error_field` 内联错误）和底层原因；`FrpState::display_error()` 将操作错误与 `frps 最近错误` 合并为单条横幅（已有相同原因时不重复追加，存在额外原因时以「；最近错误：…」补充）。相关 Rust 单测：`test_frp_error_hides_internal_code_and_keeps_field_and_reason`、`test_display_error_merges_duplicate_state_error`。
- **运行中应用端口冲突定位（补充）**：`startWithLocked` 在启动前校验监听端口占用并保留出错字段，`applyLocked` 运行中应用失败分支将 `field` 透传到 `frp_apply_failed` 错误；接入监听端口被占用时返回 `field: "listen_port"`，桌面端在「接入监听端口」字段下内联显示原因，旧生效配置保留供「恢复上次可用配置并启动」。回归：`TestRestoreAndStartAfterFailedApply`（字段、旧配置恢复、`last_error` 可折叠）与 `desktop/tests/real_sidecar_workspaces.rs` 运行中占用端口失败→字段定位/单条通知/错误去重→`frp.restore_and_start` 恢复全链路。
- **页头消息中心铃铛图标**：共享页头 `notifications-bell` 改为复用现有 `icon_button` 的 26×26 铃铛图标按钮，未读时显示数量角标（超过 99 显示 `99+`），悬停提示与无障碍名称保持「消息中心」，点击仍打开消息中心抽屉。`scripts/ui-theme-acceptance.py::run_notifications_bell_icon` 在 1280/800/720 宽度验证无未读/有未读状态、点击开关抽屉、标记已读后角标消失，以及 720 宽下切换各工作区时按钮保持 26×26 且不与页头拖拽区重叠（截图 `bell-720x800-unread.png`）。
- **验证**：`go test ./...` 全通过；`cargo test`（138 单测 + 外观/真实 sidecar 集成 `real_sidecar_workspaces` 通过，含截图可用/缺失/刷新保持、删除原图重载清旧预览及活动历史/会话详情共享状态回归）；`cargo check --all-targets` 与 `--features acceptance --all-targets`；`ui-theme-acceptance.py` 全量 1957/1958 通过（1 项为未传 `--egomcp/--ego-browser` 的真实 sidecar 主题切换用例按预期跳过；`run_auto_refresh_and_screenshot` 共 123 项检查，覆盖隧穿/历史自动刷新、按钮移除、离页停轮询、失败页面提示、截图预览可用/缺失/刷新保持、已打开预览原图删除后重载清预览、晚到失败响应保留另一张预览及会话详情共享预览状态，导出 `screenshot-history-available.png`、`screenshot-history-missing.png`、`screenshot-history-reload-deleted.png` 与 `screenshot-session-detail-missing.png` 截图）。

## PPY-53 监听地址下拉、外部 URL 布局与图标按钮（2026-12-21）

- **监听地址下拉**：移除「快捷监听地址」chips，改为「监听地址（IP）」下拉选择（`settings-host-select`），选项依次为预置 `127.0.0.1`、`0.0.0.0`、`::` 与「自定义」；预置项只可选择，自定义项原位显示可编辑 IP 输入框与 26×26 下拉图标按钮（复用 `views::icon_button`，tooltip / `aria_label` 为「选择监听地址」）。
  - 加载配置或保存成功时，返回 IP 去空白后按前三个预置精确匹配，否则自动进入自定义并显示可编辑的实际 IP（如 `::1`、`192.168.1.8`）；保存预置成功后旧自定义草稿清空（不跨次保存保留）。
  - 首次切到自定义时以当前预置作为初始草稿并全选（`host_select_all`：下一次输入替换整段、退格清空整段）；之后 `自定义 → 预置 → 自定义` 保留上次自定义草稿（含空或未完成输入），切换地址不改动端口、外部接入 URL、两份白名单、网络模式或明文确认。
  - 输入与预置相同的文本仍保持自定义，直到保存成功按返回值回填；预览、校验与保存补丁只取当前激活选项，隐藏的无效草稿不阻塞预置；空/非法 IP 或不兼容模式展示校验错误并阻止保存；保存或绑定错误保留输入草稿与上一份已生效配置。
  - 网络模式切换沿用原有联动（IP / 明文确认 / 外部 URL / 白名单）并按重写后的实际 IP 同步下拉模式；Esc 与点击浮层外部关闭下拉。
- **布局**：监听行在 `>=900px` 分为左右两半：左侧监听地址 + 监听端口，右侧外部接入 URL，与下一行 `allowed_hosts` / `allowed_origins` 左右边缘对齐，移除旧整行外部 URL；自定义态保持对齐。`<900px` 地址/端口保持同行、外部 URL 折为整行，控件均可操作、不裁切；保留反向代理 HTTPS 提示与校验。
- **应用 URL 建议按钮**：仅当存在 Host/Origin 建议时显示；改为 26×26 小型图标按钮（`settings-apply-url-suggestions`，复用 `views::icon_button`，tooltip / `aria_label` 保持「应用 URL 建议到白名单」）。点击将 Host/Origin 建议合并进白名单草稿，保留手动输入、重复点击幂等且不自动保存。
- **验收**：`scripts/ui-theme-acceptance.py` 更新 `run_settings_layout`（移除旧快捷 chips、整行 URL 与全字段滚动可达断言；覆盖 1280/1100/900/899/820/760/720 × 800 与 720×720、normal/stress；校验 `>=900px` 两半对齐、`<900px` 折行、自定义态对齐与控制可达，新增 `1280x800-settings-host-custom.png` 截图）并新增 `run_ppy53_settings_controls`（预置匹配与自定义回显、首次全选覆盖、草稿保留含空草稿、隐藏无效草稿不阻塞预置、输入等值保持自定义、空/非法 IP 与不兼容模式阻止保存、预置保存后清旧草稿、保存失败保留输入与生效配置后重试成功、`::1` 加载回显、地址切换字段保持、模式切换同步、建议图标按钮合并/幂等/不自动保存、Esc 关闭下拉）。`acceptance.rs` 的 fixture `respond` 支持错误响应，模型 JSON 暴露 `listen_host_mode`、`custom_listen_host`、`host_select_all`、`listen_host_dropdown_open`。
- **验证**：`python3 -m py_compile scripts/ui-theme-acceptance.py`；`cargo check --offline --features acceptance --all-targets`；`cargo test --offline --lib`（138 passed）；`cargo build --offline --bin acceptance --features acceptance`；`ui-theme-acceptance.py` 定向 `run_ppy53_settings_controls` + `run_settings_layout`（224/224 通过）与全量回归结果见交付评论。

### PPY-53 修复：自定义 IPv6 单行输入、光标可见与 900px 验收（2026-12-21）

- **问题**：900px 窗宽下在自定义监听地址输入完整 IPv6（39 字符）时，普通文本节点在 142px 输入框内自动折成 3 行，输入框/监听行被撑高，导致监听端口与外部接入 URL 不再等高、左右两半列底部错位，且没有可见光标与横向滚动。
- **单行输入与光标**：`SettingsForm` 新增 `host_cursor`（UTF-8 字节边界内的光标位置），`apply_listen_host_key` 支持 Left/Right/Home/End/Delete/Backspace 与在光标处插入，保留首次进入自定义的全选覆盖语义与自定义草稿；`set_listen_host_cursor` 支持点击输入框按字形位置放置光标。自定义输入框改为固定单行高度：用不可见的单行文本撑出与其它输入框一致的行高，`canvas` 按真实字体 shaping 结果在裁剪区域绘制文本与主题色光标；光标超出可视宽度时按字符宽度横向滚动并保留 4px 边距（PPY-51 起自定义监听地址并入共享叠加层，横向滚动改为共享规则“光标始终可见、右侧至少 1px”，不再保留 4px 边距，见 PPY-51 一节），移动光标/点击/保存回显均保持完整 IP 值不变（换行等畸形加载值在显示时 1:1 映射为空格，字节光标仍有效）。`host_custom_input` 布局高度与端口/外部 URL 输入框同为 35.5px，26×26 下拉按钮保持垂直居中。
- **验收**：`scripts/ui-theme-acceptance.py` 新增 `run_ppy53_ipv6_900_acceptance`（900×800、VPN 模式切自定义并输入 `2001:0db8:85a3:0000:0000:8a2e:0370:7334`）：断言自定义输入/端口/外部 URL/监听地址控件等高（35.5px）且监听行保持 61.5px、下拉按钮垂直居中并位于输入框右侧、左右两半与白名单行左右边缘对齐；断言单行文本宽度超出可视宽度、`scroll_x > 0` 且光标位于可视范围内；断言 Left/Home/鼠标点击/End 移动光标时完整 IP 保持且控件高度/列对齐不变；断言保存请求 `listen_host` 为完整 IPv6、保存成功回显为可编辑自定义态、回显后布局仍等高对齐；新增截图 `900x800-custom-ipv6-single-line.png`。`acceptance.rs` 模型 JSON 暴露 `host_cursor`，布局 JSON 暴露 `host_input`（文本/光标/可见光标 x/滚动偏移/文本与视口宽度/内容区高度）。
- **验证**：`cargo check --offline --all-targets` 与 `--features acceptance --all-targets`；`cargo test --offline`（139 lib + appearance + real-sidecar）；`ui-theme-acceptance.py` 定向 `run_ppy53_settings_controls` + `run_ppy53_ipv6_900_acceptance` + `run_settings_layout`（244/244 通过）与全量回归（1970/1971 通过、0 失败、1 跳过：未传 `--egomcp/--ego-browser` 的真实 sidecar 主题切换用例）。

### PPY-53 调整：缩窄监听端口输入框以容纳 7 位数字（2026-12-22）

- **布局**：监听端口列宽度由 120px 缩至 80px（`SETTINGS_PORT_COL_WIDTH`），沿用共享 `text_field` 的 `px(10)` / `py(7)` 内边距与 1px 边框；内容区 58px 可同时显示 7 位 12px 数字（实测 shaping 宽度 47.38px，约留 10.6px 余量），端口校验（`1..65535`、`invalid_listen_port`）保持不变。端口输入覆盖共享 `text_field` 的 120px 最小宽度限制，避免父列缩窄后输入框溢出；900px 下仍与左侧地址/白名单左列、右侧外部 URL/白名单右列对齐，899px 下与地址同行、外部 URL 折行。
- **验收**：`scripts/ui-theme-acceptance.py` 新增 `run_ppy53_port_width_acceptance`，覆盖 900×800 与 899×800：断言端口输入宽 80px、与地址/外部 URL 等高及列对齐、输入 7 位数字 `3899957` 后输入框保持 35.5px 单行且原有 `invalid_listen_port` 校验仍生效、七位数字 shaping 宽度小于端口内容宽度并留有余量；在两种宽度下继续输入完整 IPv6 验证单行布局、光标 Left/Home/End、保存请求与保存回显；新增截图 `900x800-port-seven-digits.png`、`899x800-port-seven-digits.png`。
- **验证**：`cargo check --offline --all-targets` 与 `--features acceptance --all-targets`；`cargo test --offline`；`ui-theme-acceptance.py` 定向 `run_ppy53_settings_controls` + `run_ppy53_ipv6_900_acceptance` + `run_ppy53_port_width_acceptance` + `run_settings_layout`（272/272 通过）与全量回归见交付评论。

## PPY-54 概览页改版：自动刷新、双服务状态与 frp 连接指标（2026-12-22）

- **布局**：移除概览 hero 横幅与 4 张独立指标卡，改为并排两张服务卡片——左「Ego-Lite MCP」、右「内网穿透（frps）」，`<1000px` 时上下堆叠；下方保留原有「活动会话 / 最近活动」与「待审批操作 / 接入端」布局（`<925px` 断点不变）。
  - 左卡：状态胶囊（运行中/已暂停/已停止/数据已过期/启动中）、`egomcp · v… · PID … · 活跃子进程 …`、MCP 接入 URL + 行内复制图标、浏览器检测行（`浏览器 · HH:MM 检测通过/需检查/未检测`），同一行右侧显示紧凑风险短标签（`低风险｜本地回环` / `中风险｜VPN/内网明文` / `中风险｜HTTPS 反向代理` / `高风险｜局域网明文`，保留等级文字；低风险绿色、中风险琥珀色、高风险红色，仅用语义主题色）；不再保留整段风险说明框，卡片随内容行数减少而变矮。标题行右侧保留诊断/暂停（停止时为重启）图标按钮；底部 4 项指标：活动会话、待审批、今日调用（含成功率）、平均耗时（含较昨日%）。
  - 右卡：状态胶囊（运行中/未启用/启动失败/已停止/数据已过期/未知）、说明文字（自动换行）与主操作链接（`查看内网穿透详情 →` / `前往内网穿透设置 →`）；底部 3 项 FRP 指标：在线 frpc（`metrics.online_clients`）、已注册代理（`metrics.registered_proxies`）、当前连接（汇总已注册代理 `conns`）。已下线代理与流量保留在内网穿透详情。
  - 两张卡片的状态区与指标区之间使用 `flex_1` 状态区 + 固定 72px 指标页脚（1px 顶部分割线）；并排时父容器 `items_stretch` 等高，因此说明文字换行、FRP 未启用、数据过期等任意内容高度差异下分割线保持同一水平线。
- **状态口径与降级**：
  - FRP 未启用：灰色「未启用」，底部分连接数字显示 `—`（不展示旧值），提供「前往内网穿透设置 →」，MCP 卡片独立正常显示。
  - 已注册但空闲（如 1 在线客户端 / 2 已注册代理 / 0 连接）：显示「代理已注册，当前空闲」+「尚未检测 MCP 入口是否可达」，不告警；在线客户端为 0 显示「暂无客户端接入」；有连接时显示「代理已注册，当前 N 条连接」。
  - 数据过期（`frp.stale=true` 或后台 `frp.get` 请求失败）：琥珀色「数据已过期」+「上次成功 HH:MM:SS · 正在重试」+「以下为上次记录，当前状态未知」，旧指标数值淡化保留，恢复成功后自动清除；首次无数据显示「未知／—」；确认停止/启动失败时撤下连接数字并标明原因。
  - MCP 状态轮询失败时保留旧状态并标记「数据已过期」+ 上次成功时间，恢复后清除。
- **全页自动刷新**：移除概览页头「复制 URL」「全部刷新」与卡内刷新图标，页头不再显示「自动更新中」等常规后台刷新文案或专用图标，右侧仅保留通知铃铛；保留地址旁复制图标、风险短标签、诊断与服务控制。进入或返回概览立即后台刷新统计/最近活动/FRP/会话/审批；1.5s MCP 状态轮询沿用，每 4 次（约 6s）补刷概览全部数据，每 40 次（约 60s）静默执行一次浏览器 Doctor 诊断并标注检测时间；后台刷新不弹成功通知、不重置滚动位置，同类请求仍在途去重。
- **全页面与语言版本检查**：桌面端仅有简体中文界面，无英文/其他语言版本及 i18n/locale 资源文件；逐页检查概览、Key 管理、设置、内网穿透、活动历史/会话详情、审批对话框、消息中心/通知与 Profile 选择器。常规后台刷新提示仅发现概览页头「自动更新中」（含用于分隔铃铛的 `｜`），已移除；不存在其他专用常规刷新图标（概览卡内刷新图标已在前次移除，`ov-restart` 的 `⟳` 是「重新启动服务」）。各页继续自动刷新；异常提示全部保留：FRP 数据过期状态与「上次成功…正在重试」、MCP 状态轮询失败的数据已过期及「上次成功…正在重试；以下为上次记录，当前状态未知」提示、内网穿透/活动历史连续失败页内提示（`frp-auto-refresh-hint` / `history-auto-refresh-hint`）。Key 列表、设置、Profile 列表与会话详情的手动刷新/重新加载按钮属于显式操作入口，保持不变。
- **活动历史标题行（D-1 修正）**：移除「活动历史与会话」标题右侧常驻的绿色「实时」胶囊标签；标题行仅保留标题与新鲜度文案。首次取数前显示「加载中…」，首次及后续成功刷新后显示「最近更新 HH:MM:SS · 最近 500 条」（<900px 紧凑宽度仅显示时间）；连续失败页内提示（`history-auto-refresh-hint`）与查询错误框保留，失败时仍保留最近成功更新时间。
- **代码与测试**：`desktop/src/model/overview.rs` 新增 `frp_card_view` / `mcp_status_view` / `browser_check_view` / `frp_current_connections` / `frp_stale_time` 等纯视图口径及单测；`desktop/src/model/settings.rs` 新增 `NetworkRisk::short_label` 并保留设置页风险完整文案；`desktop/src/model/app.rs` 增加概览请求批次、时间戳、`mcp_stale` / `frp_refresh_failed` 状态与单测；`AuditState::last_updated_label` 统一标题行新鲜度文案（首次加载/成功时间）；`fixture.rs` 铺设默认 FRP 运行快照并支持 `audit_loading` 夹具；`acceptance.rs` 暴露 `overview.service_cards` 的 `risk_mode` / `risk_label` / `risk_level`、新鲜度字段、`theme.palette`（含 `bg` / `text_faint` / `success_soft`）、`audit.last_updated_label` 与 `history-header-title/meta/row` 控制边界；`ui-theme-acceptance.py` 更新 `run_shell_chrome_regression` / `run_overview_responsive_layouts` / `run_overview_icon_actions`，扩展 `run_overview_service_cards` 覆盖四种网络模式风险短标签、亮/暗主题 WCAG 对比度≥4.5、720/760/1000/1280 宽度无溢出、并排分割线等高、卡片高度缩减、说明文字换行、FRP 未启用、数据过期三种场景的状态口径、设置/详情链接跳转与窄窗口堆叠，并导出 `overview-service-cards-*.png` 亮/暗截图；新增 `run_history_title_states` 覆盖亮/暗主题加载、成功、失败三态标题行与 `history-title-{loading,success,failure}-{light,dark}.png` 截图。
- **本次复核验证**：`cargo test` 通过（147 单测 + `appearance_observer` + `real_sidecar_workspaces`）；`cargo check --features acceptance --all-targets` 通过；`ui-theme-acceptance.py` 全量 2565/2566 通过（0 失败，1 项为未提供真实 sidecar 的 runtime 主题切换用例按预期跳过），其中 `overview.service_cards.*` 192 项覆盖四种风险等级亮/暗对比度（浅色最低 5.02:1、深色最低 7.34:1，均 ≥4.5:1）、720/760/1000/1280 无溢出、并排分割线等高与卡片高度缩减；`history_title.*` 54 项覆盖亮/暗主题加载/成功/失败标题行、对比度（浅色标题 13.58:1、更新时间 4.59:1；深色标题 16.17:1、更新时间 5.58:1，均 ≥4.5:1）、标题与时间同排 8px 间距、无绿色「实时」胶囊像素、失败提示位于标题上方且保留更新时间；本环境无 Go，未运行 Go 侧测试。

### 手动验收清单（概览页 PPY-54）

- [ ] 概览页头无「复制 URL」「全部刷新」、无「自动更新中」等常规刷新文案或专用刷新图标，仅保留通知铃铛。
- [ ] 并排两张服务卡片；在说明文字换行、FRP 未启用、FRP 数据过期场景下，两张卡片分割线处于同一水平高度；默认场景卡片高度由旧版 281px 缩减至 218px（分割线 y 由 292 降至 229），长错误换行场景 1280/1000 宽分别由 281/299.5px 缩减至 241.5/260px。
- [ ] 左卡显示 Ego-Lite MCP 状态、元信息、URL+复制、浏览器检测时间，检测信息同一行右侧显示按风险等级着色的短标签（如「低风险｜本地回环」），亮/暗主题下清晰可读，窄窗不溢出；底部 4 项指标正确。
- [ ] 右卡显示内网穿透（frps）状态与说明；运行空闲时显示「代理已注册，当前空闲」与 3 项指标；未启用时显示 `—` 与设置入口；数据过期时旧值淡化并显示上次成功时间。
- [ ] 窄窗口（<1000px）两张卡片上下堆叠；进入/返回概览立即刷新，停留在概览约每 6s 自动更新，约每分钟更新浏览器检测时间。
- [ ] 各页继续自动刷新且不显示常规刷新提示文案；数据过期、请求失败连续提示等异常提示仍正常出现。
- [ ] 活动历史标题右侧无常驻「实时」标签；首次加载显示「加载中…」，成功更新后显示「最近更新 HH:MM:SS · 最近 500 条」，失败时提示与最近更新时间同时保留；亮/暗主题下均清晰可读。

## PPY-51 输入框原生习惯补齐（2026-12-24）

按设计稿补齐单行输入框的原生编辑习惯：光标闪烁、鼠标拖选与越界自动滚动、双击选词、按段移动/删除；自定义监听地址先并入共享叠加层，再接入这些行为。不含设计稿明确排除的项（撤销/重做、右键菜单、Tab 切换、Enter/Esc 行为调整、emoji grapheme cluster、Windows 旧式剪贴板快捷键、三击全选、拖动移动文本、失焦灰色选区、macOS Cmd+Backspace 整行删除、Emacs 风格快捷键）。

- **自定义监听地址并入共享叠加层**：`settings-host` 继续由 `views::text_field`/共享叠加层绘制文本、光标、选区高亮和 IME 下划线，并在共享叠加层注册输入法；元素 id `settings-host-custom-input`、验收控件 id `field-settings-host`/`settings-host-custom-input`、aria 标签「监听地址（自定义 IP）」保持不变。布局 JSON 的 `host_input` 键名与含义不变，数值改由共享几何计算；横向滚动改为共享规则（光标始终可见、右边至少留 1px），PPY-53 原 4px 边距调整见上节说明。PPY-53 的预置/自定义切换、首次全选草稿、草稿保留、等值仍自定义、保存回显、模式同步和长 IPv6 单行布局全部保持。
- **首次进自定义与 `host_select_all`**：整框底色只在 PPY-53 首次切入且尚未改动的 `host_select_all=true` 且聚焦时显示；模型标志和 `host_cursor` 镜像保留。`Cmd+A`（macOS）或 `Ctrl+A`（Windows）只改共享编辑选区，不改变 `host_select_all`，但视图用只读标志 `host_select_all_inline` 抑制整框底色并改画行内选区高亮。点击、Shift+点击、拖动按下/移动、双击都会经 `set_listen_host_cursor` 清掉 `host_select_all`（即使光标位置不变也清除）；取消未确认 IME 组词恢复组词前的文本、选区和整框底色状态；IME 组词/提交仍由共享编辑器处理。
- **光标闪烁**：`text_edit::caret_blink_bright(reset_at_ms, now_ms)` 以 530ms 半周期在亮/暗之间切换。仅在输入框真正聚焦且窗口激活时运行单个定时器并重绘；聚焦、文本编辑、选区/活动端变化、IME 组词/提交/选择、窗口重新激活都会重置为亮节拍；失焦、切换工作区或窗口失活时停止定时器并隐藏光标，失活期间推进时间不重绘。有选区时不画光标，但 `caret_bounds` 仍上报。
- **鼠标拖选与自动滚动**：共享叠加层在按下后记录字符锚点和拖动状态，活动端越过锚点会翻转方向（`reversed`），Shift+拖动从原锚点扩展；按下时锚定光标，`mousemove` 持续更新选区。拖出左/右边缘时选区先停在当前可见范围最后一个字符边界，随后每 50ms 自动推进一个字符边界并横向滚动，直到文本首/尾停止。松开左键（即使在输入框/窗口外）或收到不带左键的移动事件都会结束拖动并保持选区；失去焦点、切换工作区、窗口失活也结束拖动并保持当时选区。
- **双击与分段**：`text_edit` 直接依赖 `unicode-segmentation 1.14.0`（原已在依赖树），用 `split_word_bounds` 划分词与标点/空白间隔段，并把相邻词段中的连续汉字合并为一段；覆盖 `https://example.com:8080/x-y_z`、`192.168.1.100`、`fe80::1%en0`、`key-v2.json`、`/Users/me/a b/`、`输入法预编辑test测试`、`中文，标点。` 及 emoji/空串/纯标点。双击（`click_count == 2`）选中指针所在段、活动端在段尾；双击后按住拖动按整段扩展并支持方向翻转；`click_count >= 3` 按单击处理；Shift+双击按普通双击处理；空输入框双击无效果。
- **按段移动与删除**：`text_edit::map_edit_key(platform, key, EditModifiers)` 是纯函数，平台只在此处分叉。macOS 用 Option+←/→/⌫/Del，Cmd+←/→ 到行首/尾，Cmd+A/C/X/V 全选/复制/剪切/粘贴；Windows 用 Ctrl+←/→/⌫/Del 按段移动/删除（Ctrl+←/→ 不再到行首/尾），Home/End 到行首/尾，Ctrl+A/C/X/V，忽略 Ctrl+Alt 组合。有选区时移动类按键不按 Shift 落到选区对应端，删除类按键只删选区；在段中间按段删除只删到段边界；Shift+移动扩展选区。输入法组词期间按键仍全部交给输入法，Enter/Esc/Tab/上下键不处理。
- **验收驱动补充（仅验收构建）**：窗口激活状态模拟 `simulate-window-active active|inactive`（默认激活，做法同 `simulate_system_appearance`）；鼠标命令 `mousedown x y [click_count] [modifiers...]`、`dragmove x y [modifiers...]`、`mouseup x y [modifiers...]`（`click`/`move`/`draghit` 语义不变）；`text_input` 与 `host_input` 增加 `caret_visible`，`caret_bounds` 继续上报位置而不管亮暗。
- **验收用例**：`scripts/ui-theme-acceptance.py` 新增 `run_ppy51_blink`、`run_ppy51_drag_selection`、`run_ppy51_double_click`、`run_ppy51_segment_keys`（均在设置页端口、History 筛选、FRP 外网地址、自定义监听地址 4 条路径上执行）及 `run_ppy51_custom_host`。自定义框像素检查断言首次切入整框底色且无行内高亮、`Cmd+A` 保留模型 `host_select_all` 且画行内高亮、局部拖选高亮、IME 组词下划线像素、Shift+点击扩展、拖动/双击清除 `host_select_all`；导出 `ppy51-custom-*.png` 截图。PPY-53 的 3 组用例继续运行。
- **单元测试**：`text_edit` 覆盖分段示例/emoji/中英混排/空串/纯标点、按段移动与删除目标/区间（含有选区）、拖动按段扩展与翻转、可见边界目标、两平台按键映射、530ms 闪烁节拍；`model/settings.rs` 覆盖首次全选、草稿恢复、点击/指针更新清除 `host_select_all` 及 `Cmd+A` 不改模型标志的约定（视图级由离屏验收覆盖）。
- **验证**：`cargo check --offline --all-targets` 与 `--features acceptance --all-targets`；`cargo test --offline`（172 lib + `appearance_observer` + `real_sidecar_workspaces`）；`cargo build --offline --bin acceptance --features acceptance`；`python3 -m py_compile scripts/ui-theme-acceptance.py`；`ui-theme-acceptance.py` 全量 2867/2868 通过、0 失败、1 跳过（未传 `--egomcp/--ego-browser` 的真实 sidecar 主题切换），其中 PPY-51 新增 203 项全部通过、PPY-53 3 组 272 项全部通过。见交付评论与下方真机核对清单。

### 真机核对清单（PPY-51，设计稿第 10 节）

两个平台各做一遍，全程保持中文输入法开启，约 5 分钟；离屏验收不能验证真实输入法处理器注册与真实系统鼠标/按键分发。

1. 点进任意输入框：光标大约半秒闪一次；打字时光标立刻出现；切到别的应用，光标消失，切回来重新开始闪。
2. 按住鼠标拖过几个字符：出现选区；向左拖过起点，选区翻转；拖出输入框，文本滚动，松开后选区停住。
3. 双击一个词：整个词选中；双击后按住拖动，选区按整词扩展。
4. macOS：Option+←、Option+→、Option+⌫。Windows：Ctrl+←、Ctrl+→、Ctrl+⌫、Ctrl+Del。
5. 设置页把监听地址切到“自定义”：整框带底色，直接打字会整体替换；打拼音时出现候选词；选中一段有底色。
6. 中文输入法组词时，方向键、退格、点击的行为和上一轮一致。
