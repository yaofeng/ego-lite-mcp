# EgoLite MCP

EgoLite MCP 是一个面向 **Harness（自动化测试 Agent / 编码 Agent）** 的远程 MCP 服务：把本机 ego-lite 浏览器能力封装为 Streamable HTTP MCP 端点，让 Harness 能够驱动真实浏览器完成 **BS（Browser/Server）系统的端到端测试**；同时内嵌 frps 内网穿透能力，让 Harness 在测试环境处于内网、无法直达时，通过 MCP 获取接入信息并在需要时暴露端口。

项目包含两部分：

- **Go sidecar（`egomcp`）**：MCP Streamable HTTP 服务、会话/权限/审计控制面、ego-browser 适配器，以及内嵌的官方 frps 服务端。
- **桌面管理端（`EgoLiteMCP`）**：macOS / Windows GPUI 图形化管理工具，提供概览、API Key、监听与权限、内网穿透、活动历史与会话五个工作区，并负责启动和守护 sidecar。

> 面向接入者的主线就是本文档。历史里程碑、Task 验收进度与内部打包记录已移至 [docs/project-status.md](docs/project-status.md)。

## 目录

- [核心能力与边界](#核心能力与边界)
- [架构与工作方式](#架构与工作方式)
- [快速开始](#快速开始)
- [功能详解](#功能详解)
- [MCP 工具参考](#mcp-工具参考)
- [配置项与命令](#配置项与命令)
- [Harness 最佳实践与提示词示例](#harness-最佳实践与提示词示例)
- [能力边界与注意事项](#能力边界与注意事项)
- [文档索引](#文档索引)

## 核心能力与边界

- **真实浏览器 E2E 测试**：Harness 通过 MCP 工具在 ego-lite 浏览器中完成会话创建、导航、快照、点击、填写、等待、文本/链接/表格提取、截图、多标签管理、批量步骤；页面运行在真实浏览器环境，可复用本机 ego-lite Profile 的登录态。
- **可选高级能力**：按 API Key 显式授权后，可使用页面脚本求值（`page_evaluate`）、白名单 CDP 查询与移动设备模拟（`cdp_command`，13 个白名单方法）、受限文件上传（`file_upload`）与下载（`file_download`）。
- **内置安全治理**：API Key → 运行时 Profile → Task Space 会话隔离；Key 级 scopes 与高级能力开关；`allowed_domains` 域名白名单；脱敏审计与保留期；全局暂停；人工接管审批。
- **内网穿透**：桌面端可配置并启停内嵌官方 frps（`fatedier/frp v0.72.1`，默认关闭）；MCP 工具 `frp_access_info` 返回已生效的接入地址、允许端口范围、认证/TLS 参数与可直接使用的 frpc TOML 配置（明文 Token 需 Key 具备 `frp_credentials` 高级能力）。Harness 可据此在测试环境启动 frpc，按需把内网服务端口暴露给 ego-lite 浏览器访问。
- **桌面端管理**：配置监听、创建/轮换/撤销 Key、管理 frps 与接入地址、查看实时请求记录/截图/会话、显式审批用户接管恢复。

**重要边界**：

- MCP 只负责返回 frps 接入信息与 frpc 配置，**不提供通过 MCP 创建/查询/删除 frp 代理的工具**；实际端口映射由运行在测试环境侧的 frpc 客户端完成（详见[内网穿透](#内网穿透内嵌-frps-与-frp_access_info)与[按需暴露端口示例](#示例提示词-3按需暴露测试环境端口内网穿透)）。
- Task Space 只是浏览器任务空间隔离，**不是**操作系统/网络/身份安全边界；`allowed_domains` 也不拦截 iframe、子资源、脚本请求，不能当作网络沙箱使用。

## 架构与工作方式

```text
Harness / MCP Client（Claude Code、Codex 或其他 Streamable HTTP MCP 客户端）
        │  Streamable HTTP /mcp，Authorization: Bearer <API Key>
        ▼
  egomcp sidecar（本机 HTTP 服务，默认 127.0.0.1:38471）
   ├─ 会话状态机 / 权限策略 / 域名与文件规则 / 脱敏审计 / 截图存储
   ├─ 内嵌 frps（默认关闭，可选） ◄──── frpc 客户端（测试环境主机 / 内网服务）
   └─ ego-browser CLI 适配器 → 本机 ego-lite 浏览器（Task Space / 标签 / 页面）
        ▲
        │ 本地 NDJSON IPC（stdin/stdout）
  EgoLiteMCP 桌面管理端（macOS / Windows，GPUI）
```

- Harness 只与 `/mcp` 交互；桌面端通过 IPC 管理 sidecar 配置、Key、审批与 frp。
- 每个 MCP 会话对应一个 ego-lite Task Space（`egomcp-<session_id>`），由创建它的 Key 独占访问；关闭会话即结束 Task Space（`waiting_user` 状态下仅本地关闭）。
- 同一会话内工具调用串行执行，不同会话可并行；跨会话的页面内容互不可见。

## 快速开始

### 1. 启动桌面端

从 GitHub Releases 获取对应平台的未签名内部包（macOS `.zip`/`.dmg`、Windows `-windows-amd64.zip`），或参考[配置项与命令](#配置项与命令)从源码构建。Windows 另提供 Inno Setup 安装器 `EgoLiteMCP-Setup-<version>-windows-amd64.exe`：默认逐用户安装（无需管理员），创建开始菜单快捷方式、卸载程序和可选的桌面快捷方式。

```bash
# 查看安装目录解析结果（内嵌 sidecar 与本机 ego-browser 路径）
EgoLiteMCP --print-resolution
# 查看版本
EgoLiteMCP --version
```

桌面端启动时会自动定位：

- 内嵌 `egomcp`：`EGOMCP_BIN` → 可执行文件同目录 → macOS `.app/Contents/Resources/egomcp`（Windows 同目录 `egomcp.exe`）→ `PATH`；
- 本机 `ego-browser` CLI：`EGOMCP_EGO_BROWSER_PATH` → 应用同目录/资源目录 → `PATH` → 平台常见安装位置；解析结果通过 `EGOMCP_EGO_BROWSER_PATH` 传给 sidecar。

运行要求：本机已安装并登录 ego-lite / `ego-browser`（已实测 CLI 0.6.5.30、指南 v2.3.1，最低指南 `>=2.3.0`；创建 Profile 需 ego-lite ≥ 0.6.4.22）。关闭窗口后桌面端仍驻留托盘、sidecar 继续运行；从托盘「退出」或系统睡眠会中断服务。未签名内部包首次打开：macOS 右键「打开」或 `xattr -dr com.apple.quarantine /Applications/EgoLiteMCP.app`；Windows SmartScreen 选择「仍要运行」或 `Unblock-File .\EgoLiteMCP.exe`。

### 2. 配置监听与权限

打开桌面端「**监听与权限**」工作区：

- 默认监听 `127.0.0.1:38471`，默认 `network_mode=loopback`（仅本机回环）。
- 远程访问按需切换：
  - `reverse_proxy`：监听仍为回环，由本机 nginx/Caddy 终止 TLS；必须填写 HTTPS `external_url`（如 `https://mcp.example.internal/mcp`），并把反向代理域名加入 `allowed_hosts`（带浏览器 Origin 时加入 `allowed_origins`）。
  - `vpn`：可监听 VPN/内网网卡 IP，明文 HTTP，仅建议在可信 VPN 内使用。
  - `dev_plaintext`：高风险局域网明文开发模式，非回环必须显式勾选 `dev_allow_plaintext_remote=true`，仅限隔离测试网络。
- 保存后下一次请求即生效；绑定失败（如端口被占用）返回 `listen_failed` 并保留旧监听。
- 同一工作区还可配置保留期、截图策略、上传/下载根目录与大小上限、Host/Origin 白名单。反向代理与网络模式细节见 [docs/remote-access.md](docs/remote-access.md)。

### 3. 创建 API Key

打开桌面端「**API Key 与接入端**」工作区创建 Key：

- 绑定**运行时 Profile ID**（如 `Default`，不是显示名）；输入不存在的 Profile 时可确认调用 `profiles.create` 新建。
- 默认授予全部五个核心 scope：`session`、`read`、`action`、`batch`、`handoff`；默认暴露 **19 个核心工具**。
- 五项高级能力默认关闭，开启任一项必须勾选风险确认（`advanced_ack=true`）；开启后重新 `tools/list` 会看到对应的 4 个高级工具（总 23 个）以及 `frp_access_info` 的凭据字段。
- 可选 `allowed_domains` 约束可访问域名；secret 形如 `egomcp_<id>_<secret>`，**仅在创建/轮换时显示一次**，丢失需轮换。
- 支持禁用/启用、轮换 secret、撤销 Key、编辑权限；变更在下一次 MCP 调用立即生效（已排队调用会重新鉴权）。

### 4. 让 Harness 连接 MCP

把 MCP 客户端配置为 **Streamable HTTP**（不要配置成 stdio 或 `command` 启动 `egomcp`）：

- **URL**：`http://127.0.0.1:38471/mcp`（默认），或设置 `external_url` / 反向代理后的 `https://<proxy-host>/mcp`。
- **认证**：`Authorization: Bearer <TOKEN>`；不要将真实 token 提交到仓库或写进提示词。
- **协议**：支持 MCP `2026-07-28`（无状态，需携带 `MCP-Protocol-Version: 2026-07-28`、`Mcp-Method`、`tools/call` 的 `Mcp-Name`，以及 `params._meta` 中的 `io.modelcontextprotocol/protocolVersion` 与 `io.modelcontextprotocol/clientCapabilities`）与旧版有状态 `2025-11-25` / `2025-06-18` / `2025-03-26`（`Mcp-Session-Id`）。主流 SDK 与客户端会自动处理协议头。

**Claude Code**（实测 2.1.347，HTTP 直连与 HTTPS 反向代理均通过）：

```bash
# HTTP 直连（回环）
claude mcp add --scope user --transport http egolite http://127.0.0.1:38471/mcp \
  --header "Authorization: Bearer <TOKEN>"

# HTTPS 反向代理（自定义 CA 通过 NODE_EXTRA_CA_CERTS 注入）
claude mcp add --scope user --transport http egolite https://<proxy-host>/mcp \
  --header "Authorization: Bearer <TOKEN>"

claude mcp list        # 确认 Connected
```

**Codex**（实测 0.148.0-alpha.9 的 `codex mcp add` 写入 `bearer_token_env_var`；客户端直连已通过，模型驱动需已登录 OpenAI 的环境）：

```bash
export EGOLITE_TOKEN="<TOKEN>"
codex mcp add egolite --url http://127.0.0.1:38471/mcp --bearer-token-env-var EGOLITE_TOKEN
codex mcp list --json
```

完整客户端实测记录、自定义 CA 与常见接入错误见 [docs/clients.md](docs/clients.md)。

### 5. 验证接入

- 客户端连接后调用 `tools/list`：默认 Key 应返回 19 个核心工具（含 `frp_access_info`）；开启会新增工具的 4 项高级能力后为 23 个（`frp_credentials` 不增加工具数）。
- 调用 `session_create`（无参数）应返回 `session_id`、`space_id`、`space_name`、`profile`、`state`；`session_list` 可列出当前 Key 的非终态会话。
- 桌面端「概览」可查看 sidecar 状态与 Doctor 结果；「活动历史与会话」可看到每次 `/mcp` 请求的脱敏审计记录。
- 命令行冒烟：`egosmoke`（详见[配置项与命令](#配置项与命令)）。

## 功能详解

### 浏览器自动化与 E2E 会话

- **会话生命周期**：`session_create` 按 Key 绑定的 Profile 创建 Task Space；`session_list` 列出非终态会话；`session_close` 关闭会话并 `finish` Task Space（`waiting_user` 下仅本地关闭）。并发上限默认每 Key 4 个、全局 8 个，超限返回 `session_limit_reached`。
- **会话状态**：`active`（Agent 控制）、`waiting_user`（等待用户接管）、`domain_blocked`（越域阻断）、`interrupted`（sidecar 重启后中断，不自动重放）、`closed` / `revoked`（终态）。
- **导航与读取**：`navigate` 导航当前选中标签（受 `allowed_domains` 校验）；`page_info` 返回当前 URL/标题/状态；`snapshot` 返回页面快照文本与 `snapshot_id`。
- **定位与操作**：`click` / `fill` 支持 CSS `selector` 或快照 `ref`（如 `@3` 或 `[ref=3, loc=...]` 中的定位）。使用 `ref` 时必须同时携带**当前** `snapshot_id`；任何写操作（`navigate`/`click`/`fill`/标签操作/`handoff`/恢复）都会使旧快照失效，需重新 `snapshot`，否则返回 `stale_snapshot_ref` 或 `snapshot_required`。
- **等待与提取**：`wait_for` 支持 `selector`、`text`、`url_contains`、`load_state`（`load`/`domcontentloaded`/`networkidle`），`timeout_ms` 最大 30000；`extract` 支持 `mode=text|links|table`、可选 `selector` 与游标分页（`cursor`/`limit` 1..200，默认 50）。
- **多标签**：`tabs_list`、`tab_new`、`tab_select`、`tab_close`。新标签成为会话选中目标；`tab_select` 可按 `targetId`/`id`/`label` 切换并持久化选中目标；失效目标返回 `tab_target_invalid`。
- **截图**：`screenshot` 支持 `full_page` 与 `selector`，返回 `screenshot_id`、`mime`、`size_bytes`、`storage_mode`，并在 MCP `content` 中附带真实 PNG 的 `image` 内容块（base64，`mimeType=image/png`），AI 可直接查看；`batch_steps` 内的 `screenshot` 仍只返回 `screenshot_id`。`screenshot_storage` 为 `session_cache`（默认，仅内存，单张 10 MiB、缓存总 32 MiB，会话关闭清空）、`persistent`（写入数据目录 `screenshots/`，按保留期清理）或 `none`（禁用，返回 `screenshot_storage_disabled`）。
- **批量步骤**：`batch_steps` 一次执行 1..20 步，仅允许 `navigate`/`click`/`fill`/`wait_for`/`extract`/`screenshot`；步骤内不能使用 `ref`/`snapshot_id`；`stop_on_error` 默认 `true`（失败后剩余步骤记为 `skipped`）；每步执行前重新鉴权并复核域名；每个子步骤单独记录审计。

### 接管与人工审批（handoff / resume_request）

- Agent 调用 `handoff` 将控制权交给用户，会话进入 `waiting_user`；此后页面操作工具返回 `session_handed_off`（`session_close`、`handoff`、`resume_request` 仍可调用，`handoff` 重复调用幂等）。
- `resume_request` 仅在 `waiting_user` 状态可用（否则 `not_waiting_user`）：创建或返回当前待处理审批（默认 TTL 120 秒，`handoff_approval_ttl_seconds` 可配），**不会自动接管**。
- 只有用户在桌面端「活动历史与会话」中打开授权确认框并显式点击「授权并继续」（或本地 IPC `approvals.decide`）才会执行接管；任何 sidecar 事件都不会自动批准或拒绝。
- 批准后会话恢复 `active` 且 `fresh_read_required=true`：恢复后只能先调用 `snapshot`（或 `page_info`），其他浏览器工具会返回 `snapshot_required`；旧快照一律失效。拒绝或过期后会话保持 `waiting_user`，可重新 `resume_request`。

### 权限模型与高级能力

- **Key / Profile / Space**：每个 Key 绑定一个运行时 Profile ID；会话只能由创建它的 Key 访问（否则 `session_forbidden`）；Key 撤销或禁用会取消其会话与在途调用。绑定同一 Profile 的不同 Key 共享同一 ego-lite 登录态/Cookie/扩展环境；需要更强隔离时使用不同 Profile 或不同本机用户。
- **核心 scope（5 个）**：`session`、`read`、`action`、`batch`、`handoff`（默认新 Key 全开）。
- **高级能力（5 个，默认关闭，开启需 `advanced_ack=true`）**：
  - `page_script` → `page_evaluate`：执行页面表达式/脚本，10 秒超时，结果 >256 KiB 返回 `result_too_large`；审计仅存表达式哈希/长度与结果哈希/字节数。
  - `cdp` → `cdp_command`：仅允许 13 个白名单 CDP 方法（9 个查询方法 + 设备视口/屏幕方向、UA/Client Hints 与触摸模拟方法），参数 ≤16 KiB、结果 ≤256 KiB；交接（`handoff`）时若当前标签页由本会话设置了模拟，会逐项 best-effort 清除全部组件，某项失败仍继续清理其余组件且不阻断交接。
  - `file_upload` → `file_upload`：仅允许 `upload_roots` 内的普通文件，每次调用复制为独立暂存副本（0600）并在调用后清理。
  - `file_download` → `file_download`：只交付到 `download_root/<session_id>/`，每次请求独立暂存；成功、未取消且交付前权限仍有效才原子交付。
  - `frp_credentials`：不解锁新工具，只决定核心读工具 `frp_access_info` 是否返回明文接入 Token 与完整 `config_toml`。
- 权限变更在下一次调用生效，包括排队中的调用与 `batch_steps` 的后续步骤。
- 所有工具参数互斥/必填约束由严格 JSON Schema 校验（`additionalProperties:false`），不合法参数返回 `invalid_params`。

### 域名、文件与审计

- **`allowed_domains`**：为空表示不限制；条目支持精确主机名、IP 或 `*.example.com`（仅匹配子域，不含 apex；通配不能用于 IP）；主机名会做小写与 IDNA 规范化；拒绝端口/路径/凭据/空白。
- **强制点**：`navigate`、`tab_new` 的 URL、`file_download` 的 URL、`batch_steps` 内导航，以及每次动作后、读取前对全部标签 URL 的复核。越域当次返回 `domain_not_allowed` 并进入 `domain_blocked`，后续调用在触达运行时前被拒且不返回页面内容，仅 `session_close` 可用。新会话初始占位页（`chrome://newtab/`、`about:blank`）在校验时跳过。
- **边界**：域名规则不拦截 iframe 子导航、子资源（图片/脚本/XHR/fetch/WebSocket）、Service Worker 或页面脚本发起的请求。
- **文件规则**：
  - 上传：`upload_roots` 为空 → `file_roots_not_configured`；`local_path` 经符号链接解析后必须位于真实根目录内（否则 `file_outside_allowed_dir`）；仅普通文件；超过 `max_upload_bytes` 返回 `file_too_large`。
  - 下载：文件名按平台非法字符/保留名/路径分隔符/`..`/长度净化并去重；只交付到 `download_root/<session_id>/`；受 `max_download_file_bytes` 与 `max_download_session_bytes` 限制（超限 `file_download_limit_exceeded`）；失败/取消/迟到写入不交付，并在结构化结果中返回 `delivered`、`underlying_transfer`、`request_canceled`。
  - 文件根目录与上限设置保存后下一次调用生效。
- **审计与脱敏**：
  - 每次 `/mcp` HTTP 请求记录一条审计（含失败/401/403/策略拒绝）；`batch_steps` 每个子步骤另记一条 `audit_steps`。
  - 参数脱敏：`fill` 的 `value` 只存长度；`page_evaluate` 只存表达式 SHA-256 与长度；`cdp_command` 只存方法名、参数键与字节数；`file_upload` 只存文件名与定位信息；URL 去掉 query/fragment 值；`batch_steps` 按子工具分别脱敏；所有字段清洗 `egomcp_…` / `egofrp_…` token 模式并限制 8 KiB。
  - 结果摘要按工具白名单保存（快照只存 ID/长度、求值只存哈希/字节数、提取只存条目数/游标、批量只存计数与错误码等），不保存页面正文、填写值、求值结果、提取内容或错误原文。
  - `retention_days` 默认 30（1..365）控制审计行与持久截图清理。
- **全局暂停**：桌面端「全局暂停」或 IPC `system.pause` 后，新调用返回 403 `service_paused`，在途调用被取消；恢复后继续。

### 远程接入与协议

| `network_mode` | 允许监听地址 | 传输 | 风险 | 适用场景 |
| --- | --- | --- | --- | --- |
| `loopback`（默认） | 仅回环 IP（`127.0.0.1` / `::1`） | HTTP | 低 | 同机 Harness，或配合本机 HTTPS 反向代理 |
| `reverse_proxy` | 必须回环 IP | HTTP（代理终止 TLS） | 中 | 推荐的远程接入方式；`external_url` 必填且为 HTTPS |
| `vpn` | 回环或非回环 IP | 明文 HTTP | 中 | 仅在可信 VPN/内网内使用，建议叠加 TLS 代理 |
| `dev_plaintext` | 非回环需 `dev_allow_plaintext_remote=true` | 明文 HTTP | 高 | 仅隔离开发测试；禁止生产使用 |

- 服务不内置 TLS；跨主机访问必须经 VPN 或 HTTPS 反向代理。Host/Origin 校验：`Host` 白名单由监听地址、`127.0.0.1`/`localhost`/`[::1]`（同端口）及 `allowed_hosts` 组成；带 `Origin` 的浏览器请求必须匹配 `allowed_origins`，否则 403。请求体默认上限 1 MiB（`max_request_body_bytes`）。
- 反向代理需使用 HTTP/1.1、转发 `Authorization` / `MCP-Protocol-Version` / `Mcp-Method` / `Mcp-Name` / `Mcp-Session-Id` / `Content-Type` / `Accept`、关闭流式响应缓冲、读写超时 ≥120s；nginx/Caddy 示例见 [docs/remote-access.md](docs/remote-access.md)。
- **错误分层**：Key 级错误由 HTTP 返回 401/403（如 `unauthorized`/`invalid_api_key`/`key_disabled`/`key_revoked`/`service_paused`/`host_not_allowed`/`origin_not_allowed`）；工具级策略或执行错误保持 HTTP 200，MCP `tools/call` 结果 `isError=true`，`structuredContent.error_code` 给出机器可读错误码。

### 内网穿透（内嵌 frps 与 `frp_access_info`）

桌面端「**内网穿透**」工作区内嵌官方 frps（`github.com/fatedier/frp v0.72.1`，以 Go 库方式运行，默认关闭），并独立管理两类配置：

1. **frps 本机监听配置**（「服务端配置」tab）：
   - `listen_host` / `listen_port`：frpc 连接 frps 的本机监听地址/端口（默认 `127.0.0.1:7000`）；`listen_host` 必须是本机网卡上的明确 IP，拒绝 `0.0.0.0`/`::` 等通配地址；应用时校验该地址属于本机网卡。
   - `proxy_bind_host`：代理在 frps 侧监听的地址（默认同 `listen_host`；浏览器与 frps 同机时默认 `127.0.0.1` 即可被 ego-lite 访问）。
   - `allowed_ports`：允许映射的端口范围（应用时必填，如 `6000-6100` 或逗号分隔列表）；frps 只允许 frpc 在该范围内注册远端端口（`remotePort`）。
   - `http_port` / `https_port`：可选 HTTP/HTTPS 入口端口，0 表示关闭。
   - `tls_force`：仅允许 TLS 客户端连接，默认开启；生成的 frpc 配置恒包含 `transport.tls.enable = true`。
   - 接入 Token：独立于 MCP API Key（前缀 `egofrp_…`），桌面端生成后仅在一次性面板显示一次，可复制或关闭清除；桌面端状态/事件、日志与审计只出现脱敏值或 `token_configured`/`token_masked`（`frp_access_info` 仅向具备 `frp_credentials` 的 Key 返回明文，见下）。
2. **frpc 对外接入地址**（`external_addresses[]`）：可添加多条人工填写的 `host`/`port`（可选 `label`、`enabled`），与 frps 本机监听分开校验；只有已启用地址会出现在 `frp_access_info` 与生成的 frpc 配置中。

配置分**草稿（draft）**与**已生效（applied）**：保存草稿不会重启运行中的 frps；「校验并应用」会校验地址/端口范围/端口占用/地址冲突，失败时保留草稿与上次可用配置并返回字段级错误（如 `field: "listen_port"`）；运行中应用会重启 frps（需确认），启动失败可「恢复上次可用配置并启动」。状态卡与「接入服务」「客户端」tab 展示本次运行观察到的客户端与代理（含已断开记录），代理业务可达性统一标注「未检测」；frps 重启后离线记录清空。

**MCP 工具 `frp_access_info`**（核心 `read` 工具，无参数）：

- 基于**已生效配置**（不含草稿）返回：`ok`、`frps_status`、`frps_running`、`frps_version`、`address_count`、`listen_host`/`listen_port`、`proxy_bind_host`、`allowed_ports`、`http_port`/`https_port`、`access_addresses[]`（`id`/`label`/`host`/`port`/`address`）、`auth.method`/`auth.token`、`tls.{enabled,force}`，以及 `frpc.configs[]`（`address_id`/`label`/`server_addr`/`server_port`/`auth_method`/`auth_token`/`tls_enable`/`config_toml`）。
- **凭据隔离**：仅当 Key 具备 `frp_credentials` 高级能力时返回明文 `egofrp_…` Token 与完整 `config_toml`；否则 `auth.token`/`auth_token` 为 `null`，`config_toml` 中为 `auth.token = "<restricted>"`，并标 `credential_access=false`、`token_restricted=true`。每次调用重新读取最新权限，撤销后立即生效。
- 尚未应用配置时返回 `ok=false`、`code=frp_not_configured`；没有启用的接入地址、未强制 TLS 或缺少 Token 时通过 `warnings[]` 提示。
- **按需暴露端口的实际链路**：`frp_access_info` 提供的是 frps 接入信息与 frpc 基础 TOML（不包含 `[[proxies]]`）。Harness 需在测试环境主机上以返回的 `config_toml` 启动 frpc，并追加标准 frpc `[[proxies]]` 配置（`localPort` 指向内网服务、`remotePort` 取自 `allowed_ports`），这样 ego-lite 浏览器即可访问 `http://<proxy_bind_host>:<remotePort>`。MCP 本身没有创建/查询/删除代理或启停 frpc 的工具，代理注册与连接状态请在桌面端「内网穿透」查看，或直接用浏览器访问验证。

完整配置/安全契约与 IPC 方法见 [docs/frp-server.md](docs/frp-server.md)。

### 桌面管理端

侧栏包含五个工作区（简体中文界面，支持跟随系统/浅色/深色主题，偏好持久化到 `desktop-ui.json`）：

1. **概览**：sidecar 状态、版本、Doctor 检查、接入 URL、全局暂停/恢复、最近活动，以及 EgoLite MCP 与内网穿透（frps）双服务卡片；自动刷新。
2. **API Key 与接入端**：Profile 选择/新建，Key 列表与创建/禁用/启用/轮换/撤销/权限编辑，一次性 secret 展示，高级能力风险确认。
3. **监听与权限**：监听地址/端口、四种网络模式及风险提示、`external_url`、Host/Origin 白名单、保留期、截图策略、上传/下载根目录与大小上限；显示实际接入 URL 并可复制。
4. **内网穿透**：状态卡、接入服务 / 客户端 / 服务端配置三个 tab、草稿与已生效配置、一次性 Token、停止/重启/应用/恢复确认框。
5. **活动历史与会话**：请求记录筛选与详情（脱敏参数/结果摘要）、统计、截图预览、会话详情与审计、待审批授权确认框（显式点击、倒计时、过期不可提交）。

桌面端单实例运行（PID 锁），窗口关闭后驻留托盘；sidecar 异常退出时概览会提示并可「重新启动服务」。

## MCP 工具参考

默认 Key（核心 scopes 全开、高级能力全关）`tools/list` 返回 **19 个核心工具**；开启对应高级能力后增加 4 个高级工具，全开共 **23 个**。`frp_credentials` 不增加工具数，只解锁 `frp_access_info` 的凭据字段。除 `session_create`、`session_list`、`frp_access_info` 外，所有工具都需要 `browser_session_id` 参数。

### 核心工具（19）

| 工具 | Scope | 主要参数 | 说明 / 结果 |
| --- | --- | --- | --- |
| `session_create` | `session` | 无（`{}`） | 按 Key 绑定 Profile 创建 Task Space；返回 `session_id`/`space_id`/`space_name`/`profile`/`state` |
| `session_list` | `session` | 无（`{}`） | 列出当前 Key 的非终态会话 `sessions[]` |
| `session_close` | `session` | `browser_session_id` | 关闭会话并 `finish` Task Space（`waiting_user` 仅本地关闭）；同时取消待处理审批 |
| `navigate` | `action` | `browser_session_id`, `url` | 当前选中标签导航（受 `allowed_domains` 校验）；旧快照失效 |
| `page_info` | `read` | `browser_session_id` | 返回当前标签 URL/标题/会话状态；恢复后可直接调用 |
| `snapshot` | `read` | `browser_session_id`, 可选 `scope`（`full_page`/`viewport`/`subtree`）, `root` | 返回页面快照与 `snapshot_id`；ref 操作需携带当前 `snapshot_id` |
| `tabs_list` | `read` | `browser_session_id` | 列出标签（`active`/`label`/`targetId`/`title`/`url` 等） |
| `tab_new` | `action` | `browser_session_id`, 可选 `url` | 新建标签并导航到可选 URL；新标签成为会话选中目标 |
| `tab_select` | `action` | `browser_session_id`, `tab_id` | 按 `targetId`/`id`/`label` 切换标签并持久化选中目标；失效返回 `tab_target_invalid` |
| `tab_close` | `action` | `browser_session_id`, 可选 `tab_id` | 定向关闭指定标签；无 `tab_id` 时关闭当前选中/活动标签 |
| `click` | `action` | `browser_session_id`, `selector` 或 `ref`；`ref` 需 `snapshot_id`；可选 `timeout_ms`（0..60000） | 点击元素；写操作后旧快照失效 |
| `fill` | `action` | `browser_session_id`, `selector` 或 `ref`, `value`；`ref` 需 `snapshot_id`；可选 `submit`、`timeout_ms`（0..60000） | 填写输入框；`submit=true` 提交（回车）；审计只记录值长度 |
| `wait_for` | `read` | `browser_session_id`, `selector`/`text`/`url_contains`/`load_state`（`load`/`domcontentloaded`/`networkidle`）之一；可选 `timeout_ms`（0..30000，默认 30000） | 等待条件满足；等待结束时复核域名 |
| `extract` | `read` | `browser_session_id`, `mode`（`text`/`links`/`table`）；可选 `selector`、`cursor`、`limit`（1..200，默认 50） | 提取文本/链接/表格；返回 `items` 与可选 `next_cursor` |
| `screenshot` | `read` | `browser_session_id`, 可选 `full_page`, `selector` | 截图存入截图存储；返回 `screenshot_id`/`mime`/`size_bytes`/`storage_mode`，并以 MCP `image` 内容块返回真实 PNG（`batch_steps` 内仅返回 id） |
| `batch_steps` | `batch` | `browser_session_id`, `steps`（1..20 项 `{tool, args}`）；可选 `stop_on_error`（默认 true） | 仅允许 `navigate`/`click`/`fill`/`wait_for`/`extract`/`screenshot`；步骤不得使用 `ref`/`snapshot_id`；逐步鉴权与审计 |
| `handoff` | `handoff` | `browser_session_id`, 可选 `reason` | 把控制权交给用户（会话 `waiting_user`）；重复调用幂等 |
| `resume_request` | `handoff` | `browser_session_id`, 可选 `reason` | 仅在 `waiting_user` 创建/返回待处理恢复审批；**永不自动接管**；返回 `approval_id`/`status`/`expires_at`/`expires_in_seconds` |
| `frp_access_info` | `read` | 无（`{}`） | 返回已生效 frps 接入信息与 frpc 配置；Token/完整 TOML 需 `frp_credentials`；未应用配置返回 `ok=false, code=frp_not_configured` |

### 高级工具（4，需对应能力开关）

| 工具 | 高级能力 | 主要参数 | 说明 / 限制 |
| --- | --- | --- | --- |
| `page_evaluate` | `page_script` | `browser_session_id`, `expression`, 可选 `await_promise` | 执行单一字符串表达式；10 秒超时；结果 >256 KiB 返回 `result_too_large`；审计仅存哈希与字节数 |
| `cdp_command` | `cdp` | `browser_session_id`, `method`, 可选 `params` | 仅 13 个白名单方法；`params` 仅允许方法声明字段（`selector` 1..512 字符、`depth` 0..10；`Emulation.setDeviceMetricsOverride` 的 `width`/`height` 1..4096、`deviceScaleFactor` (0,4]、`mobile`，可选成对 `screenWidth`/`screenHeight` 与 `screenOrientation`；`Network.setUserAgentOverride` 的 UA/语言列表/平台/`userAgentMetadata`；`Emulation.setTouchEmulationEnabled` 的 `enabled`/`maxTouchPoints`；`Emulation.clearDeviceMetricsOverride` 仅 `{}`；其他字段如 `pierce`/`nodeId` 会被拒绝），参数 ≤16 KiB，结果 ≤256 KiB |
| `file_upload` | `file_upload` | `browser_session_id`, `local_path`, `selector` 或 `ref`（需 `snapshot_id`） | `local_path` 必须位于 `upload_roots` 内的普通文件；暂存副本 0600，调用后清理；受 `max_upload_bytes` 限制 |
| `file_download` | `file_download` | `browser_session_id`, `url` 或 `selector` 或 `ref`（需 `snapshot_id`）；可选 `timeout_ms`（0..120000） | 触发下载并交付到 `download_root/<session_id>/`；受单文件/会话配额限制；失败/取消返回 `delivered=false` |

**CDP 白名单（13 个方法）**：`Browser.getVersion`、`Page.getLayoutMetrics`、`Page.getNavigationHistory`、`DOM.getDocument`（可带 `depth`）、`DOM.describeNode`（`selector` 必填，可带 `depth`）、`DOM.getBoxModel`（`selector`）、`CSS.getComputedStyleForNode`（`selector`）、`Performance.getMetrics`、`Runtime.getHeapUsage`、`Emulation.setDeviceMetricsOverride`（必填 `width`/`height` 整数 1..4096、`deviceScaleFactor` (0,4]、`mobile` 布尔；可选成对 `screenWidth`/`screenHeight` 1..4096 与 `screenOrientation`，方向类型/角度及横竖屏需与宽高/屏幕尺寸一致，禁止额外字段）、`Emulation.clearDeviceMetricsOverride`（仅 `{}`）、`Network.setUserAgentOverride`（`userAgent` 必填，允许只传 UA；`userAgent` 为空字符串时单独用于重置；可选无 `q` 权重的语言列表 `acceptLanguage`、`platform` 和严格校验的 `userAgentMetadata`）、`Emulation.setTouchEmulationEnabled`（`enabled` 必填，开启时 `maxTouchPoints` 必填 1..10）。UA、触摸和视口/屏幕三组状态按运行时实际 target（默认标签与显式选中同一物理标签共享同一 target id）分别记录，仅作用于设置时的那个标签页，不会套用到其他标签页；由于 ego-browser 每轮结束会重置 CDP/Network override，服务端会在后续页面操作前按实际当前 target 匹配并按 UA → 触摸 → 视口的顺序自动重放，直到对应组件被显式清除、标签关闭或交接。切换其他标签页时不会重放/清除原标签记录，切回原标签后会继续重放。`handoff` 时若实际当前标签页由本会话启用了模拟，会逐项 best-effort 清除该 target 的全部已设置组件（某项失败仍继续清理其余组件），不阻断交接并丢弃该 target 的重放记录（其他标签记录保留）。`Emulation.setEmitTouchEventsForMouse`、`Input.*`、`Network.setExtraHTTPHeaders` 等其他方法（含大小写/空白变体、`DOM.querySelector`、`Emulation.setUserAgentOverride`）返回 `cdp_command_not_allowed`。

### 常见错误码

| 错误码 | 含义 / 处理 |
| --- | --- |
| `session_limit_reached` | 并发会话达到上限；关闭旧会话后重试 |
| `session_handed_off` | 会话处于 `waiting_user`；调用 `resume_request`，等待用户在桌面端批准，批准后先 `snapshot` |
| `snapshot_required` / `stale_snapshot_ref` | 恢复或写操作后需重新 `snapshot` 并使用最新 `snapshot_id` |
| `domain_not_allowed` / `domain_blocked` | 目标域名不在 `allowed_domains`，或会话已越域阻断（仅可 `session_close`） |
| `permission_denied` / `advanced_disabled` | Key 缺少对应 scope / 高级能力未开启 |
| `tab_target_invalid` | 选中标签已失效；用 `tabs_list` 重新获取后 `tab_select` |
| `screenshot_storage_disabled` / `screenshot_read_failed` / `screenshot_too_large` | 截图策略为 `none`，或运行时截图不可读/超过 10 MiB |
| `file_roots_not_configured` / `file_root_unavailable` / `file_outside_allowed_dir` / `file_too_large` / `file_download_limit_exceeded` | 文件路径/根目录/大小/配额问题；保存设置后下一次调用生效 |
| `profile_not_found` / `profile_ambiguous` / `upstream_unavailable` | Key 绑定 Profile 失效/歧义或 ego-lite 运行时不可用；在管理端重新绑定或检查 ego-browser |
| `approval_expired` / `approval_already_decided` | 审批过期或已决定；重新 `resume_request` 或新建会话 |
| `session_closed` / `session_revoked` / `session_interrupted` | 会话终态或 sidecar 重启中断；中断会话需在桌面端恢复 |
| 其他工具级错误 | 更多错误处理见 [docs/troubleshooting.md](docs/troubleshooting.md) 与 [docs/clients.md](docs/clients.md) |

## 配置项与命令

### 服务端设置（desktop「监听与权限」/ IPC `settings.get` & `settings.update`）

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `listen_host` | `127.0.0.1` | MCP 监听地址（IP） |
| `listen_port` | `38471` | MCP 监听端口（1..65535） |
| `network_mode` | `loopback` | `loopback` / `reverse_proxy` / `vpn` / `dev_plaintext` |
| `external_url` | 空 | 客户端接入 URL；`reverse_proxy` 必填且必须 HTTPS；其他模式可选 |
| `dev_allow_plaintext_remote` | `false` | `dev_plaintext` 非回环监听的确认开关 |
| `allowed_hosts` | `[]` | 额外允许的 `Host`（反向代理域名等） |
| `allowed_origins` | `[]` | 允许的浏览器 `Origin` 列表 |
| `retention_days` | `30`（1..365） | 审计与持久截图保留天数 |
| `screenshot_storage` | `session_cache` | `session_cache` / `persistent` / `none` |
| `upload_roots` | `[<data_dir>/uploads]` | 允许上传的根目录（绝对路径） |
| `download_root` | `<data_dir>/downloads` | 下载交付根目录 |
| `max_upload_bytes` | `104857600`（100 MiB） | 单次上传上限 |
| `max_download_file_bytes` | `104857600`（100 MiB） | 单个下载文件上限 |
| `max_download_session_bytes` | `524288000`（500 MiB） | 每会话下载配额 |
| `max_request_body_bytes` | `1048576`（1 MiB） | HTTP 请求体上限 |
| `ego_browser_path` | 空 | 可选 ego-browser 路径覆盖（通常由解析结果注入） |
| `handoff_approval_ttl_seconds` | `120` | 恢复审批有效期 |
| `mcp_session_idle_minutes` | `30` | 旧版 stateful 会话空闲过期时间 |
| `max_sessions_per_key` | `4` | 每 Key 会话上限 |
| `max_sessions_total` | `8` | 全局会话上限 |

保存后下一次调用/请求生效；校验或监听绑定失败时保留旧配置与旧监听。

### 内网穿透设置（desktop「内网穿透 - 服务端配置」）

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `listen_host` | `127.0.0.1` | frps 接入监听地址，必须是本机明确 IP（应用时校验属于本机网卡） |
| `listen_port` | `7000` | frps 接入监听端口 |
| `proxy_bind_host` | 默认同 `listen_host` | frps 代理监听地址（浏览器访问 `<proxy_bind_host>:<remotePort>`） |
| `allowed_ports` | 空（应用必填） | 允许映射的端口范围/列表，如 `6000-6100,6200` |
| `http_port` / `https_port` | `0` / `0` | 可选 HTTP/HTTPS 入口端口，0 为关闭 |
| `tls_force` | `true` | 仅允许 TLS 客户端连接 |
| `token` | 桌面端生成（`egofrp_…`） | 接入令牌，仅生成/展示一次，写入草稿 |
| `external_addresses[]` | `[]` | 多条 frpc 对外接入地址：`host`、`port`、可选 `label`、`enabled` |

### 环境变量与 CLI

| 名称 | 作用 |
| --- | --- |
| `EGOMCP_DATA_DIR` | 覆盖数据目录（sidecar 数据库/日志/截图/上传下载；桌面端单实例锁与界面偏好） |
| `EGOMCP_LISTEN_ADDR` | sidecar 启动时覆盖监听地址（等同于 `egomcp --listen`） |
| `EGOMCP_EGO_BROWSER_PATH` | 指定 `ego-browser` CLI 路径（桌面端解析后传给 sidecar） |
| `EGOMCP_BIN` | 桌面端查找 sidecar 时的额外候选路径 |
| `EGOMCP_DESKTOP_LOCK` | 覆盖桌面端单实例锁文件路径 |
| `EGOMCP_NODE` | 指定运行生成脚本回归夹具的 Node（测试用，默认 `node`） |

默认数据目录：macOS `~/Library/Application Support/EgoLiteMCP`；Windows `%LOCALAPPDATA%\EgoLiteMCP`；Linux `$XDG_DATA_HOME/ego-lite-mcp` 或 `~/.local/share/ego-lite-mcp`。

```text
egomcp [--data-dir DIR] [--listen HOST:PORT] [--ego-browser PATH] [--version]
EgoLiteMCP [--version | --print-resolution]
egosmoke [-egomcp PATH] [-ego-browser PATH] [-data-dir DIR] [-keep-data] [-timeout 45s] [-v]
```

### 常用开发与运维命令

```bash
# Go / Rust 测试
CGO_ENABLED=0 go test ./...
CGO_ENABLED=0 go test ./testdata/fakeego
cargo test --manifest-path desktop/Cargo.toml
./scripts/verify-s1.sh

# 构建 sidecar 并跑端到端脚本
CGO_ENABLED=0 go build -trimpath -o bin/egomcp ./cmd/egomcp
CGO_ENABLED=0 go build -trimpath -o bin/egosmoke ./cmd/egosmoke
CGO_ENABLED=0 go build -trimpath -o bin/testpage ./cmd/testpage
CGO_ENABLED=0 go build -trimpath -o bin/fakeego ./testdata/fakeego
python3 scripts/e2e_m1.py
python3 scripts/e2e_m1.py --ego-browser "$(command -v ego-browser)"

# 安装目录/侧车冒烟与打包
scripts/smoke-sidecar.sh --dir bin --ego-browser bin/fakeego
scripts/build-macos.sh --arch x86_64 [--version X] [--no-dmg]
scripts/package-internal.sh --all-arches [--version X]
pwsh -File scripts\build-windows.ps1 -Version X
pwsh -File scripts\build-windows-installer.ps1 -Version X -Iscc <path-to-ISCC.exe>
scripts/test-package-scripts.sh

# 发布 / 验收（详见 docs/project-status.md 与 docs/acceptance/）
python3 scripts/test-release-workflow.py
scripts/verify-real-ego.sh --ego-browser "$(command -v ego-browser)"
scripts/verify-platform.sh --app dist/EgoLiteMCP.app --ego-browser "$(command -v ego-browser)"
```

- 推送 `v<major>.<minor>.<patch>` tag 会触发 `.github/workflows/release.yml` 自动测试、构建 macOS x86_64/arm64 与 Windows x64 包、生成 `SHA256SUMS.txt` 并创建 GitHub Release；版本号由 `scripts/release-version.sh` 从 tag 派生。详见 [docs/release-automation.md](docs/release-automation.md)。
- Windows 安装器基于 [packaging/windows/installer.iss](packaging/windows/installer.iss)（Inno Setup 6），需先执行 `build-windows.ps1` 生成 `build/windows/EgoLiteMCP`，产物为 `dist/EgoLiteMCP-Setup-<version>-windows-amd64.exe`；`ISCC.exe` 不在 PATH 时用 `-Iscc` 指定。
- 内部包历史、平台验收命令与档案见 [docs/project-status.md](docs/project-status.md)。

## Harness 最佳实践与提示词示例

### 通用约定

1. **每次任务显式管理会话**：开始调用 `session_create` 获取 `session_id`，把它作为所有浏览器工具的 `browser_session_id`；结束（包括失败）调用 `session_close`，避免占满会话配额或留下 `egomcp-*` Task Space。
2. **优先使用 CSS selector，需要语义定位时用快照 ref**：使用 `ref`（如 `@3` 或快照中的 `[ref=3, loc=...]`）时必须带上当前 `snapshot_id`；任何写操作都会使快照失效，需要重新 `snapshot`。
3. **用 `wait_for` 而不是固定等待**：动作后用 `selector`/`text`/`url_contains`/`load_state` 等待稳定状态；超时上限 30000 ms。
4. **批量前先验证**：`batch_steps` 适合连续的无交互步骤（最多 20 步、整体超时 120 秒、不能使用 `ref`/`snapshot_id`）；需要根据结果分支时逐步调用。
5. **尊重状态与权限错误**：`session_handed_off` 时停止浏览器操作并走 `resume_request`；`domain_blocked` 时仅能 `session_close`；`advanced_disabled`/`permission_denied` 时告知用户需要管理员授权，不要重试绕过。
6. **提取数据用 `extract`/工具返回值**：审计日志按设计不保存页面正文、表达式结果或填写值，不能依赖审计还原页面内容。
7. **文件与截图**：上传文件必须位于管理员配置的 `upload_roots` 内（路径在运行 EgoLite MCP 的机器上）；下载结果返回 `relative_path` 且 `delivered=true` 才表示交付成功；`session_cache` 截图的 `screenshot_id` 会在会话关闭后失效。`screenshot` 工具会直接返回真实图片内容，不需要也不应该用页面脚本重绘截图。
8. **不要把 API Key 写进提示词**：Key 由 MCP 客户端配置（header / 环境变量）注入；不要在日志、仓库或对话中泄露。

### 示例提示词 1：系统提示词（Harness 接入说明）

```text
你通过 MCP 服务器「ego-lite-mcp」驱动本机 ego-lite 真实浏览器，完成 BS 系统端到端测试。

工具使用规则：
- 所有浏览器工具都需要 browser_session_id。任务开始时调用 session_create 创建会话；结束时调用 session_close（即使失败也要清理）。
- navigate 之后优先用 wait_for 等待页面状态，再用 snapshot 或 CSS selector 操作页面；不要用固定 sleep。
- 使用快照 ref（例如 @3）操作时，必须同时传入最近一次 snapshot 返回的 snapshot_id；任何写操作后旧快照失效，需要重新 snapshot。
- 可用工具包括：session_create/session_list/session_close、navigate、page_info、snapshot、tabs_list/tab_new/tab_select/tab_close、click、fill、wait_for、extract、screenshot、batch_steps、handoff、resume_request、frp_access_info；page_evaluate/cdp_command/file_upload/file_download 需要管理员授权后才可用。
- 批量连续动作可用 batch_steps（steps 为 {tool, args} 数组，最多 20 步）；batch_steps 内只能使用 navigate/click/fill/wait_for/extract/screenshot，且步骤中不能使用 ref 或 snapshot_id。
- 遇到 session_handed_off：不要继续调用浏览器工具，调用 resume_request 等待用户在桌面管理端显式批准；批准后先重新 snapshot 再继续。
- 遇到 domain_not_allowed 或 domain_blocked：停止操作并 session_close，不要尝试绕过域名限制。
- 遇到 permission_denied 或 advanced_disabled：向用户说明缺少的权限/高级能力，不要反复重试。
- frp_access_info 只返回已生效的 frps 接入信息与 frpc 配置，MCP 没有创建代理、查询代理列表或启停 frpc 的工具；不要编造这类调用。
- 完成任务后返回：测试步骤、每步结果（通过/失败证据）、提取到的关键页面数据、截图 screenshot_id（如有）以及遗留问题。
```

### 示例提示词 2：执行一次 BS 系统端到端测试

```text
请使用 EgoLite MCP 对目标系统 <目标 URL> 执行端到端测试，覆盖以下场景：
1. 页面加载与标题检查；
2. 点击「开始/运行」类按钮并等待异步结果出现；
3. 在表单中填写数据并提交，检查回显；
4. 若页面有下载/上传入口，验证对应结果（仅使用已授权的工具）。

执行要求：
- 先调用 session_create 创建会话，后续所有工具调用传入其 session_id 作为 browser_session_id；
- 先 wait_for load_state=networkidle，再 snapshot 建立基线；
- 每步操作后用 wait_for 等待可见文本或 URL 变化，再用 extract 读取结果；必要时调用 screenshot 保存截图；
- 记录每个断言的实际值；失败时保留错误码与页面证据；
- 全部完成后必须调用 session_close 关闭会话。
```

以仓库自带测试页（先运行 `bin/testpage`，默认监听 `http://127.0.0.1:47391/`）为例，一个可执行的工具调用链如下：

```text
session_create {}
  → session_id = <sid>

navigate { "browser_session_id": "<sid>", "url": "http://127.0.0.1:47391/" }

snapshot { "browser_session_id": "<sid>" }
  → snapshot_id = "<snap>"

click { "browser_session_id": "<sid>", "selector": "#start-btn" }
wait_for { "browser_session_id": "<sid>", "text": "第 1 次点击", "timeout_ms": 5000 }
extract { "browser_session_id": "<sid>", "mode": "text", "selector": "#async" }
  → items: ["第 1 次点击"]

fill { "browser_session_id": "<sid>", "selector": "#name-input", "value": "测试员" }
click { "browser_session_id": "<sid>", "selector": "#submit-btn" }
wait_for { "browser_session_id": "<sid>", "text": "你好，测试员", "timeout_ms": 5000 }
extract { "browser_session_id": "<sid>", "mode": "text", "selector": "#greeting" }

screenshot { "browser_session_id": "<sid>" }          # 可选；返回 screenshot_id
session_close { "browser_session_id": "<sid>" }
```

等价的部分 `batch_steps` 写法（注意步骤内不用 `ref`/`snapshot_id`）：

```json
{
  "browser_session_id": "<sid>",
  "stop_on_error": true,
  "steps": [
    { "tool": "navigate", "args": { "url": "http://127.0.0.1:47391/" } },
    { "tool": "click", "args": { "selector": "#start-btn" } },
    { "tool": "wait_for", "args": { "text": "第 1 次点击", "timeout_ms": 5000 } },
    { "tool": "extract", "args": { "mode": "text", "selector": "#async" } }
  ]
}
```

使用快照 `ref` 时：`snapshot` 返回的文本中会出现 `[ref=N, loc=...]`，调用 `click`/`fill` 传 `"ref": "@N"` 并同时传该次 `snapshot` 返回的 `snapshot_id`。例如：

```json
{ "browser_session_id": "<sid>", "ref": "@1", "snapshot_id": "<snap>" }
```

### 示例提示词 3：按需暴露测试环境端口（内网穿透）

> 前提：管理员已在桌面端「内网穿透 - 服务端配置」中生成 Token、填写 `allowed_ports`、添加并启用至少一条 frpc 对外接入地址，执行「校验并应用」且 frps 运行中；当前 Key 具备 `read`（默认即有）和 `frp_credentials` 高级能力。若 Key 未开 `frp_credentials`，`frp_access_info` 返回的 `auth.token` 为 `null`、`config_toml` 中为 `<restricted>`，无法用于连接 frps。

```text
我的 BS 系统运行在内网测试环境（EgoLite MCP 所在机器无法直接访问），需要你按需把它暴露到 ego-lite 浏览器可访问的地址，然后执行端到端验证。

步骤：
1. 调用 frp_access_info {}（无参数）：
   - 如果 ok=false 且 code=frp_not_configured，说明桌面端尚未应用 frps 配置，请停止并反馈给我；
   - 检查 frps_running=true、address_count>0；如果 credential_access=false 或 config_toml 中含 <restricted>，说明当前 Key 没有 frp_credentials 权限，请停止并向我说明，不要伪造 Token；
   - 记录返回的 proxy_bind_host（浏览器访问代理时使用的地址）、allowed_ports（可用的 remotePort 范围）、access_addresses[] 以及 frpc.configs[0].config_toml。
2. 在部署内网 BS 系统的主机上用 frpc 完成端口映射（此步需要命令执行能力，不在 MCP 内）：
   - 以返回的 config_toml 为基础（已含 serverAddr/serverPort/auth.token/transport.tls.enable）；
   - 追加代理配置并启动 frpc，例如：
     [[proxies]]
     name = "bs-under-test"
     type = "tcp"
     localIP = "127.0.0.1"
     localPort = 8080        # 内网测试服务的实际端口
     remotePort = 6001       # 必须位于 allowed_ports 范围内
   - 注意：MCP 没有创建/查询/删除 frp 代理的工具，端口暴露由 frpc 客户端完成；不要尝试调用不存在的工具。
3. 用 EgoLite MCP 验证暴露结果并测试：
   - session_create {}
   - navigate { "browser_session_id": "<sid>", "url": "http://<proxy_bind_host>:6001/" }
     （如果当前 Key 配置了 allowed_domains，请确认包含该主机；否则会返回 domain_not_allowed）
   - wait_for load_state=networkidle → snapshot / extract 验证页面可访问并执行测试用例；
   - 完成后 session_close 关闭会话。
4. 如果不再需要暴露，请停止你启动的 frpc 进程，并在回复中说明已清理。
5. 如果浏览器访问失败：检查 frpc 是否仍在运行、remotePort 是否在 allowed_ports 内且未被占用、frpc 到接入地址的连通性；也可请我在桌面端「内网穿透」的「接入服务 / 客户端」中确认代理是否注册（业务可达性显示为“未检测”，以浏览器实际访问为准）。
```

### 示例提示词 4：需要人工接管时（登录 / 验证码）

```text
当页面需要用户登录、二次验证或人工处理验证码时：
1. 调用 handoff { "browser_session_id": "<sid>", "reason": "需要用户完成登录" }，然后停止调用浏览器工具并告知用户；
2. 用户完成后，调用 resume_request { "browser_session_id": "<sid>", "reason": "用户已完成登录，请恢复" }；
3. 等待用户在桌面端「活动历史与会话」中显式点击「授权并继续」（你无法通过 MCP 自行批准）；
4. 恢复后先调用 snapshot { "browser_session_id": "<sid>" }，再继续后续操作；如果仍返回 session_handed_off / snapshot_required，不要绕过，按同样流程请求用户处理。
```

## 能力边界与注意事项

- **安全边界**：Task Space 只隔离浏览器任务空间（标签/页面/共享上下文），不是 OS/网络/身份隔离；绑定同一 Profile 的 Key 共享登录态。`allowed_domains` 不能拦截 iframe/子资源/脚本请求，不是网络访问控制；需要强隔离时使用不同运行时 Profile、不同本机用户或网络层限制。
- **审计边界**：审计按设计不保存页面正文、填写值、表达式/结果内容或错误原文；不要把审计当作页面数据备份。
- **传输安全**：服务不内置 TLS；跨主机访问请使用 VPN 或 HTTPS 反向代理，不要在公网直接暴露明文 HTTP。
- **内网穿透边界**：`frps` 默认关闭，需要桌面端显式配置并应用；`frp_access_info` 仅反映已生效配置，不返回草稿；MCP 不管理 frpc 进程/代理；桌面端显示代理“已注册”不等于业务可用（业务可达性标注「未检测」）。
- **运行前提**：桌面端需保持运行（窗口关闭后驻留托盘）；退出应用或系统睡眠会中断服务。已实测客户端与平台信息见 [docs/clients.md](docs/clients.md)、[docs/compatibility-matrix.md](docs/compatibility-matrix.md)；Windows 11 x64 已在修复后通过 MSVC 本地构建与实机自动验收（2026-12-24，见 [docs/acceptance/windows-11.md](docs/acceptance/windows-11.md) §5），Apple Silicon、最低 macOS 等仍有待实机覆盖项，详见兼容性矩阵与 [docs/project-status.md](docs/project-status.md)。
- **包签名**：当前发布包为未签名内部/测试包，首次打开需按 [快速开始](#1-启动桌面端) 处理系统信任提示。

## 文档索引

- [docs/tool-matrix.md](docs/tool-matrix.md)：23 个 MCP 工具的参数、权限、CDP 白名单与文件规则详表
- [docs/frp-server.md](docs/frp-server.md)：内嵌 frps、frpc 接入地址、桌面 IPC 与 `frp_access_info` 契约
- [docs/remote-access.md](docs/remote-access.md)：监听模式、HTTPS 反向代理示例、Host/Origin 与协议头
- [docs/clients.md](docs/clients.md)：Claude Code / Codex 客户端接入实测、自定义 CA 与常见错误
- [docs/permissions-and-audit.md](docs/permissions-and-audit.md)：Key/Profile/Space 隔离、高级能力、域名规则与审计脱敏
- [docs/troubleshooting.md](docs/troubleshooting.md)：安装、网络接入、会话工具、审计与冒烟排查
- [docs/compatibility-matrix.md](docs/compatibility-matrix.md)：平台/协议/客户端兼容性与已知缺口
- [docs/desktop-management.md](docs/desktop-management.md)、[docs/desktop-theme.md](docs/desktop-theme.md)：桌面端实现、工作区与验收清单
- [docs/release-automation.md](docs/release-automation.md)：版本 tag 自动构建与版本注入
- [docs/project-status.md](docs/project-status.md)：里程碑、Task 验收进度、内部打包与平台验收归档
- [docs/acceptance/](docs/acceptance/)：各平台与客户端验收记录
- [docs/decisions.md](docs/decisions.md)：已确认的设计与实现决策
- [docs/m1-implementation.md](docs/m1-implementation.md)：M1 控制面结构与 G1 验收细节
