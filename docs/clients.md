# 客户端接入（Codex / Claude Code 与其他 MCP 客户端）

> 实测基线：2026-12-18 在 Intel Mac（macOS 26.3.1，ego-browser 0.6.5.30）上以 `0.1.0-internal.1` (`5a0fc56`) 完成以下客户端/反向代理实测；当前内部版本为 `0.1.0-internal.2`（修复导航后域名校验，见 `docs/compatibility-matrix.md` §7，客户端配置方式不变）。

## 1. 前置条件

1. 本机或代理后运行 EgoLite MCP sidecar（见 `docs/remote-access.md`）。
2. 管理端创建 API Key（GUI“API Key”工作区或 IPC `keys.create`），记录一次性 secret（形如 `egomcp_<id>_<secret>`）。
3. 确认 Key 的 Profile 绑定是运行时 Profile ID（如 `Default`），并按需授予 scopes / 高级能力 / 允许域名。
4. Key 默认暴露 18 个核心工具；四项高级能力默认关闭，开启需风险确认（`advanced_ack`）并在客户端重新 `tools/list` 后为 22 个工具。

## 2. 通用连接信息

- Transport：Streamable HTTP（不要配置成 stdio / 用 `command` 启动 `egomcp`）。
- URL：本机 `http://127.0.0.1:38471/mcp` 或 HTTPS 反向代理 `https://<proxy-host>/mcp`。
- 认证：`Authorization: Bearer <TOKEN>`；不要把真实 token 提交到仓库。
- 协议协商：支持 `2026-07-28`（无状态；需 `Mcp-Method`、tools/call 的 `Mcp-Name`、`_meta`）以及旧版有状态 `2025-11-25` / `2025-06-18` / `2025-03-26`（`Mcp-Session-Id`）。SDK 客户端会自动处理；Claude Code 实测使用 `2026-07-28` + `stateless`。

## 3. Claude Code（实测版本 2.1.347，全链路通过）

实测使用隔离 `CLAUDE_CONFIG_DIR`（不触碰真实 `~/.claude.json`）。

### 3.1 添加服务器

```bash
claude mcp add --scope user --transport http egolite http://127.0.0.1:<port>/mcp \
  --header "Authorization: Bearer <TOKEN>"
```

实际写入 `$CLAUDE_CONFIG_DIR/.claude.json` 的 `mcpServers.egolite` 形态：

```json
{
  "mcpServers": {
    "egolite": {
      "type": "http",
      "url": "http://127.0.0.1:<port>/mcp",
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
# 18 个核心工具授予给本次无头调用；实际工具名带前缀 mcp__egolite__*
claude -p --output-format stream-json --verbose \
  --mcp-config <CLAUDE_CONFIG_DIR>/.claude.json --strict-mcp-config \
  --allowedTools <18 core tools> \
  "<任务提示>"
```

实测链路：
1. `session_create` → `navigate`（回环测试页）→ `snapshot` → `click(#start-btn)` → `wait_for(第 1 次点击)` → `fill(#name-input=ClaudeT20)` → `click(#submit-btn)` → `extract(#greeting=你好，ClaudeT20)` → `screenshot` → `handoff` → `navigate` 被拒（`session_handed_off`）→ `resume_request`；
2. 管理端/本地 IPC `approvals.decide approve` 显式批准（与对话框同一路径）→ 会话 `active` + `fresh_read_required=true`；
3. 第二次调用：`snapshot` → `click(#start-btn)` → `extract(#count=2)` → `session_close` 成功，审计正常。
- `stream-json` 初始化报告 18 个 `mcp__egolite__*` 工具、server connected；对应审计全部为 `protocol_version=2026-07-28, transport_mode=stateless`。
- 限制：Claude Code 经 **HTTPS 反向代理 + 自定义 CA** 的 TLS 信任未单独端到端验证（HTTP 直连已实测；HTTPS 代理由 curl + Python MCP 单独验证，见 §5）。

## 4. Codex（实测版本 0.148.0-alpha.9，配置/健康检查通过，工具链待已登录环境）

- 若 `codex` 不在 PATH，实测二进制位于 `~/.codex/plugins/.plugin-appserver/codex`；请使用隔离 `CODEX_HOME` 测试。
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

- **模型登录限制（实测阻断项，非 EgoLite MCP 鉴权失败）**：
  - 本机 `codex login status` 为 `Not logged in`。设置 `EGOLITE_TOKEN` 后执行 `codex exec --skip-git-repo-check --json "<任务>"`，约 26.8s 后退出码 1，报错为 OpenAI API `401 Unauthorized (Missing bearer or basic authentication in header, wss://api.openai.com/v1/responses)`。
  - 即 Codex 在调用模型前需要登录 OpenAI 账户；未登录时无法进入 MCP 工具调用阶段。该限制与 EgoLite MCP 的 `Authorization: Bearer <TOKEN>` 无关。
  - 因此在已登录 OpenAI 的 Codex 环境中补测：设置 `EGOLITE_TOKEN` → 运行与 Claude Code 相同的工具链（`session_create` → navigate/snapshot/click/fill/screenshot → handoff → 管理端显式批准 → 新 snapshot → click → `session_close`），并核对 `codex mcp list --json` 与审计记录；未登录环境的 MCP 工具全链路记为未通过/未覆盖，不伪造通过结果。

## 5. 本机 HTTPS 反向代理实测（回环）

使用自签 CA/服务器证书（SAN 含 `localhost`、`mcp.localhost`、`127.0.0.1`），代理监听回环并转发到 sidecar；sidecar 设置 `network_mode=reverse_proxy`、`allowed_hosts=["localhost","mcp.localhost"]`、`allowed_origins` 显式包含 `https://localhost:<port>` 与 `https://mcp.localhost:<port>`：

- `curl --cacert ... https://localhost:<port>/mcp` 调 `tools/list` 返回 200、18 工具；
- Python MCP over HTTPS 完成 `session_create → navigate → extract`（命中页面 marker）→ `session_close`；审计为 `stateless` / `2026-07-28` / `success`；
- 坏 Host → 403 `host_not_allowed`；坏 Origin → 403 `origin_not_allowed`；允许 Origin → 200。
- 配置模板与代理头/缓冲/超时要求见 `docs/remote-access.md`。
- **未覆盖缺口**：真实跨主机/VPN 访问（本机仅能验证回环 TLS 代理）。复测步骤：主机 A 配置 `reverse_proxy` + 真实域名 `allowed_hosts/allowed_origins` + TLS 代理；主机 B 经 VPN/局域网以真实域名访问（信任 CA），重跑 `tools/list`、会话链、错误 Key/坏 Host/坏 Origin/暂停负向与审计 `remote_addr`/协议字段核对，并确认用户 Space 清理无残留。

## 6. 常见接入错误

| 现象 | 原因/处理 |
| --- | --- |
| HTTP 401 `unauthorized` / `missing_api_key` / `invalid_api_key` | 未带、格式错误或错误 Bearer token；Key 轮换/撤销后旧 token 失效 |
| HTTP 403 `key_disabled` / `key_revoked` / `service_paused` | Key 被禁用/撤销或服务全局暂停 |
| HTTP 403 `host_not_allowed` / `origin_not_allowed` | 反向代理 Host/Origin 未加入 `allowed_hosts`/`allowed_origins` |
| HTTP 400/406 协议错误 | 客户端协议版本/头不匹配；确认支持 Streamable HTTP，或按 2026-07-28 携带 `Mcp-Method`/`Mcp-Name`/`_meta` |
| 工具缺失 | 高级能力未授权或 `tools/list` 缓存；确认 Key scopes / advanced 后重新拉取列表 |
| `session_handed_off` | 会话已被接管；调用 `resume_request`，由用户显式“授权恢复”后再重新 `snapshot` |
| `domain_not_allowed` / `domain_blocked` | 导航/重定向/延迟跳转到达非允许域；当次调用即拒绝并进入 `domain_blocked`（后续读取也被拒，无页面内容返回；`session_close` 仍可用）。域规则不拦截 iframe/子资源/脚本请求 |
| `advanced_disabled` | 未启用对应高级能力（page_script/cdp/file_upload/file_download） |
| `profile_not_found` / `profile_ambiguous` | Key 绑定 Profile 在运行时已移除/显示名歧义；在管理端重新绑定运行时 Profile ID |
| Codex 报 OpenAI 401 `wss://api.openai.com/v1/responses` | Codex 自身未登录 OpenAI 模型账户；先完成 `codex login` 再测 MCP 工具链 |
