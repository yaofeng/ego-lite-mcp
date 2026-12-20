# Task 20 验收记录：Codex / Claude Code 客户端接入（0.1.0-internal.2 / 75b0a04 / Intel Mac）

- 状态：**通过**（客户端直连与回环 HTTPS 代理全流程）；模型驱动与真实跨主机仍为待测缺口。
- 实测时间：2026-12-19（原实测批次）；目标包：`0.1.0-internal.2`，commit `75b0a041963c7fb66365ceb2f338198a1fed6e04`，x86_64。
- 安装包：`ego-lite-mcp-0.1.0-internal.2-macos-x86_64.zip`，SHA-256 `ca32cfd3cb79d10bf9c25096add3efe0aabc2f29e96baf4788cd90c35c065427`（14,355,195 bytes）。
- 环境：Intel Mac（Darwin/x86_64，macOS 26.3.1 25D771280a，锁屏会话）；真实 `ego-browser 0.6.5.30`；临时 Key；仅操作自建 `egomcp-sess_*` Space 与回环测试页。
- 证据附件（评论 `01a28b9e-0609-72f2-81c3-b430b2cba025`）：`t23_codex_appserver_results.json`、`t23_claude_https_gpui_results.json`、`t23_audit_claude.json`、`t23_task20_evidence_summary.json`、`t23-approval-pending.png`、`t23-approval-dialog.png`、`t23-approved.png`、`t23_task20_scripts.tar.gz`。
- 复测脚本：已复核脱敏与可移植性后纳入 `scripts/client-smoke/`（见该目录 `README.md`）。

## 1. 总览

| 测试套件 | 客户端 / 路径 | 结果 | 协商协议 / 传输模式 | 审批路径 |
| --- | --- | --- | --- | --- |
| Codex 自带 app-server（客户端直连，不经模型） | `codex-cli 0.148.0-alpha.9`，隔离 `CODEX_HOME` | **33/33 PASS** | `2025-06-18` / `stateful` | 管理侧本地 IPC `approvals.decide approve` |
| Claude Code 经回环 HTTPS 反向代理 + 离屏 GPUI 显式审批 | `Claude Code 2.1.347`，隔离 `CLAUDE_CONFIG_DIR` | **32/32 PASS** | `2026-07-28` / `stateless` | GPUI History 页显式确认框点击“授权恢复（approve）” |
| 负面鉴权 / 代理 / 暂停 / 停止（含在 Claude 套件内） | HTTPS 回环代理 | 全部通过 | — | — |

> 两种客户端走不同协议版本与传输模式：Codex app-server 使用 `2025-06-18` 有状态会话（`Mcp-Session-Id`）；Claude Code 使用 `2026-07-28` 无状态请求。审计 `remote_addr` 全部为回环 `127.0.0.1:*`。

## 2. Codex 自带 app-server（33/33）

- 二进制：`codex-cli 0.148.0-alpha.9`，位于 `~/.codex/plugins/.plugin-appserver/codex`（不在 `PATH`；脚本默认按 `PATH` → 该路径查找，可用 `--codex-bin` 覆盖）。
- 隔离：独立 `CODEX_HOME`；`auth.json` 不存在，`codex login status` = `Not logged in`；清空 `OPENAI_API_KEY`/`CODEX_API_KEY`/`CODEX_ACCESS_TOKEN`。
- 实际配置命令与写入结果（以 `codex mcp add --help` 为准，CLI 写入 `bearer_token_env_var`，不是旧模板 `http_headers`）：

```bash
codex mcp add egolite --url http://127.0.0.1:<port>/mcp --bearer-token-env-var EGOLITE_TOKEN
```

```toml
[mcp_servers.egolite]
url = "http://127.0.0.1:<port>/mcp"
bearer_token_env_var = "EGOLITE_TOKEN"
```

- `codex mcp list --json`：识别为 `streamable_http`、`auth_status=bearer_token`。
- **客户端直连（不经模型）通过**：app-server JSONL 协议 `initialize`（`experimentalApi=true`）→ `mcpServerStatus/list` 返回 `serverInfo={name:"ego-lite-mcp", version:"0.1.0-internal.2"}`、恰好 18 个核心工具、无高级工具 → `thread/start {}` 无需登录成功 → `mcpServer/tool/call` 完成 17 步流程：
  `session_list → session_create → navigate(回环页) → snapshot → click → wait_for → fill → click(submit) → extract(你好，CodexT23) → screenshot → handoff → navigate 被拒(session_handed_off) → resume_request → 管理 IPC 批准 → 新 snapshot → click → extract(count=2) → session_close`。
- 审计：blocked navigate 为 `decision=deny`、`result_status=denied`、`error_code=session_handed_off`；`tools/list` 与 `tools/call` 均有审计行；`protocol_version=2025-06-18`、`transport_mode=stateful`、`remote_addr` 回环。
- **模型驱动（单独记录）**：`blocked_missing_openai_login`。`turn/start` 触发 app-server `error` 事件（`httpStatusCode: 401`，`unexpected status 401 Unauthorized: Missing bearer or basic authentication in header`，`wss://api.openai.com/v1/responses`）；`codex exec --skip-git-repo-check --json` 同样 `rc=1`、401。无登录态时模型驱动不可用，但 app-server 客户端直连列出/调用 MCP 工具完全可用，两者不混为“Codex 工具链不可用”。

## 3. Claude Code + 回环 HTTPS 代理 + GPUI 显式审批（32/32）

- 版本：`2.1.347 (Claude Code)`；隔离 `CLAUDE_CONFIG_DIR`，未设置 `ANTHROPIC_API_KEY`；真实用户 `~/.claude.json` 前后 SHA-256 不变。
- 配置命令与实际写入（隔离配置目录 `.claude.json`：`type=http`、HTTPS URL、Bearer header）：

```bash
claude mcp add --scope user --transport http egolite https://localhost:<proxy_port>/mcp \
  --header "Authorization: Bearer <TOKEN>"
```

- **CA 信任实测**：自签临时 CA 签发 `SAN=DNS:localhost, DNS:mcp.localhost, IP:127.0.0.1` 的服务器证书；sidecar `settings.update` 设 `network_mode=reverse_proxy`、`external_url=https://localhost:<proxy_port>/mcp`、`allowed_hosts=["localhost","mcp.localhost"]`、`allowed_origins` 含 `https://localhost:<port>` 与 `https://mcp.localhost:<port>`。
  - 不注入测试 CA：`claude mcp list` 失败，报 `UNABLE_TO_VERIFY_LEAF_SIGNATURE`（`Failed to connect`）。
  - 设置 **`NODE_EXTRA_CA_CERTS=<临时 CA 证书>`** 后：`claude mcp list` 显示 `Connected`，`claude mcp get egolite` 显示 HTTPS URL。
- **完整流程通过**：`claude -p --output-format stream-json --verbose --mcp-config ... --strict-mcp-config --allowedTools <18 个核心工具>`：
  1. 第一部分：`session_create → navigate → snapshot → click(#start-btn) → wait_for → fill(ClaudeT23) → click(#submit-btn) → extract(你好，ClaudeT23) → screenshot → handoff → navigate 被拒(session_handed_off) → resume_request`；stream init 报 18 个 `mcp__egolite__*` 工具、无高级工具。
  2. **GPUI 显式审批恢复**（离屏验收 harness 驱动真实 `75b0a04` sidecar + 真实 ego-browser，**非 IPC 自动批准**）：`waiting_user` 待审批在 UI 中 1.8ms 内出现且保持 `awaiting_user_approval`；History 页打开显式确认框（剩余 37s）；点击绿色“授权恢复 (approve)”按钮后 5.9ms 变为 `approved`、会话 `active`、`fresh_read_required=true`；审计 `session.resumed`：`decision=allow`、`result_status=success`、`params_redacted={"actor":"local_user","approval_id":"appr_d40398b85cb7b9ce","before":"waiting_user","after":"active","session_id":"sess_f7fc6dd164bee319"}`。
  3. 第二部分：`snapshot → click(#start-btn) → extract(#count=2) → session_close` 成功。
- 审计：`protocol_version=2026-07-28`、`transport_mode=stateless`、`remote_addr` 全部回环；`session_close` 成功。
- 负面与代理边界：HTTPS 错误 Key 401 `invalid_api_key`；禁用 Key 403 `key_disabled`；`Host: evil.example` 403 `host_not_allowed`；`Origin: https://evil.example` 403 `origin_not_allowed`；允许 Origin 200；全局暂停 403 `service_paused`、恢复后 200；sidecar 停止后直连 `Connection refused`、经代理返回 502；默认 Key 仅 18 核心工具。

## 4. 清理与脱敏核对

- 自建 `egomcp-sess_*` Space 全部清理：验收前 `count=5 own=0 user=5`，验收后 `count=5 own=0 user=5`；临时 sidecar、harness、app-server 与代理进程全部退出，临时目录删除。
- 结果 JSON 已核对无 token / Authorization / 用户主目录 / 主机名泄漏（仅见 `egomcp_<redacted>`、`<home>`、`<tmp>` 等占位符）；`t23_audit_claude.json` 中无明文 Key 或 Bearer。
- 原始脚本复核后移入 `scripts/client-smoke/`：去掉 `/private/tmp`、旧工作区 `m2-*` 等硬编码路径与 `t23_*` 模块名依赖；路径/输出/预期版本全部改为参数或环境变量；增加 `/home/*` 与 Windows `C:\Users\*` 脱敏；GPUI harness 改为显式外部参数（`--harness-bin` + `--gui-tools`），缺失时预检退出 2 并提示，不会静默改用 IPC 批准。
- 移植性验证（本 Linux 开发环境）：`python3 -m py_compile scripts/client-smoke/*.py` 与 `--help`/缺失前置条件预检通过；真实客户端重跑需在已安装 Claude Code/Codex 与 GPUI harness 的 macOS 主机执行（见 `scripts/client-smoke/README.md`）。

## 5. 待测缺口与复测步骤

| 缺口 | 现状 | 复测条件 / 步骤 |
| --- | --- | --- |
| Codex 模型驱动可用性 | 隔离环境无 OpenAI 登录，仅记录 401 `blocked_missing_openai_login` | 在已登录 OpenAI 的 Codex 环境设置 `EGOLITE_TOKEN`，运行 `scripts/client-smoke/codex_appserver.py` 并核对 `turn/start` 是否进入 MCP 工具调用；与客户端直连结果分开记录 |
| 真实跨主机 / VPN 远程 | 本机仅验证回环 `localhost` HTTPS 代理（`remote_addr` 全回环） | 主机 A：真实受信证书/域名 + HTTPS 反向代理 + sidecar `reverse_proxy` 的 `allowed_hosts/allowed_origins`；主机 B：安装客户端（Claude Code 注入系统/`NODE_EXTRA_CA_CERTS` 信任的 CA；Codex 配置 URL）跑完整流程，核对审计 `remote_addr` 非回环且协议/传输模式一致 |
| Apple Silicon（arm64）真机 | 仅静态校验通过，待 arm64 主机实跑 | 按 `docs/acceptance/apple-silicon.md` / `scripts/verify-platform.sh` 复测，并在该机重跑 `scripts/client-smoke/` |
| 原生窗口手动交互 | 本轮 GPUI 审批由离屏验收 harness 驱动真实渲染/点击；锁屏环境未做真窗口鼠标交互 | 解锁会话后在真实窗口重复打开确认框→点击“授权恢复/拒绝”→核对提示与审计，并记录截图 |