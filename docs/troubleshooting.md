# 故障排查（内部测试包）

## 1. 安装与启动

| 现象 | 排查/处理 |
| --- | --- |
| macOS 提示应用已损坏/无法验证开发者 | 未签名内部包：右键“打开”，或 `xattr -dr com.apple.quarantine /Applications/EgoLiteMCP.app`（仅内部测试机；不要对外分发） |
| Windows SmartScreen 拦截 | “更多信息 → 仍要运行”，或 `Unblock-File .\EgoLiteMCP.exe`（未签名内部包） |
| 启动即退出，日志 `another EgoLite MCP desktop instance is already running (pid …)` | 已有实例持有 PID 锁（`EGOMCP_DATA_DIR/desktop.lock` 或临时目录 `ego-lite-mcp-desktop.lock`）。关闭旧实例；若旧进程已被强杀，锁文件会在下次启动时按死 PID 自动回收 |
| 界面显示 `sidecar: 已停止（…）` | 查看启动日志/sidecar stderr；点击“重新启动服务”会以保存的配置启动新 sidecar 并重新加载状态。仍失败时检查内嵌 `egomcp` 是否存在/可执行 |
| 找不到内嵌 Go 服务 | 安装目录应包含：macOS `EgoLiteMCP.app/Contents/Resources/egomcp`；Windows `EgoLiteMCP.exe` 同目录 `egomcp.exe`。运行 `EgoLiteMCP --print-resolution` 查看解析结果（`sidecar=... sidecar_source=...`），或 `egosmoke` 检查同目录 sidecar |
| 找不到本机 ego-browser | `EgoLiteMCP --print-resolution` 查看 `ego_browser_found/ego_browser_source`；可设置 `EGOMCP_EGO_BROWSER_PATH`（macOS Finder 启动可 `launchctl setenv EGOMCP_EGO_BROWSER_PATH /path/to/ego-browser`；Windows `setx`），或把 `ego-browser` 放入 PATH/常见安装位置（见 `docs/remote-access.md` 与安装包 README） |
| Doctor 报版本/指南不兼容 | 概览→运行 Doctor：查看 CLI 版本、磁盘 app 版本与 `skill` 版本；要求指南 ≥ `2.3.0`，CLI 需支持 `profiles()`/`createTaskSpace({profileId})` 等（当前验证版本 0.6.5.30 / 指南 v2.3.1） |
| 无法创建 Key：`profile_not_found`/`profile_ambiguous`/`upstream_unavailable` | `profiles.list` 读取运行时 Profile；确认 ego-browser 运行/路径正确；绑定请使用运行时 Profile ID（如 `Default`）。同名显示名歧义需显式改绑 ID |
| 新建 Profile 提示「当前 ego-lite 不支持创建 Profile」 | 运行时缺少 `createProfile`（ego-lite < 0.6.4.22）；升级 ego-lite，或先在 ego-lite 中手动创建后点击「刷新 Profile 列表」 |
| 单实例锁文件残留 | 正常退出自动删除；`kill -9` 后残留锁含已死 PID，下次启动自动回收。如仍异常可检查 `EGOMCP_DESKTOP_LOCK`/`EGOMCP_DATA_DIR` 权限 |

## 2. 网络与 MCP 接入

| 现象 | 处理 |
| --- | --- |
| MCP HTTP 401 | 缺少/错误 `Authorization: Bearer <token>`；token 只显示一次，丢失需轮换 Key |
| HTTP 403 `key_disabled` / `key_revoked` / `service_paused` | 管理端启用/换 Key 或恢复全局暂停；暂停会取消在途调用 |
| HTTP 403 `host_not_allowed` / `origin_not_allowed` | 反向代理域名加入 `allowed_hosts`；浏览器 Origin 加入 `allowed_origins` |
| 设置保存报 `listen_failed` | 端口被占用/无权限；旧监听与旧配置保持不变（原子回滚）。改端口或释放占用后重试 |
| 设置保存报 `plaintext_remote_forbidden` / `reverse_proxy_requires_loopback` | `loopback` 只能监听回环；`reverse_proxy` 必须监听回环；`dev_plaintext` 非回环需确认 `dev_allow_plaintext_remote=true` |
| 设置保存报 `external_url_required` / `invalid_external_url` | `reverse_proxy` 模式必须填写 HTTPS 外部接入 URL（如 `https://mcp.example.test/mcp`）；非空 `external_url` 必须是带主机的 http(s) URL |
| 2026-07-28 请求 400/406 | 检查 `MCP-Protocol-Version: 2026-07-28`、`Mcp-Method`、`Mcp-Name`（tools/call）、`params._meta` 的协议版本与 clientCapabilities；或使用支持 Streamable HTTP 的客户端 SDK |
| SSE 响应不返回/超时 | 反向代理需 `proxy_buffering off`、`X-Accel-Buffering: no`、HTTP/1.1、读写超时 ≥120s（见 `docs/remote-access.md`） |
| 非回环无法访问 | 检查 `network_mode`、防火墙/安全组、监听地址是否为可达网卡 IP、代理是否绑定正确 |
| 旧版 stateful 会话频繁失效 | 检查 `mcp_session_idle_minutes`（默认 30）；`Mcp-Session-Id` 需在后续请求携带；DELETE 关闭会话 |

## 3. 会话、工具与权限

| 错误码/现象 | 处理 |
| --- | --- |
| `session_handed_off` | 会话等待用户；Agent 调 `resume_request`，用户在管理端打开审批确认框并显式“授权恢复”；之后必须重新 `snapshot` |
| `approval_expired` / `approval_already_decided` | 审批过期或已决定/取消（如远程关闭会话、撤销 Key 会取消待审批）；重新 `resume_request` 或新建会话 |
| `snapshot_required` / `stale_snapshot_ref` | 恢复或写操作后旧快照失效；重新调用 `snapshot` 并使用新 `snapshot_id` 的 ref |
| `session_closed` / `session_revoked` / `session_interrupted` | 会话终态或 sidecar 重启后中断；中断会话由桌面端显式恢复（不自动重放旧调用） |
| `advanced_disabled` | Key 未开启对应高级能力；在管理端权限编辑中勾选风险确认后保存并重新 `tools/list` |
| `permission_denied` | Key 缺少对应 scope（session/read/action/batch/handoff） |
| `domain_not_allowed` / `domain_blocked` | 目标主机不在 `allowed_domains`；`domain_blocked` 会话仅可 `session_close`。注意域名规则不拦截 iframe/子资源/脚本请求 |
| `tab_target_invalid` | 选中的标签已关闭/失效；用 `tabs_list` 重新获取 `targetId` 后 `tab_select` |
| `screenshot_read_failed` / `screenshot_too_large` / `screenshot_storage_disabled` | 运行时未返回可读 PNG 路径/数据、超过 10 MiB，或截图策略为 `none`；在“监听与数据”检查 `screenshot_storage` |
| `file_roots_not_configured` / `file_root_unavailable` / `file_outside_allowed_dir` / `file_too_large` | 检查上传/下载根目录设置、目录是否存在、绝对路径与大小上限；保存后下一次调用即生效 |
| `file_download_limit_exceeded` / `file_download_failed` | 超过每会话下载配额，或运行时未产生可交付文件；查看 `delivered`/`underlying_transfer` 字段与审计摘要 |
| `upstream_unavailable` / `upstream_timeout` / `upstream_error` | 本机 ego-lite 未运行/崩溃/超时；确认 ego-browser 可用并重启 sidecar；超时会清理子进程树 |

## 4. 审计、截图与数据

| 现象 | 处理 |
| --- | --- |
| 历史筛选/翻页为空 | 清空筛选条件后查询；游标分页使用上一页/下一页按钮（保存游标栈）；IPC 事件行 `mcp_method=ipc` 可与 `/mcp` 请求区分 |
| 审计中看不到页面正文/填写值/表达式 | 设计如此：fill 仅长度、page_evaluate 仅表达式/结果哈希、snapshot 仅长度、extract 仅条目数、错误仅 `error_code`；不得依赖审计还原页面内容 |
| 截图预览失败 | 截图已过期/被保留期清理/会话关闭已清缓存（session_cache）；`persistent` 关闭后仍可读，`none` 不保存；确认 `screenshot_id` 属于选中记录 |
| AI 只拿到 `screenshot_id`、看不到截图 | 确认客户端支持 MCP `image` 内容块；`screenshot` 工具会直接返回真实 PNG（`batch_steps` 内的 screenshot 仅返回 id，需单独调用 `screenshot`）；不要用页面脚本重绘截图 |
| 历史/截图未按保留期清理 | 保留期清理按 `retention_days`（1..365）在后台周期执行；可重启或等待周期；检查系统时间与数据目录权限 |
| 数据目录位置/重置 | 默认 per-OS 数据目录；用 `EGOMCP_DATA_DIR` 或 `egomcp --data-dir` 指定隔离目录（内部验收应使用隔离目录）。删除数据目录会重置 Key/设置/审计/截图 |
| Windows 防火墙提示 | 首次监听非回环地址时允许专用网络访问；仅回环模式不触发外部入站 |

## 5. 冒烟与复现

```bash
# 仓库内自检（需要 bin/egomcp、bin/egosmoke、测试夹具或本机 ego-browser）
scripts/smoke-sidecar.sh --dir bin --ego-browser bin/fakeego

# 已安装 macOS 包自检（复制到独立安装目录 + --print-resolution + egosmoke）
scripts/smoke-sidecar.sh --app /Applications/EgoLiteMCP.app --ego-browser "$(command -v ego-browser)"

# Windows PowerShell
pwsh -File scripts\smoke-sidecar.ps1 -Dir .\EgoLiteMCP -EgoBrowser .\fakeego.exe
```

`egosmoke` 退出码 0 且输出 `ALL PASS (egosmoke)` 表示：sidecar 启动、IPC status/profiles/key 创建、`/mcp` 2026-07-28 `tools/list`（18 核心工具）、`tools/call session_list`、错误 token 401、撤销 Key 后 401/403、`system.shutdown` 干净退出均通过；临时数据目录自动删除。
