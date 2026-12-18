# 客户端接入（Codex / Claude Code 与其他 MCP 客户端）

> 状态说明：本文件先给出通用 Streamable HTTP MCP 接入说明与配置模板；**具体 CLI 版本、命令语法与实际配置片段将在 Task 20（Intel Mac 真机客户端验证）后回填**，请以实测记录为准，不要凭示例猜测客户端行为。

## 1. 前置条件

1. 本机或代理后运行 EgoLite MCP sidecar（见 `docs/remote-access.md`）。
2. 管理端创建 API Key（`keys.create`/GUI“API Key”工作区），记录一次性 secret（形如 `egomcp_<id>_<secret>`）。
3. 确认 Key 的 Profile 绑定是运行时 Profile ID（如 `Default`），并按需授予 scopes / 高级能力 / 允许域名。
4. Key 具有默认 18 个核心工具；四项高级能力默认关闭，开启需风险确认（`advanced_ack`）并在客户端重新 `tools/list` 后才会出现（22 工具）。

## 2. 通用配置（Streamable HTTP MCP）

所有客户端最终需要的连接信息相同：

- Transport：Streamable HTTP（不是 stdio；不要用 `command` 启动 `egomcp`）。
- URL：`http://127.0.0.1:38471/mcp`（本机）或 `https://<proxy-host>/mcp`（HTTPS 反向代理）。
- Header：`Authorization: Bearer <token>`。
- 协议版本：客户端会自动协商/发送 `MCP-Protocol-Version`（支持 `2026-07-28`、`2025-11-25`、`2025-06-18`、`2025-03-26`）。若手工构造 `2026-07-28` 请求，需要 `Mcp-Method`、tools/call 的 `Mcp-Name` 和 `_meta`（见 `docs/remote-access.md` §5）。
- 若代理配置了 `allowed_origins`，带 `Origin` 的客户端需匹配白名单。

## 3. Claude Code（模板，待 Task 20 回填实测命令）

标准 MCP 客户端通过 HTTP transport 添加远程服务器，并把认证头写入配置/环境变量。常见形态（**以本机 `claude mcp --help` 实测为准**）：

```bash
# 示例模板（Task 20 将用实测版本命令替换并记录版本/结果）
claude mcp add --transport http egolite http://127.0.0.1:38471/mcp \
  --header "Authorization: Bearer <TOKEN>"
```

或项目/用户级配置（字段名以客户端版本为准）：

```json
{
  "mcpServers": {
    "egolite": {
      "type": "http",
      "url": "http://127.0.0.1:38471/mcp",
      "headers": {
        "Authorization": "Bearer <TOKEN>"
      }
    }
  }
}
```

验证步骤（Task 20 在 Intel Mac 上执行）：
1. 列出工具：默认 Key 应为 18 个核心工具；启用四项高级能力后为 22 个。
2. 任务链路：`session_create` → `navigate` 到本地回环测试页 → `snapshot` → `click`/`fill` → `screenshot` → `handoff` → 确认 Agent 调用被拒 → 管理端显式“授权恢复” → 重新 `snapshot` → `click` → `session_close`。
3. 负向：错误 Key（401）、禁用/撤销 Key（403 `key_disabled`/`key_revoked`）、未授权高级工具不出现在 `tools/list`、服务停止/暂停（403 `service_paused`）时的报错。
4. 经本机 HTTPS 反向代理验证 `https://.../mcp`；无第二台主机/VPN 时把“真实跨主机远程”标为未覆盖缺口并记录复测步骤。

## 4. Codex（模板，待 Task 20 回填实测配置）

Codex 的 MCP 服务器配置通常在 `~/.codex/config.toml`（或客户端提供的设置界面/命令）。典型 Streamable HTTP 远程服务器形态（**字段名与命令以本机 Codex 版本 `--help` 实测为准**）：

```toml
# 示例模板（Task 20 回填实测片段）
[mcp_servers.egolite]
url = "http://127.0.0.1:38471/mcp"
http_headers = { Authorization = "Bearer <TOKEN>" }
```

若客户端仅支持环境变量或 setup 命令，请把 `Authorization` 写入对应凭据配置，不要把真实 token 提交到仓库（`.mcp.json`/`config.toml` 加入本机忽略列表）。

验证与 Claude Code 相同：工具列表（18/22）、核心任务链路、接管/显式授权恢复、四项高级能力（按授权）、审计记录核对（管理端“活动历史与会话”）。

## 5. 常见接入错误

| 现象 | 原因/处理 |
| --- | --- |
| HTTP 401 `unauthorized` | 未带/错误 Bearer token；或 Key 被轮换/撤销后仍用旧 token |
| HTTP 403 `key_disabled` / `key_revoked` / `service_paused` | Key 被禁用/撤销或服务全局暂停；在管理端恢复/换 Key |
| HTTP 403 `host_not_allowed` / `origin_not_allowed` | 反向代理 Host/Origin 未加入 `allowed_hosts`/`allowed_origins` |
| HTTP 406/400 协议错误 | 客户端协议版本/头不匹配；确认客户端支持 Streamable HTTP，或按 2026-07-28 要求携带 `Mcp-Method`/`Mcp-Name`/`_meta` |
| 工具缺失 | 高级能力未授权或 `tools/list` 缓存；确认 Key scopes / advanced 后重新拉取列表 |
| 调用报 `session_handed_off` | 会话已被接管（用户控制中）；调用 `resume_request`，由用户在桌面端显式“授权恢复”后再重新 `snapshot` |
| `advanced_disabled` | 未启用对应高级能力（page_script/cdp/file_upload/file_download） |
| `profile_not_found` / `profile_ambiguous` | Key 绑定的 Profile 在运行时已移除/存在同名歧义；在管理端重新绑定运行时 Profile ID |

Task 20 验收记录将回填：客户端版本、实际配置命令/文件路径、协商协议版本与 `transport_mode`（审计中查看）、实测工具数与全链路结果。
