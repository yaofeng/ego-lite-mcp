# 工具矩阵（23 个 MCP 工具）

默认 Key（核心 scopes 全开、五项高级能力关闭）暴露 19 个核心工具；开启对应高级能力后 `tools/list` 增加相应工具/凭据字段，全开为 23 个。`tools/call` 前按最新 Key 权限校验（批量步骤逐步重校验）。

## 核心工具（19）

| 工具 | Scope | 类型 | 说明 / 主要参数与结果 |
| --- | --- | --- | --- |
| `session_create` | `session` | session | 校验 Key 绑定的运行时 Profile 后创建 Task Space（`{profileId}`）；返回 `session_id`/`space_id`/`profile`/`state` |
| `session_list` | `session` | read | 列出当前 Key 的非终态会话元数据（`sessions`） |
| `session_close` | `session` | action | 关闭会话并 `finish` Task Space（不保留）；`waiting_user` 仅本地关闭；同时取消该会话待处理审批 |
| `navigate` | `action` | action | 当前选中标签导航到 URL（受 allowed_domains 校验）；使快照失效 |
| `page_info` | `read` | read | 返回当前选中标签 URL/标题/会话状态；恢复后可用（不要求先 snapshot） |
| `snapshot` | `read` | read | 获取页面快照（字符串）与 `snapshot_id`；ref 操作需携带当前 `snapshot_id` |
| `tabs_list` | `read` | read | 列出标签（`active`/`label`/`targetId`/`title`/`url` 等） |
| `tab_new` | `action` | action | 新建标签（`task.newPage()` 无参）并导航到可选 URL；新标签成为会话选中目标 |
| `tab_select` | `action` | action | 按 `targetId`/`id`/`label` 切换标签并持久化会话选中目标；失效目标 `tab_target_invalid` |
| `tab_close` | `action` | action | 定向关闭指定标签（无 id 时关闭当前选中/活动标签）；关闭选中标签后跟随剩余活动标签 |
| `click` | `action` | action | 点击 `selector` 或快照 `ref`（ref 需当前 `snapshot_id`）；可选 `timeout_ms`（仅正数生效） |
| `fill` | `action` | action | 填写输入框 `selector`/`ref` + `value`；`submit=true` 提交（回车）；值不落审计明文 |
| `wait_for` | `read` | read | 等待 `selector`/`text`/`url_contains`/`load_state`，`timeout_ms` 0..30000 |
| `extract` | `read` | read | 提取 `text`/`links`/`table`（`selector`、分页 `cursor`/`limit` 1..200）；审计仅条目数 |
| `screenshot` | `read` | read | 截图并存入截图存储；返回 `screenshot_id`、`mime`、`size_bytes`、`storage_mode`，并以 MCP `image` 内容块返回真实 PNG（`batch_steps` 内仅返回 id）；禁用时 `screenshot_storage_disabled` |
| `batch_steps` | `batch` | batch | 1..20 步核心工具批处理，仅允许 `navigate`/`click`/`fill`/`wait_for`/`extract`/`screenshot`；每步逐步鉴权，记录 `audit_steps`；`stop_on_error` 默认 true，后续步记 `skipped` |
| `handoff` | `handoff` | action | 把控制权交给用户（会话 `waiting_user`），阻断 Agent 工具调用；重复调用幂等 |
| `resume_request` | `handoff` | action | 在 `waiting_user` 创建/返回待处理恢复审批；**永不接管**；用户需在管理端显式批准 |
| `frp_access_info` | `read` | read | 返回已生效（applied，不含草稿）的内嵌 frps 接入信息：`frps_status`/`frps_running`、全部启用的对外接入地址与端口（`access_addresses[]`：`id`/`label`/`host`/`port`/`address`）、`auth.method`/`auth.token`、`tls.{enabled,force}`、`listen_host`/`listen_port`、`proxy_bind_host`、`allowed_ports`、`http_port`/`https_port`，以及每个接入地址可直接使用的 `frpc.configs[]`（`server_addr`/`server_port`/`auth_token`/`tls_enable`/`config_toml`）。Token 与完整 TOML 仅在 Key 具备高级能力 `frp_credentials` 时返回；否则 `auth.token`/`auth_token` 为 `null`、TOML 中为 `<restricted>`，并标 `credential_access=false`/`token_restricted=true`。尚未应用配置时返回 `ok=false`、`code=frp_not_configured` |
## 高级能力与工具（5，默认关闭，需 `advanced_ack` 开启）

| 工具 | 高级能力 | 说明 / 限制 |
| --- | --- | --- |
| `page_evaluate` | `page_script` | 执行 `expression`（字符串表达式；运行时按单参数调用），可选 `await_promise`；超时 10s，结果 >256 KiB 返回 `result_too_large`；审计仅表达式 hash/长度与结果 hash/字节数 |
| `cdp_command` | `cdp` | 调用白名单 CDP 方法；`params` 仅允许该方法声明的字段（`selector` 1..512 字符、`depth` 0..10；`Emulation.setDeviceMetricsOverride` 支持 `width`/`height` 1..4096、`deviceScaleFactor` (0,4]、`mobile` 及可选成对 `screenWidth`/`screenHeight` 与 `screenOrientation`；`Network.setUserAgentOverride` 支持 UA、语言列表、平台和 `userAgentMetadata`；`Emulation.setTouchEmulationEnabled` 支持 `enabled`/`maxTouchPoints`；`Emulation.clearDeviceMetricsOverride` 仅 `{}`；`pierce`/`nodeId` 禁止），参数 ≤16 KiB，结果 ≤256 KiB；节点查询使用 `selector`，适配器在同一次调用内按需启用 DOM/CSS/Performance 并重新解析节点；UA、触摸和视口/屏幕三组模拟按运行时实际 target 分别保存与重放，`handoff` 时对当前 target 的已设置组件逐项 best-effort 清除（某项失败仍继续其余组件且不阻断交接） |
| `file_upload` | `file_upload` | 将 `local_path`（必须位于 `upload_roots` 内的普通文件）经独立暂存副本交给页面文件输入（`selector`/`ref`）；受 `max_upload_bytes` 限制；禁止目录/符号链接逃逸/越界路径 |
| `file_download` | `file_download` | 触发浏览器下载（`url` 或 `selector`/`ref`），写入 `download_root/<session_id>/`；每请求独立暂存，成功且未取消且交付前权限仍有效才原子交付；受 `max_download_file_bytes`、`max_download_session_bytes` 限制；失败/取消返回 `delivered=false`、`underlying_transfer`、`request_canceled` |
| `frp_access_info`（凭据字段） | `frp_credentials` | 此工具本身是 `read` 核心工具（默认可见）；`frp_credentials` 仅决定是否返回明文接入 Token 与完整 `config_toml`。未授予时仍返回地址/端口/TLS/认证方式等可生成配置的元数据，Token 为 `null`，TOML 中 `auth.token = "<restricted>"`。权限变更下次调用立即生效 |
## CDP 白名单（13 个方法；`Network.getCookies` 已移除）

| 方法 | 允许参数 | 说明 |
| --- | --- | --- |
| `Browser.getVersion` | `{}` | 浏览器版本 |
| `Page.getLayoutMetrics` | `{}` | 布局指标 |
| `Page.getNavigationHistory` | `{}` | 导航历史 |
| `DOM.getDocument` | `depth?`（0..10） | DOM 树 |
| `DOM.describeNode` | `selector`（必填）, `depth?` | 节点描述（selector 在调用内解析为 nodeId） |
| `DOM.getBoxModel` | `selector`（必填） | 盒模型 |
| `CSS.getComputedStyleForNode` | `selector`（必填） | 计算样式 |
| `Performance.getMetrics` | `{}` | 性能指标 |
| `Runtime.getHeapUsage` | `{}` | 堆使用 |
| `Emulation.setDeviceMetricsOverride` | `width`、`height`（整数 1..4096）、`deviceScaleFactor`（number，(0,4]）、`mobile`（bool）必填；可选成对 `screenWidth`/`screenHeight`（整数 1..4096）、`screenOrientation`（`{type, angle}`，类型与角度必须匹配：portraitPrimary/0、portraitSecondary/180、landscapePrimary/90、landscapeSecondary/270，且横竖屏需与宽高/屏幕尺寸一致）；禁止额外字段 | 模拟当前标签页设备视口、屏幕尺寸与方向（宽高、像素比、移动端模式、screen/avail、orientation） |
| `Emulation.clearDeviceMetricsOverride` | `{}` | 清除当前标签页视口/屏幕模拟（未设置时也为成功） |
| `Network.setUserAgentOverride` | `userAgent`（string 必填；非空 1..1024 字符，允许只传 UA；空字符串时不得携带其他字段并作为重置）；可选 `acceptLanguage`（纯语言列表，逗号分隔，不允许 `q` 权重/控制字符，≤256 字符）、`platform`（1..64 字符）、`userAgentMetadata`（严格字段校验：`brands`、`platform`、`platformVersion`、`architecture`、`model`、`mobile` 必填；`fullVersionList`、`bitness`、`wow64`、`formFactors` 可选，禁止额外字段） | 设置当前标签页 UA、语言、平台与 Client Hints；只传 UA 时 `navigator.userAgentData` 会按运行时行为变为空，需要一致 Client Hints 时同时传完整 metadata；空 UA 恢复默认 |
| `Emulation.setTouchEmulationEnabled` | `enabled`（bool 必填）；`enabled=true` 时 `maxTouchPoints` 必填（整数 1..10）；禁止额外字段 | 开关页面触摸模拟（`navigator.maxTouchPoints`、`pointer: coarse`/`hover: none`、导航/刷新后的 touch 能力）；不开放 `setEmitTouchEventsForMouse` 或 `Input.*` |

- UA、触摸和视口/屏幕三组模拟按运行时解析出的实际 target id（默认活动标签与随后显式 `tab_select` 同一物理标签得到同一 target id）分别保存，仅作用于设置时的那个 target，不会跨标签页传播；ego-browser 每轮（每次 CLI 调用）结束会重置 CDP/Network override，服务端会在后续页面操作前于同一轮内仅当实际当前 target 匹配时按 UA → 触摸 → 视口顺序自动重放，因此模拟跨工具调用保持有效。切换到其他标签时不会把原标签设置套用过去，也不会清除原标签记录；切回原标签后会继续重放。
- 各组件可独立清除：`Emulation.clearDeviceMetricsOverride` 只清除 metrics/屏幕/方向；`Network.setUserAgentOverride {"userAgent":""}` 只重置 UA/Client Hints；`Emulation.setTouchEmulationEnabled {"enabled":false}` 只关闭触摸。显式清除只影响当前实际 target，不影响其他标签。
- `handoff` 时若当前实际 target 由**本会话**设置了任一模拟组件，服务端会先对该 target 逐项 best-effort 尝试清除全部已设置组件（某项失败仍继续尝试其余组件），不阻断交接；无论某项是否失败都丢弃该 target 的重放记录以免恢复后重新应用，其他标签记录保留。非本会话设置或当前实际 target 未被本会话设置的模拟不会在交接时被清除。
- 参数校验失败（缺字段/越界/非整数/类型错误/额外字段/非法语言或方向组合）返回 `cdp_params_invalid`，不触达运行时。

其他任何 CDP 方法（含大小写/空白变体、`DOM.querySelector`、`Emulation.setUserAgentOverride`、`Emulation.setEmitTouchEventsForMouse`、`Input.*`、`Network.setExtraHTTPHeaders` 等）返回 `cdp_command_not_allowed`。

## 文件与路径规则摘要

- 上传：`upload_roots` 为空 → `file_roots_not_configured`；根不存在 → `file_root_unavailable`；`local_path` 经 `EvalSymlinks` 后必须位于真实根目录内（否则 `file_outside_allowed_dir`）；仅普通文件（`file_not_regular`）；超过 `max_upload_bytes` → `file_too_large`；暂存文件 0600 且调用后清理。
- 下载：文件名按平台保留名/非法字符/路径分隔符/`..`/长度净化并可重名去重；仅交付到 `download_root/<session_id>/`；每会话配额超限返回 `file_download_limit_exceeded`；取消/迟到写入即使落盘也不交付并清理暂存。
- 所有文件/目录设置由桌面“监听与数据”或 `settings.update` 保存后，**下一次调用**即生效（含排队请求在获得会话锁后重新读取配置）。

## 会话状态与快照规则

- 写操作（navigate/click/fill/tab_*/handoff/resume）会使旧 `snapshot_id` 失效；ref 操作必须携带当前 `snapshot_id`（`stale_snapshot_ref`/`snapshot_required`）。
- `waiting_user`/`domain_blocked`/`closed`/`revoked`/`interrupted` 状态按 `session_*` 错误拒绝（`session_close` 在等待/阻断态可用；`session_interrupted` 需桌面端恢复）。
- 全局暂停或 Key 撤销/禁用/权限收回会取消在途调用；排队调用获得锁后重新鉴权。
