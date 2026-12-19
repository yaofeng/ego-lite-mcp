# 客户端接入复测脚本（Task 20）

用于在 Intel/Apple Silicon Mac 上复测 EgoLite MCP 与真实 MCP 客户端（Codex 自带 app-server、Claude Code）的接入。
脚本来自 2026-12-19 Intel Mac 对 `0.1.0-internal.2`（`75b0a04`）的实测，已去除个人工作区硬编码路径并复核脱敏；仅使用临时 Key、回环测试页与自建 `egomcp-sess_*` Space，结束后清理。

## 文件

| 文件 | 对应原始附件脚本 | 作用 |
| --- | --- | --- |
| `common.py` | `t23_common.py` | 临时 sidecar IPC、MCP 客户端、回环测试页、OpenSSL 临时 CA/证书、TLS 回环反向代理、脱敏 |
| `codex_appserver.py` | `t23_codex_appserver.py` | Codex 自带 app-server：真实 `codex mcp add`、`mcpServerStatus/list`、`mcpServer/tool/call` 全流程；客户端直连与模型驱动分开记录 |
| `claude_https_gpui.py` | `t23_claude_https_gpui.py` | Claude Code 经回环 HTTPS 反向代理全流程 + 离屏 GPUI 显式审批恢复 + 负面鉴权/代理检查 |
| `gui_vision.py` | `gui_vision.py` | 离屏 GPUI 2x 截图像素扫描（1280×800@2x → 640×400，定位审批模态按钮，macOS `sips`） |
| `g2lib.py` | T25 附件 `gui-tools/g2lib.py` | 便携离屏驱动 JSONL 客户端（去掉硬编码工作区路径） |

## 前置条件

1. 已解包安装包（如 `EgoLiteMCP.app`，内含 `Contents/Resources/egomcp`）；用 `--app` / `--egomcp`（或 `EGOMCP_APP` / `EGOMCP_BIN`）指定。
2. 本机真实 `ego-browser`（默认在 `PATH` 查找，再尝试 `~/.local/bin/ego-browser`；可用 `--ego-browser` / `EGO_BROWSER` 覆盖）。
3. Claude Code CLI：默认在 `PATH` 查找，再尝试 `~/.local/bin/claude`；可用 `--claude-bin` / `CLAUDE_BIN` 覆盖。脚本使用隔离 `CLAUDE_CONFIG_DIR`，不修改用户 `~/.claude.json`，不设置 `ANTHROPIC_API_KEY`。
4. Codex 自带二进制：默认在 `PATH` 查找，再尝试 `~/.codex/plugins/.plugin-appserver/codex`；可用 `--codex-bin` / `CODEX_BIN` 覆盖。脚本使用隔离 `CODEX_HOME`，不读取用户 OpenAI 登录态。
5. `claude_https_gpui.py` 的 GPUI 显式审批段需要离屏 GPUI 验收驱动（源码已在本仓库，见 `scripts/offscreen-driver/README.md`）：
   - 构建：`cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance --offline`；
   - `--harness-bin` / `CLIENT_SMOKE_HARNESS_BIN`：`desktop/target/debug/acceptance`；
   - `--gui-tools` / `CLIENT_SMOKE_GUI_TOOLS`：包含 `g2lib.py` 的目录（默认使用本目录 `scripts/client-smoke`，已内置便携 `g2lib.py`）。
   缺少 harness 时脚本在预检阶段以退出码 2 停止，并提示所需参数；不会静默改用 IPC 自动批准。
6. 系统工具：`python3`、`openssl`、`curl`、macOS `sips`（仅 GPUI 截图扫描使用）。

## 运行

```bash
# 结果默认写入 <repo>/build/client-smoke/{results,logs,screenshots}；工作目录默认每次新建临时目录并自动删除
python3 scripts/client-smoke/codex_appserver.py \
  --app /tmp/install/EgoLiteMCP.app \
  --ego-browser "$(command -v ego-browser)" \
  --expect-version 0.1.0-internal.2 --expect-commit 75b0a04

python3 scripts/client-smoke/claude_https_gpui.py \
  --app /tmp/install/EgoLiteMCP.app \
  --ego-browser "$(command -v ego-browser)" \
  --claude-bin "$(command -v claude)" \
  --harness-bin /path/to/gpui-acceptance-harness \
  --gui-tools /path/to/gpui-harness-tools \
  --expect-version 0.1.0-internal.2 --expect-commit 75b0a04
```

可选参数：`--out DIR`（结果目录）、`--base-dir DIR`（固定工作目录，不自动删除）、`--keep`（保留自动创建的临时工作目录）。
退出码 `0` 表示全部断言通过；`1` 表示有断言失败或执行错误；`2` 表示前置条件缺失。

## 断言与协议记录（与实测一致）

- **Codex app-server（33 项）**
  - 配置：`codex mcp add egolite --url <url> --bearer-token-env-var EGOLITE_TOKEN`，写入 `CODEX_HOME/config.toml` 的 `bearer_token_env_var`；`codex mcp list --json` 识别 `streamable_http` + `bearer_token`。
  - 客户端直连（不经模型）：`initialize` → `mcpServerStatus/list`（18 个核心工具、无高级工具）→ `thread/start`（无需登录）→ `mcpServer/tool/call` 完整流程（session/navigate/snapshot/click/wait_for/fill/extract/screenshot/handoff/被拒 navigate/resume_request/管理 IPC 批准/新 snapshot/click/close）。
  - 审计：实测 Codex app-server 协商结果为 `protocol_version=2025-06-18`、`transport_mode=stateful`、`remote_addr` 回环；blocked navigate 记录 `deny/denied/session_handed_off`。
  - 模型驱动（单独记录，不与直连混淆）：隔离 `CODEX_HOME` 无 OpenAI 登录时 `turn/start` 与 `codex exec` 均记录为 `blocked_missing_openai_login`（401），需在已登录环境另测。
- **Claude Code + HTTPS 回环代理 + GPUI 显式审批（32 项）**
  - 配置：`claude mcp add --scope user --transport http egolite https://localhost:<port>/mcp --header "Authorization: Bearer <redacted>"`，写入隔离 `CLAUDE_CONFIG_DIR/.claude.json`。
  - CA 信任：不注入测试 CA 时 `claude mcp list` 失败（`UNABLE_TO_VERIFY_LEAF_SIGNATURE`）；设置 `NODE_EXTRA_CA_CERTS=<临时 CA 证书>` 后 `✔ Connected`。
  - 完整流程：两次 `claude -p --output-format stream-json --verbose` 调用间，由离屏 GPUI 验收驱动在 History 页打开 620px 居中授权模态框并点击 `approval_primary`（浅色 `#b45309` / 深色 `#d88a2d`）“授权并继续”，而非 IPC 自动批准；核对 `session.resumed` 审计 `actor=local_user` + `approval_id` 与 `fresh_read_required=true`。`gui_vision.py` 按 1280×800@2x → 640×400 缩放定位，并将按钮色条行间距合并阈值调为 8px（适配新审批按钮渲染行距）。
  - 审计：`protocol_version=2026-07-28`、`transport_mode=stateless`、`remote_addr` 回环；负面覆盖错误 Key 401、禁用 Key 403、坏 Host/Origin 403、暂停 403/恢复 200、服务停止后直连拒绝/代理 502。
- 所有结果 JSON 在落盘前经 `common.sanitize_obj` 脱敏：`egomcp_*` token、`Authorization` 头、用户主目录（`/Users/*`、`/home/*`、`C:\Users\*`）、邮箱、`.local` 主机名、临时/输出/仓库路径均替换为占位符；结果中不写原始 token。

## 可移植性与限制

- 无硬编码用户目录或旧工作区路径：所有路径来自参数/环境变量，默认输出在仓库 `build/client-smoke/`（已忽略），默认工作目录为 `mkdtemp` 并自动清理。
- `claude_https_gpui.py` 依赖离屏 GPUI harness（`--harness-bin` + `g2lib.py`）；未配置时预检失败并提示。该脚本面向 macOS。
- Codex 模型驱动需要 OpenAI 登录，脚本只记录 401 结果，不伪造通过。
- 真实跨主机/VPN 远程访问未覆盖；两机复测步骤见 `docs/clients.md` §5 与 `docs/acceptance/clients.md`。