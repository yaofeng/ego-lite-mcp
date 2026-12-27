# 权限模型、高级能力与审计脱敏

## 1. Key → Profile → Space 隔离语义

- **API Key**：所有 `/mcp` 请求必须携带 `Authorization: Bearer <token>`。token 仅在 `keys.create` / `keys.rotate` 的响应中返回一次，服务端只保存哈希；日志、审计、事件、数据库均不保存明文 token。
- **Profile 绑定**：每个 Key 绑定一个**运行时 Profile ID**（如 `Default`），不是显示名。`profiles.list` 返回运行时 `{id, name, is_default}`；显示名仅作展示，`name` 可能重复。旧数据中与显示名相同的绑定，只有在能**唯一匹配**一个运行时 Profile 时才迁移为 ID（审计记录 `key.profile_migrated`）；同名歧义返回 `profile_ambiguous` 且不迁移；不存在返回 `profile_not_found`。`session_create` 创建 Space 前会再次向运行时核实绑定（`createTaskSpace(name, { profileId })`）。
- **Space 与会话**：一个会话对应一个 `egomcp-<session_id>` Task Space；会话只能由创建它的 Key 访问（不同 Key 访问返回 `session_forbidden`），Key 撤销/禁用会取消其会话与在途调用。
- **Space 不是授权边界**：Task Space 只隔离浏览器任务空间（标签/页面/共享上下文），不是操作系统/网络/身份的安全边界。绑定同一 Profile 的不同 Key 使用同一个 ego-lite 浏览器 Profile（同一登录态/Cookie/扩展环境）；拥有同一 Key 的客户端可按权限操作该 Profile 可访问的页面与数据。若需要更强隔离，请使用不同运行时 Profile 或不同本机用户/环境。反过来，Key 的 scopes/高级能力/允许域名由本服务强制执行，不能靠新建 Space 绕过。
- **会话状态**：`active`（Agent 控制）、`waiting_user`（接管等待用户；Agent 工具调用被拒，仅可 `resume_request`/`session_close`）、`domain_blocked`（越域后仅可 `session_close`）、`interrupted`（sidecar 重启后中断，不自动重放）、`closed`/`revoked`（终态：不再高亮等待授权，也不允许工具调用）。`closed`/`revoked` 行保留历史 `ownership` 记录，但等待授权判定以终态优先。
- **接管与显式恢复**：`handoff` 后 Agent 控制权交给用户；`resume_request` 仅创建待处理审批，不调用接管。只有管理端/本地 IPC 的 `approvals.decide(decision=approve)` 会执行一次 `takeOverTaskSpace`；成功后会话 `active` 且 `fresh_read_required=true`，Agent 必须先 `snapshot` 才能继续（旧快照 `stale_snapshot_ref`）。任何 sidecar 事件不会自动批准/拒绝；审批过期不可提交。

## 2. Scopes 与高级能力

- 五个核心 scope：`session`、`read`、`action`、`batch`、`handoff`（默认新 Key 全开）。
- 五个高级能力开关默认全部关闭，创建/更新 Key 时开启任一项必须同时提供 `advanced_ack=true`（GUI 需勾选风险确认）；关闭高级能力无需 ack。变更后下一次 MCP 调用立即生效（已排队调用重新鉴权）。
  - `page_script` → `page_evaluate`：在页面上下文执行字符串表达式/脚本，读取或修改页面数据；审计只记录表达式 SHA-256 与长度、结果哈希与字节数。
  - `cdp` → `cdp_command`：仅允许 13 个白名单 CDP 方法（9 个查询方法 + 设备视口/屏幕方向、UA/Client Hints 与触摸模拟，见 `docs/tool-matrix.md`；沿用现有 `cdp` 授权，无独立开关；开启 CDP 的 Key 升级后即可使用新增方法并可修改当前标签页 UA、请求头/Client Hints、触摸能力与屏幕方向）；参数字段按方法严格限制，结果上限 256 KiB。UA、触摸和视口/屏幕三组模拟按运行时解析的实际 target id 分别保存（默认标签与显式选中同一物理标签视为同一 target），仅影响设置时的标签页，不会套用到其他标签页；ego-browser 每轮结束后会重置 CDP/Network override，服务端在后续页面操作前按实际当前 target 自动重放（切换其他标签不重放/不清除，切回后恢复重放），各组件可独立清除；`handoff` 仅在当前实际 target 属于本会话设置过的目标时对该 target 的已设置组件逐项 best-effort 清除（某项失败仍继续清理其余组件）并丢弃该 target 的重放记录，不阻断交接，其他标签记录保留。
  - `file_upload` → `file_upload`：仅允许上传配置的 `upload_roots` 内的普通文件；每次调用复制到独立暂存（0600），上传后清理。
  - `file_download` → `file_download`：仅写入 `download_root/<session_id>/`，每次请求独立暂存，只有运行时成功、未被取消且交付前复核仍具权限时才原子交付；失败/取消/迟到写入不交付。
  - `frp_credentials` → 解锁核心读工具 `frp_access_info` 的凭据字段：默认（无此能力）调用仅返回已生效接入地址/端口、认证方式、TLS 要求等生成 frpc 配置所需的公开参数，`auth.token`/`auth_token` 为 `null`、`config_toml` 中为 `auth.token = "<restricted>"`，并标记 `token_restricted=true`；具备该能力的 Key 额外获得明文 frps 接入 Token 与完整 `frpc.configs[].config_toml`。该能力与 MCP API Key 完全独立；授权变更在下一次调用（含已排队调用重新鉴权）立即生效，撤销后不再返回明文。
- 高级工具不依赖核心 scope，仅由对应能力开关控制。

## 3. 允许域名（allowed_domains）

- 为空表示不限制；条目为精确主机名、IP 或 `*.example.com`（仅匹配子域，不匹配 apex；通配不能用于 IP）。主机名经过小写 + IDNA ASCII 规范化；拒绝端口/路径/凭据/空格。
- 强制点：`navigate` URL、`file_download` URL、`tab_new`/`batch` 内导航、以及每次页面动作后对全部标签 URL 的复查（`VerifyDomainsAfterAction`）；命中不允许的 URL 会返回 `domain_not_allowed` 并将会话置 `domain_blocked`（仅允许 `session_close`）。
- **边界说明**：URL 检查作用于顶层页面/标签级导航与读取到的标签 URL；页面内部 iframe 子导航、子资源（图片/脚本/XHR/fetch/WebSocket）、Service Worker 或页面脚本发起的请求不保证能被 URL 白名单逐一拦截。不要把 `allowed_domains` 当作网络访问控制或沙箱；需要强隔离时使用独立 Profile/浏览器用户数据或网络层限制。

## 4. 审计（活动历史）与脱敏

每次 `/mcp` HTTP 请求记录一条 `audit_requests`（含失败/401/403/策略拒绝）；`batch_steps` 每个子步骤另记 `audit_steps`。IPC 管理操作（Key 创建/更新/轮换/撤销、profile 迁移、审批决定等）记录事件行（`mcp_method=ipc`），不混入请求计数。

审计字段包括：`id`、`ts`、`mcp_request_id`、`mcp_method`、`tool`、`key_id`、`key_name`、`browser_session_id`、`space_id`、`profile`、`protocol_version`、`transport_mode`（stateless/stateful）、`remote_addr`、`decision`（allow/deny/na）、`result_status`（success/error/denied/timeout/canceled/interrupted_unknown）、`error_code`、`duration_ms`、`params_redacted`、`result_summary`、`screenshot_id`。

**参数脱敏（`params_redacted`）**：
- `fill`：`value` → `<redacted:N_chars>` + `value_len`（N 为 Unicode 字符数）。
- `page_evaluate`：`expression` 删除，仅存 `expression_sha256`、`expression_len`。
- `cdp_command`：仅存 `method`、`param_keys`、`params_bytes`（不存参数值；UA、语言、平台、Client Hints、屏幕/方向等值均不写入审计）。
- `file_upload`：仅存 `local_path_basename`、selector/ref/snapshot_id（不存绝对路径/内容）。
- `file_download`/`navigate`：URL 去除 query/fragment 值，仅保留 `?<redacted:N_params>`/`#<redacted:N_chars>`。
- `batch_steps`：顶层仅存 `step_count`、`stop_on_error` 与每步 `tool` + 该子工具脱敏后的 `args_redacted`（fill 值、page_evaluate 表达式等按子工具规则脱敏）。
- 其他参数原样存但不含页面内容；所有字段经 token 模式清洗（`egomcp_…` → `egomcp_<redacted>`，frps 接入 Token 模式 `egofrp_…` → `egofrp_<redacted>`）并限制 8 KiB。错误文本同样经 `SanitizeErrorText` 清洗，日志、事件（含 `frp.updated`）、桌面 IPC 状态接口均不返回明文接入 Token（仅 `token_configured`/`token_masked` 或脱敏占位）。

**结果摘要（`result_summary`）按工具白名单**（仅允许列出的元数据；未知工具为 `{}`）：
- `snapshot`：`session_id`、`snapshot_id`、`snapshot_len`（绝不存快照正文/页面文本）。
- `page_evaluate`：`session_id`、`size_bytes`、`await_promise`、`result_sha256`、`result_bytes`（不存结果内容）。
- `extract`：`session_id`、`mode`、`item_count`、`next_cursor`（不存 items/正文）。
- `batch_steps`：`session_id`、`total`、`succeeded`、`failed`、`skipped`、`stopped_early`、`ok`、`error_code`（不存 steps 结果/错误消息）。
- `frp_access_info`：仅存安全标量 `ok`、`code`、`frps_status`、`frps_running`、`address_count`、`credential_access`、`token_restricted`、`token_configured`、`frps_version`；绝不保存接入地址列表、Token、生成配置或警告文本。
- `click`：`session_id`、`action`、`ref`、`selector`；`fill`：`session_id`、`action`、`submitted`、`ref`、`selector`；`cdp_command`：`session_id`、`method`、`size_bytes`；`navigate`/`page_info`：`session_id`、`state`、脱敏 URL、`title_len`；`tabs_list`：`tab_count`、`active_tab_id`；其它工具见 `internal/audit/redact.go` 的 `resultSummaryAllowlist`。
- **错误路径**同样走白名单：只保留 `error_code` 及允许的标量（如下载的 `request_canceled`/`underlying_transfer`/`delivered`），绝不保存 `message` 或页面正文。禁止把页面 DOM/文本、求值结果、提取内容或错误原文写入审计。

**保留与截图**：
- `retention_days`（默认 30，1..365）控制审计行与持久截图清理；`audit.query` 支持过滤与游标分页，`audit.stats` 提供聚合，`audit.session` 查询会话审计。
- `screenshot_storage`：`session_cache`（默认，仅内存，单张上限 10 MiB、缓存总上限 32 MiB，会话关闭/切走时清空）；`persistent`（写入数据目录 `screenshots/`，按保留期清理）；`none`（禁用截图，直接返回 `screenshot_storage_disabled`）。截图读取失败返回 `screenshot_read_failed`，不生成占位图。
- 全局暂停（`system.pause` / GUI）拒绝新调用、取消在途调用并返回 403 `service_paused`；恢复后继续。
