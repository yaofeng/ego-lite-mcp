# 工具矩阵（22 个 MCP 工具）

默认 Key（核心 scopes 全开、四项高级能力关闭）暴露 18 个核心工具；开启对应高级能力后 `tools/list` 增加相应工具，全开为 22 个。`tools/call` 前按最新 Key 权限校验（批量步骤逐步重校验）。

## 核心工具（18）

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
| `screenshot` | `read` | read | 截图并存入截图存储；返回 `screenshot_id`、`mime`、`size_bytes`、`storage_mode`；禁用时 `screenshot_storage_disabled` |
| `batch_steps` | `batch` | batch | 1..20 步核心工具批处理，仅允许 `navigate`/`click`/`fill`/`wait_for`/`extract`/`screenshot`；每步逐步鉴权，记录 `audit_steps`；`stop_on_error` 默认 true，后续步记 `skipped` |
| `handoff` | `handoff` | action | 把控制权交给用户（会话 `waiting_user`），阻断 Agent 工具调用；重复调用幂等 |
| `resume_request` | `handoff` | action | 在 `waiting_user` 创建/返回待处理恢复审批；**永不接管**；用户需在管理端显式批准 |

## 高级工具（4，默认关闭，需 `advanced_ack` 开启）

| 工具 | 高级能力 | 说明 / 限制 |
| --- | --- | --- |
| `page_evaluate` | `page_script` | 执行 `expression`（字符串表达式；运行时按单参数调用），可选 `await_promise`；超时 10s，结果 >256 KiB 返回 `result_too_large`；审计仅表达式 hash/长度与结果 hash/字节数 |
| `cdp_command` | `cdp` | 调用白名单 CDP 方法；`params` 仅允许该方法声明的字段（`selector` 1..512 字符、`depth` 0..10；`pierce`/`nodeId` 禁止），参数 ≤16 KiB，结果 ≤256 KiB；节点查询使用 `selector`，适配器在同一次调用内按需启用 DOM/CSS/Performance 并重新解析节点 |
| `file_upload` | `file_upload` | 将 `local_path`（必须位于 `upload_roots` 内的普通文件）经独立暂存副本交给页面文件输入（`selector`/`ref`）；受 `max_upload_bytes` 限制；禁止目录/符号链接逃逸/越界路径 |
| `file_download` | `file_download` | 触发浏览器下载（`url` 或 `selector`/`ref`），写入 `download_root/<session_id>/`；每请求独立暂存，成功且未取消且交付前权限仍有效才原子交付；受 `max_download_file_bytes`、`max_download_session_bytes` 限制；失败/取消返回 `delivered=false`、`underlying_transfer`、`request_canceled` |

## CDP 白名单（9 个方法；`Network.getCookies` 已移除）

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

其他任何 CDP 方法（含大小写/空白变体、`DOM.querySelector`、`Network.*` 等）返回 `cdp_command_not_allowed`。

## 文件与路径规则摘要

- 上传：`upload_roots` 为空 → `file_roots_not_configured`；根不存在 → `file_root_unavailable`；`local_path` 经 `EvalSymlinks` 后必须位于真实根目录内（否则 `file_outside_allowed_dir`）；仅普通文件（`file_not_regular`）；超过 `max_upload_bytes` → `file_too_large`；暂存文件 0600 且调用后清理。
- 下载：文件名按平台保留名/非法字符/路径分隔符/`..`/长度净化并可重名去重；仅交付到 `download_root/<session_id>/`；每会话配额超限返回 `file_download_limit_exceeded`；取消/迟到写入即使落盘也不交付并清理暂存。
- 所有文件/目录设置由桌面“监听与数据”或 `settings.update` 保存后，**下一次调用**即生效（含排队请求在获得会话锁后重新读取配置）。

## 会话状态与快照规则

- 写操作（navigate/click/fill/tab_*/handoff/resume）会使旧 `snapshot_id` 失效；ref 操作必须携带当前 `snapshot_id`（`stale_snapshot_ref`/`snapshot_required`）。
- `waiting_user`/`domain_blocked`/`closed`/`revoked`/`interrupted` 状态按 `session_*` 错误拒绝（`session_close` 在等待/阻断态可用；`session_interrupted` 需桌面端恢复）。
- 全局暂停或 Key 撤销/禁用/权限收回会取消在途调用；排队调用获得锁后重新鉴权。
