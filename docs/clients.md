# 客户端接入（Codex / Claude Code 与其他 MCP 客户端）

> 实测基线：2026-12-19 在 Intel Mac（macOS 26.3.1，ego-browser 0.6.5.30）上以 `0.1.0-internal.2`（`75b0a04`，x86_64 内部包）完成 Task 20 补充验证：Codex 自带 app-server 客户端直连 33/33、Claude Code 经回环 HTTPS 反向代理 + GPUI 显式审批恢复 32/32。2026-12-18 的 `0.1.0-internal.1`（`5a0fc56`）首次完成 Claude Code HTTP 直连、Codex 配置/健康检查与回环 HTTPS 代理实测。实测记录见 `docs/acceptance/clients.md`，复测脚本见 `scripts/client-smoke/`。

## 1. 前置条件

1. 本机或代理后运行 EgoLite MCP sidecar（见 `docs/remote-access.md`）。
2. 管理端创建 API Key（GUI“API Key”工作区或 IPC `keys.create`），记录一次性 secret（形如 `egomcp_<id>_<secret>`）。
3. 确认 Key 的 Profile 绑定是运行时 Profile ID（如 `Default`），并按需授予 scopes / 高级能力 / 允许域名。
4. Key 默认暴露 19 个核心工具（含 `frp_access_info`）；五项高级能力默认关闭，开启需风险确认（`advanced_ack`）并在客户端重新 `tools/list` 后为 23 个工具。需要读取内嵌 frps 接入 Token 的客户端 Key 需额外开启 `frp_credentials`（见 `docs/frp-server.md`）。

## 2. 通用连接信息

- Transport：Streamable HTTP（不要配置成 stdio / 用 `command` 启动 `egomcp`）。
- URL：本机 `http://127.0.0.1:38471/mcp` 或 HTTPS 反向代理 `https://<proxy-host>/mcp`。
- 认证：`Authorization: Bearer <TOKEN>`；不要把真实 token 提交到仓库。
- 协议协商：支持 `2026-07-28`（无状态；需 `Mcp-Method`、tools/call 的 `Mcp-Name`、`_meta`）以及旧版有状态 `2025-11-25` / `2025-06-18` / `2025-03-26`（`Mcp-Session-Id`）。SDK 客户端会自动处理。
  - 实测：Claude Code 协商为 `2026-07-28` + `stateless`；Codex 自带 app-server 协商为 `2025-06-18` + `stateful`（每个会话带 `Mcp-Session-Id`）。两者均在审计行中记录 `protocol_version`/`transport_mode`。

## 3. Claude Code（实测版本 2.1.347，HTTP 直连与 HTTPS 代理均全链路通过）

实测使用隔离 `CLAUDE_CONFIG_DIR`（不触碰真实 `~/.claude.json`，未设置 `ANTHROPIC_API_KEY`）。

### 3.1 添加服务器

```bash
# HTTP 直连（回环）
claude mcp add --scope user --transport http egolite http://127.0.0.1:<port>/mcp \
  --header "Authorization: Bearer <TOKEN>"

# HTTPS 反向代理（回环或真实域名；自定义 CA 见 3.4）
claude mcp add --scope user --transport http egolite https://localhost:<proxy_port>/mcp \
  --header "Authorization: Bearer <TOKEN>"
```

实际写入 `$CLAUDE_CONFIG_DIR/.claude.json` 的 `mcpServers.egolite` 形态：

```json
{
  "mcpServers": {
    "egolite": {
      "type": "http",
      "url": "https://localhost:<proxy_port>/mcp",
      "headers": {
        "Authorization": "Bearer <TOKEN>"
      }
    }
  }
}
```

### 3.2 检查连接

```bash
claude mcp list        # egolite: ... (HTTP) - ✔ Connected
claude mcp get egolite # Type: http / Status: Connected / Authorization [REDACTED]
```

### 3.3 无头全链路实测（已通过）

```bash
# 19 个核心工具授予给本次无头调用；实际工具名带前缀 mcp__egolite__*
claude -p --output-format stream-json --verbose \
  --mcp-config <CLAUDE_CONFIG_DIR>/.claude.json --strict-mcp-config \
  --allowedTools <19 core tools> \
  "<任务提示>"
```

实测链路（HTTP 直连 `5a0fc56` 与 HTTPS 代理 `75b0a04` 结果一致）：
1. `session_create` → `navigate`（回环测试页）→ `snapshot` → `click(#start-btn)` → `wait_for(第 1 次点击)` → `fill(#name-input)` → `click(#submit-btn)` → `extract(#greeting)` → `screenshot` → `handoff` → `navigate` 被拒（`session_handed_off`）→ `resume_request`；
2. 管理端显式批准：两种路径均实测——(a) 本地 IPC `approvals.decide approve`（与桌面确认框最终调用的同一 IPC）；(b) **GPUI History 页显式确认框**（离屏验收 harness 点击绿色“授权恢复（approve）”，非自动批准）→ 会话 `active` + `fresh_read_required=true`，审计 `session.resumed` 记录 `actor=local_user`、`approval_id`、`before=waiting_user`、`after=active`；
3. 第二次调用：`snapshot` → `click(#start-btn)` → `extract(#count=2)` → `session_close` 成功，审计正常。
- `stream-json` 初始化报告 18 个 `mcp__egolite__*` 工具、server connected；审计全部为 `protocol_version=2026-07-28, transport_mode=stateless`，`remote_addr` 为回环（HTTPS 代理时仍为回环）。
- 注：上述 32/32 为方案 1 主题改版前的 UI 实测记录；改版后授权确认框为 620px 居中模态，主按钮改为 `approval_primary`（浅色 `#b45309` / 深色 `#d88a2d`）“授权并继续”，脚本与预期见 `docs/acceptance/desktop-theme.md`，Task 8 复测后回填新结果。

### 3.4 HTTPS 反向代理与自定义 CA（已实测）

`75b0a04` 上使用临时 OpenSSL CA + SAN 含 `localhost`、`mcp.localhost`、`127.0.0.1` 的服务器证书，经回环 TLS 代理访问：

- **CA 信任方式：`NODE_EXTRA_CA_CERTS=<CA 证书路径>`**（Claude Code 运行在 Node 上）。实测不注入时 `claude mcp list` 报 `UNABLE_TO_VERIFY_LEAF_SIGNATURE` / `Failed to connect`；注入后 `✔ Connected` 并可完成上述全链路。脚本不使用任何跳过 TLS 校验的参数。
- 例：`NODE_EXTRA_CA_CERTS=/path/to/ca.crt claude mcp list`；无头调用时同样把该环境变量传给 `claude` 进程。
- sidecar 侧配置：`network_mode=reverse_proxy`，`allowed_hosts=["localhost","mcp.localhost"]`，`allowed_origins` 显式包含 `https://localhost:<port>` 与 `https://mcp.localhost:<port>`。
- 负面结果：错误 Key 401 `invalid_api_key`、禁用 Key 403 `key_disabled`、坏 Host 403 `host_not_allowed`、坏 Origin 403 `origin_not_allowed`、允许 Origin 200、暂停 403 `service_paused`、恢复 200、sidecar 停止后直连拒绝/经代理 502。
- 代理配置模板与头/缓冲/超时要求见 `docs/remote-access.md`。
- **未覆盖缺口**：真实跨主机/VPN 访问（本机仅能验证回环 TLS 代理）。复测步骤：主机 A 配置 `reverse_proxy` + 真实域名 `allowed_hosts/allowed_origins` + TLS 代理；主机 B 经 VPN/局域网以真实域名访问（客户端信任对应 CA，Claude Code 用 `NODE_EXTRA_CA_CERTS`），重跑 `tools/list`、会话链、错误 Key/坏 Host/坏 Origin/暂停负向与审计 `remote_addr`/协议字段核对，并确认用户 Space 清理无残留。

## 4. Codex（实测版本 0.148.0-alpha.9：app-server 客户端直连通过，模型驱动待登录环境）

- 若 `codex` 不在 PATH，实测二进制位于 `~/.codex/plugins/.plugin-appserver/codex`；请使用隔离 `CODEX_HOME` 测试（不读取用户 OpenAI 登录态）。
- 添加服务器（使用环境变量引用，不把 token 写进 `config.toml`）：

```bash
codex mcp add egolite --url http://127.0.0.1:<port>/mcp --bearer-token-env-var EGOLITE_TOKEN
```

- 实际写入 `$CODEX_HOME/config.toml`：

```toml
[mcp_servers.egolite]
url = "http://127.0.0.1:<port>/mcp"
bearer_token_env_var = "EGOLITE_TOKEN"
```

> 注意：旧模板中的 `http_headers = { Authorization = "Bearer ..." }` 与实测 0.148.0-alpha.9 CLI 写入格式不一致；该版本使用 `bearer_token_env_var`。启动 Codex 前请在进程环境中设置 `EGOLITE_TOKEN=<TOKEN>`。若使用其他 Codex 版本，以本机 `codex mcp add --help` 与生成的 `config.toml` 为准。

- 列出/核对：

```bash
codex mcp list --json
# name=egolite, enabled=true, transport.type=streamable_http,
# url=http://127.0.0.1:<port>/mcp, bearer_token_env_var=EGOLITE_TOKEN, auth_status=bearer_token
```

### 4.1 客户端直连（不经模型）— 已通过（33/33）

使用 Codex 自带 app-server（`codex app-server --listen stdio://`，JSONL 协议）可**直接列出并调用 MCP 工具**，不需要模型登录：

1. `initialize`（`capabilities.experimentalApi=true`）→ `initialized`；
2. `mcpServerStatus/list` → 返回 `serverInfo={name:"ego-lite-mcp", version:"0.1.0-internal.2"}`、恰好 18 个核心工具、无高级工具；
3. `thread/start {}` → 无需登录即可创建线程；
4. `mcpServer/tool/call`（`server=egolite`）完成完整 17 步流程：`session_list → session_create → navigate → snapshot → click → wait_for → fill → click(submit) → extract → screenshot → handoff → navigate 被拒(session_handed_off) → resume_request → 批准恢复 → 新 snapshot → click → extract(count=2) → session_close`。该套件中的批准使用管理侧本地 IPC `approvals.decide approve`；GPUI 显式审批恢复由 Claude Code 套件（§3.3）覆盖。
- 审计：`protocol_version=2025-06-18`、`transport_mode=stateful`、`remote_addr` 回环；blocked navigate 记为 `decision=deny`、`result_status=denied`、`error_code=session_handed_off`。

### 4.2 模型驱动 — 待 OpenAI 登录环境补测（当前记录 `blocked_missing_openai_login`）

- 隔离 `CODEX_HOME` 下 `codex login status` 为 `Not logged in`。通过 app-server `turn/start` 触发 `error` 事件：`httpStatusCode: 401`、`unexpected status 401 Unauthorized: Missing bearer or basic authentication in header`（`wss://api.openai.com/v1/responses`）；`codex exec --skip-git-repo-check --json` 同样 `rc=1`、401。
- 即：**客户端直连列出/调用 MCP 工具完全可用**，但“由模型自动规划并调用 MCP 工具”需要 Codex 自身的 OpenAI 登录，两者分别记录、不混为“Codex 工具链不可用”。该限制与 EgoLite MCP 的 `Authorization: Bearer <TOKEN>` 无关。
- 补测步骤：在已登录 OpenAI 的 Codex 环境设置 `EGOLITE_TOKEN` → 运行 `scripts/client-smoke/codex_appserver.py`（或 `turn/start` / `codex exec` 同任务提示）→ 确认模型进入 MCP 工具调用阶段并完成全链路；与客户端直连结果分开记录。

## 5. 本机 HTTPS 反向代理实测（回环）

使用自签 CA/服务器证书（SAN 含 `localhost`、`mcp.localhost`、`127.0.0.1`），代理监听回环并转发到 sidecar；sidecar 设置 `network_mode=reverse_proxy`、`allowed_hosts=["localhost","mcp.localhost"]`、`allowed_origins` 显式包含 `https://localhost:<port>` 与 `https://mcp.localhost:<port>`：

- `curl --cacert ... https://localhost:<port>/mcp` 调 `tools/list` 返回 200、18 工具；
- Python MCP over HTTPS 完成 `session_create → navigate → extract`（命中页面 marker）→ `session_close`；审计为 `stateless` / `2026-07-28` / `success`；
- Claude Code 经该代理使用 `NODE_EXTRA_CA_CERTS` 完成完整两阶段流程与 GPUI 显式审批（§3.4）；
- 坏 Host → 403 `host_not_allowed`；坏 Origin → 403 `origin_not_allowed`；允许 Origin → 200。
- 配置模板与代理头/缓冲/超时要求见 `docs/remote-access.md`。
- **未覆盖缺口**：真实跨主机/VPN 访问（本机仅能验证回环 TLS 代理）；复测步骤见 §3.4。

## 6. 常见接入错误

| 现象 | 原因/处理 |
| --- | --- |
| HTTP 401 `unauthorized` / `missing_api_key` / `invalid_api_key` | 未带、格式错误或错误 Bearer token；Key 轮换/撤销后旧 token 失效 |
| HTTP 403 `key_disabled` / `key_revoked` / `service_paused` | Key 被禁用/撤销或服务全局暂停 |
| HTTP 403 `host_not_allowed` / `origin_not_allowed` | 反向代理 Host/Origin 未加入 `allowed_hosts`/`allowed_origins` |
| Claude Code 报 `UNABLE_TO_VERIFY_LEAF_SIGNATURE` / `Failed to connect`（HTTPS 代理） | 客户端未信任代理 CA；把 CA 证书路径设到 `NODE_EXTRA_CA_CERTS`（不要跳过校验） |
| HTTP 400/406 协议错误 | 客户端协议版本/头不匹配；确认支持 Streamable HTTP，或按 2026-07-28 携带 `Mcp-Method`/`Mcp-Name`/`_meta` |
| 工具缺失 | 高级能力未授权或 `tools/list` 缓存；确认 Key scopes / advanced 后重新拉取列表 |
| `session_handed_off` | 会话已被接管；调用 `resume_request`，由用户显式“授权恢复”后再重新 `snapshot` |
| `domain_not_allowed` / `domain_blocked` | 导航/重定向/延迟跳转到达非允许域；当次调用即拒绝并进入 `domain_blocked`（后续读取也被拒，无页面内容返回；`session_close` 仍可用）。域规则不拦截 iframe/子资源/脚本请求 |
| `advanced_disabled` | 未启用对应高级能力（page_script/cdp/file_upload/file_download） |
| `profile_not_found` / `profile_ambiguous` | Key 绑定 Profile 在运行时已移除/显示名歧义；在管理端重新绑定运行时 Profile ID |
| Codex 报 OpenAI 401 `wss://api.openai.com/v1/responses` | Codex 自身未登录 OpenAI 模型账户（模型驱动受限）；客户端直连 MCP 工具不受影响，补测模型驱动前先 `codex login` |

## 7. 复测脚本

- `scripts/client-smoke/codex_appserver.py`：Codex 自带 app-server 客户端直连与模型驱动分开记录（33 项断言）。
- `scripts/client-smoke/claude_https_gpui.py`：Claude Code 经回环 HTTPS 代理 + 离屏 GPUI 显式审批恢复（32 项断言）；需要外部 GPUI 验收 harness（`--harness-bin`、`--gui-tools`，详见 `scripts/client-smoke/README.md`）。
- `scripts/client-smoke/common.py`、`gui_vision.py`：公共辅助与截图像素定位。
- 脚本已参数化路径、默认输出至 `build/client-smoke/`、输出前统一脱敏，仅使用临时 Key/回环页面/自建 `egomcp-sess_*` Space 并清理。