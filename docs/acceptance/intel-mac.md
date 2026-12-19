# Task 19 验收记录：Intel Mac 真机集成验证（0.1.0-internal.2 / 75b0a04）

- 状态：**通过**（Intel Mac x86_64）；arm64、Apple Silicon、Windows 与最低 macOS 版本仍待真机验证（Task 21）。
- 最终固定提交：`75b0a041963c7fb66365ceb2f338198a1fed6e04`（短 `75b0a04`），版本 `0.1.0-internal.2`。
- 实测主机：Intel Mac（Darwin/x86_64，macOS 26.3.1 25D771280a，Intel i5-1038NG7，锁屏会话）；Go 1.26.12 darwin/amd64；rustc/cargo 1.100.1；`ego-browser 0.6.5.30`（app 0.6.5.32、指南 v2.3.1、Profile `Default`，用户原有 5 个 Space）。
- 本记录归档自 Intel Mac 测试批次的脱敏证据（评论 `01a28b8d-9f8c-7126-8949-b7aa51417c7b`、`01a28b57-9814-796d-b802-79274d89afb6`、`01a28b36-138b-793e-8d06-44cec1c403da`、`01a28b8f-17a3-7685-a5be-0116464f5824`）；可复现入口见 `scripts/verify-real-ego.sh`。

## 1. 安装包与提交核对（75b0a04）

| 项 | 值 |
| --- | --- |
| 版本 / commit | `0.1.0-internal.2` / `75b0a04` |
| 构建主机 / 时间 | Darwin/x86_64 / `2026-12-18T23:27:07Z` |
| `build-info.txt` | `version=0.1.0-internal.2 arch=x86_64 commit=75b0a04 platform=macos` |
| `egomcp --version` | `egomcp 0.1.0-internal.2 (commit 75b0a04, built 2026-12-18T23:27:07Z)` |
| `Info.plist` | `CFBundleShortVersionString=0.1.0-internal.2`、`CFBundleVersion=2`、`LSMinimumSystemVersion=13.0` |
| sidecar `system.status` | 三个套件（t19_core / t22_domain / t22_extra）均为 `version=0.1.0-internal.2, commit=75b0a04` |
| 打包校验 | `scripts/test-package-scripts.sh` 7/7 PASS；`scripts/package-internal.sh --all-arches` PKG_RC=0；x86_64 `runtime=tested status=pass`，arm64 `runtime=pending status=pass` |

产物 SHA-256（独立重算与 `dist/SHA256SUMS.txt` 一致）：

| 产物 | 大小（bytes） | SHA-256 |
| --- | --- | --- |
| `ego-lite-mcp-0.1.0-internal.2-macos-x86_64.zip` | 14,355,195 | `ca32cfd3cb79d10bf9c25096add3efe0aabc2f29e96baf4788cd90c35c065427` |
| `ego-lite-mcp-0.1.0-internal.2-macos-x86_64.dmg` | 15,916,284 | `3205192d079929ac73bb4b613f07f838b94366f1abd5b0a71492af2e1c819557` |
| `ego-lite-mcp-0.1.0-internal.2-macos-arm64.zip` | 13,514,432 | `37f45a71401572ff232332443a87b456e9f40eb8519da6f06f839969fd74a6a9` |
| `ego-lite-mcp-0.1.0-internal.2-macos-arm64.dmg` | 14,864,662 | `f88e2c7a6a269f3f0f4b6077eed83fc05b616c2e0988e30920deaaf7df794962` |

- 两份 ZIP 各拆为 4 个有序分卷（每卷 ≤ 4,194,304 bytes）；重组 SHA-256 与原始 ZIP 完全一致（x86_64 分卷 4,194,304×3 + 1,772,283；arm64 4,194,304×3 + 931,520）。分卷清单 `75b0a04-split-SHA256SUMS.txt`。
- arm64 包：静态校验 PASS（Mach-O arm64、Info.plist 一致），**待 arm64 真机运行**。

## 2. 最终回归结果（75b0a04，共 98/98 PASS）

| 套件 | 结果 | 证据 |
| --- | --- | --- |
| Task 19 核心套件（`t19_core`） | **56/56 PASS** | `t22-core-75b0a04-assertions.txt`、`t22-75b0a04-evidence.tar.gz` |
| 定向域名套件（`t22_domain`） | **28/28 PASS** | `t22-domain-75b0a04-assertions.txt` |
| 加测套件（`t22_extra`） | **14/14 PASS** | `t22-extra-75b0a04-assertions.txt` |

### 2.1 核心套件（56/56）覆盖

- **环境与 doctor**：无残留自建 Space；`Doctor` 兼容（`cli_available=true`，`run_version=0.6.5`，`skill_version=2.3.1`，`probe_ok=true`，`compatible=true`，无 warnings）。
- **工具面**：默认 Key `tools/list` 返回 18 个核心工具、0 个高级工具（`page_evaluate`/`cdp_command`/`file_upload`/`file_download` 不可见）。
- **18 核心工具全链路**：`session_create`（Profile `Default`，Space `egomcp-sess_*`）→ `session_list` → `navigate` → `page_info` → `snapshot` → `tabs_list`/`tab_new`/`tab_select`/`tab_close` → `click` → `wait_for` → `fill` → 提交点击 → `extract`（`你好，测试员T22`）→ `screenshot`（session_cache，`screenshots.get` 返回 37,184 bytes、1495×817 PNG）→ `batch_steps`（4/4 成功）→ `handoff`（`waiting_user`/`agentDelegatedToUser`）→ 接管期间 `navigate` 被拒 `session_handed_off` → `resume_request` → `approvals.decide approve`（IPC）→ 旧 snapshot 拒绝 `snapshot_required` → 新 snapshot → click → `session_close` → 关闭后截图缓存清除（`screenshot_not_found`）。
- **Space 不变性**：会话关闭后 Space 仍为 `count=5, own_count=0, user_count=5`。
- **4 并发会话无串页**：4 个自建 Space 同时创建并各导航到唯一 marker 页面；每会话 `snapshot`/`extract` 仅含自身 marker、无交叉泄漏；全部关闭后自建 Space 归零。
- **同会话串行**：同会话两次调用墙钟 2.383s / 1.186s，审计 `navigate` 3 行、串行执行。
- **超时 / 取消 / 进程树**：`wait_for` 超时 0.781s 返回 `upstream_error` 且无残留子进程；`sessions.cancel` 取消在途 `wait_for` 并杀掉 ego-browser 子进程树（取消前树存在、取消后无残留）；`system.cancel_children` 同样清理进程树；取消后 sidecar 健康。
- **域名规则**：直接越域 `navigate` 拒绝 `domain_not_allowed`；同域页面启动后经本地 302 跳转到 `localhost` 时，`navigate` **当次**返回 `domain_not_allowed`、状态 `domain_blocked`、`current_url` 不更新；后续 `page_info`/`snapshot`/`click` 均 `domain_not_allowed`；`session_close` 仍可安全关闭。
- **截图存储模式**：`persistent` 落盘、关闭会话后仍可读取（45,004 bytes）；`none` 返回 `screenshot_storage_disabled`。
- **审计**：84 行覆盖全部 18 个核心工具的 `tools/call`，`tools/list` 有审计行；响应/审计无越域页面内容或 token 泄漏。

### 2.2 定向域名套件（28/28，75b0a04 专项）

- **预设白名单新会话首次导航**：临时 Key `allowed_domains=["127.0.0.1"]`，新建会话初始标签实测为 `chrome://newtab/`；首次允许 `navigate /page/safe/first` 成功且 `state=active`；回环日志记录请求路径。
- **同域 302**：`navigate` 成功、`state=active`、落地页内容可读；延迟跳转后读取正常。
- **越域 302 当次阻断**：同一会话导航 `/redirect?name=fresh302&to=localhost`，回环日志确认实际请求 `/redirect` 并跟随到 `/page/cross/fresh302`；当次调用返回 `domain_not_allowed`、`state=domain_blocked`、`current_url` 保持允许页；响应仅 `error_code`/`message`，无页面内容/sentinel/`CrossSecret`。后续 9 类读取/动作均被拒且无内容；审计 8 行为 `decision=deny`/`result_status=denied`/`error_code=domain_not_allowed`/`result_summary={"error_code":"domain_not_allowed"}`，无 sentinel/标题泄漏；`session_close` 安全关闭（审计 1 行），关闭后返回 `session_closed`。
- **新标签**：同域 `tab_new` 成功；越域 `tab_new` 当次 `domain_not_allowed`、进入 `domain_blocked`、不返回 `tab_id`、无内容；后续读取被拒；安全关闭。
- **批量导航 `batch_steps`**：同域成功（2/2）；越域当次失败并 `domain_not_allowed`，后续步骤标记 skipped 且未触达运行时（回环日志仅有越域请求）；步骤审计 `denied/domain_not_allowed` + `skipped`，无内容泄漏；安全关闭。
- **`wait_for` 等待期间跳转**：跳转发生当次返回 `domain_not_allowed`、`domain_blocked`、无内容字段；审计 `deny/denied/domain_not_allowed` 仅错误码；后续读取被拒；安全关闭。
- **空闲延迟跳转**：首次读取即触发阻断且无内容；后续读取不再触达运行时；7 条读取审计全部 deny 且无 sentinel；安全关闭。
- 清理：前后 `count=5, own_count=0, user_count=5`。

### 2.3 加测套件（14/14，75b0a04 专项）

- **显式内部地址拒绝**：`navigate` 对 `chrome://newtab/`、`chrome://settings/`、`about:blank`、`file:///etc/hosts`、`data:`、`javascript:` 全部 `domain_not_allowed`（`only http/https URLs are allowed`），状态保持 `active`、`current_url` 与标签列表不变、回环服务无新增请求；`tab_new` 对内部地址同样拒绝且不返回 `tab_id`、状态不变；11 条审计均为 `deny/denied/domain_not_allowed`；随后允许的 `navigate`/`tab_new` 仍成功（运行时未被触碰）。
- **`wait_for` 同域超时**：对照组与白名单会话返回一致的 `upstream_error` 及原始消息（`page.waitForFunction timed out after 1200ms ...`），状态保持 `active`，落地安全页可读；审计 `wait_for` 为 `allow/error/upstream_error`，`result_summary={"error_code":"upstream_error"}`。
- **`wait_for` 越域延迟跳转 + 超时**：1200ms 延迟跳转、`timeout_ms=2200`，实测等待 2.981s（已走超时路径）；当次返回 `domain_not_allowed`、`domain_blocked`；响应仅 `error_code`/`message`（`navigation reached a disallowed URL: host localhost is not allowed`），无超时原文/sentinel/跳转 URL/标题；审计 `wait_for` 为 `deny/denied/domain_not_allowed` 且仅错误码；后续读取被拒；安全关闭后 `session_closed`。

## 3. 恢复、异常与 GUI 审批实测（早期轮次与 75b0a04 复核）

### 3.1 恢复与异常场景 17/17（`5a0fc56` 批次）

> `5a0fc56` 之后 `238c066`/`75b0a04` 仅修改域名校验与 `wait_for` 超时复核路径；恢复/崩溃路径未改动，75b0a04 未单独重跑本套件。

- **浏览器未运行**（退出码 1 的 stub 与不存在的 CLI）：`session_create`/`profiles.list` 映射 `upstream_error`；缺失 CLI 映射 `upstream_unavailable`。测试未停止用户真实 ego-lite。
- **sidecar 崩溃恢复**：SIGKILL sidecar 后在途 `wait_for` 中断（`RemoteDisconnected`），遗留 CLI 子进程由测试清理；重启后 A/B 会话均为 `interrupted`、pending approval 过期、在途审计标记 `interrupted_unknown`（in_progress 0）；不重放原调用（审计行数 9→9，active_children=0）。
- **`sessions.recover` 不重放**：A 会话恢复为 `active`、清空 snapshot、`fresh_read_required=false`，旧 snapshot 返回 `stale_snapshot_ref`，重新 snapshot 后可继续并关闭；B 会话恢复为 `waiting_user`、不自动 takeover；过期审批调用返回 `approval_expired`，会话保持 `waiting_user`，可本地关闭；自建 Space 清理后 5/0/5。

### 3.2 GUI 审批 20/20（`5a0fc56` 批次；75b0a04 由 Task 20 GPUI 复核）

- **approve**：待审批在 UI 中 42.1ms 内同步；须显式点击“打开授权确认框”；点击绿色“授权恢复（approve）”后 6.5ms 会话 `active`、`fresh_read_required=true`、snapshot 清空；MCP 旧 snapshot 返回 `snapshot_required`，新 snapshot 后可 click/wait_for/extract 并关闭。
- **reject**：点击红色“拒绝恢复（reject）”后 6.3ms 会话保持 `waiting_user`、`fresh_read_required=false`；MCP 调用仍 `session_handed_off`；本地 `session_close` 允许。
- **expire**：倒计时归零后对话框标记已过期、绿/红按钮消失仅保留“关闭”；sidecar `approvals.decide approve` 返回 `approval_expired`，会话保持 `waiting_user`。
- **75b0a04 复核**：Task 20 Claude Code 套件在 75b0a04 上再次通过离屏 GPUI 显式审批恢复（待审批 1.8ms 可见且未自动批准；点击 approve 后 5.9ms 变为 `approved`/`active`/`fresh_read_required=true`；审计 `session.resumed` `actor=local_user` + `approval_id`），详见 `docs/acceptance/clients.md` §3。

## 4. 缺陷与修复时间线（Task 19 实测驱动）

| 轮次 / 提交 | 实测结果 | 发现 / 修复 |
| --- | --- | --- |
| `5a0fc56`（0.1.0-internal.1） | 核心 55/56；恢复 17/17；GUI 20/20 | 发现本地域 302 在 `navigate` 当次未拦截（下次动作才拦）；`0.1.0-internal.1` 暂停分发 |
| `238c066`（0.1.0-internal.2） | 核心 55/56；域名 27/28；门禁失败 | 修复 302/新标签/批量/延迟跳转/读取前复核；引入新回归：预设白名单新会话首次 `navigate` 因初始 `chrome://newtab/` 被误判越域 |
| `75b0a04`（0.1.0-internal.2） | **核心 56/56；域名 28/28；加测 14/14（98/98）** | 精确跳过初始 `chrome://newtab/` 占位页、显式内部地址仍拒绝、`wait_for` 超时路径补复核；通过并要求交付分卷 |

（G2 阶段的操作反馈/终态显示缺陷修复 `ff89336 → 646d843 → 88eb854` 见 `docs/desktop-management.md`；本轮 75b0a04 回归未发现新的管理端缺陷。）

## 5. Task 19 验收项对照

| 验收项 | 结果 | 证据 / 说明 |
| --- | --- | --- |
| doctor 版本检查 | PASS | `t19_core` `doctor.compatible`（CLI 0.6.5、skill 2.3.1） |
| 18 核心工具全链路 | PASS | `t19_core` chain.* 与 `all_18_core_tools` |
| 4 Space 并发无串页 | PASS | `t19_core` `concurrency.*`（4 会话唯一 marker 无交叉） |
| 同会话串行 | PASS | `t19_core` `serial.*` |
| 取消/超时/杀进程树 | PASS | `t19_core` `cancel.*`（含 `system.cancel_children`） |
| 浏览器未运行 | PASS | `t19_recovery` `browser_not_running.*`（stub/缺失 CLI） |
| 运行时崩溃后恢复 | PASS | `t19_recovery` `crash.*` + `recover.*`（不重放） |
| 重启后 `sessions.recover` 不重放 | PASS | `t19_recovery` `recover.*` |
| GUI 接管授权/拒绝/过期 | PASS | `t19_gui` 20/20（5a0fc56）；75b0a04 GPUI 审批见 Task 20 |
| 域名本地重定向阻断 | PASS | `t19_core` `domain.*`；`t22_domain` 28/28；`t22_extra` 14/14 |
| 截图存储模式 | PASS | `t19_core` `shots.*`（persistent 跨关闭可读、none 禁用） |
| 关闭会话后用户 Space 不变 | PASS | 前后均 `count=5 own=0 user=5` |
| 清理自建 Space | PASS | 所有套件结束 `own_count=0` |
| 失败必须修复并复跑 | PASS | `5a0fc56`→`238c066`→`75b0a04` 三次复跑后 98/98 |

## 6. 证据与复现

- 75b0a04 证据：`t22-core-75b0a04-assertions.txt`、`t22-domain-75b0a04-assertions.txt`、`t22-extra-75b0a04-assertions.txt`、`t22-75b0a04-evidence.tar.gz`（含脱敏结果 JSON、stdout 日志与测试脚本）、`75b0a04-SHA256SUMS.txt`、`75b0a04-VERIFICATION.txt`、`75b0a04-independent-SHA256-check.txt`、`75b0a04-package-commit-verification.txt`、`75b0a04-split-SHA256SUMS.txt`。
- 早期轮次证据：`T19-round2-evidence.tar.gz`（5a0fc56 核心/恢复/GUI/任务 20 与 92b6c78 打包）、`t21-238c066-evidence.tar.gz`（238c066 回归失败分析）、`t19-5a0fc56-evidence.tar.gz`。
- 复现入口：`scripts/verify-real-ego.sh --ego-browser "$(command -v ego-browser)"`（自动定位/构建 `bin/egomcp`、`bin/testpage`、`bin/egosmoke`，用隔离数据目录 + 临时 Key 执行真实 ego-lite 快速集成链路与 `scripts/e2e_m1.py`，记录 doctor、Space 数量前后、清理结果与报告；Linux 上可用 `--allow-fake-ego` 以 fakeego 自测脚本本身）。完整 98 项拆分套件与 GPUI 离屏审批由测试智能体的验收 harness 执行；本脚本覆盖可独立复现的核心真实 ego 链路。

## 7. 未覆盖与后续缺口

| 缺口 | 说明 | 计划 |
| --- | --- | --- |
| arm64 真机运行 | 仅完成静态校验（Mach-O arm64、Info.plist、build-info） | Task 21：Apple Silicon 实机安装 arm64 包，运行 `scripts/verify-platform.sh`，见 `docs/acceptance/apple-silicon.md` |
| 最低 macOS 版本 | 仅 macOS 26.3.1 实测；`LSMinimumSystemVersion=13.0` 仍为策略值 | Task 21：在最低可得 macOS（13/14/15）运行完整冒烟，见 `docs/acceptance/macos-min.md` |
| Windows 11 x64 | 本开发环境完成 Go 交叉编译与 Rust `cargo check`（真实 `llvm-rc`）；未在 Windows 运行/打包 | Task 21：原生构建并实机验收，见 `docs/acceptance/windows-11.md` |
| 真窗口鼠标/托盘交互 | 测试主机锁屏，GUI 流程用离屏 GPUI harness 驱动真实视图与渲染像素；原生进程/生命周期检查 7/7 通过（单实例拒绝、单 sidecar、`kill -9` 后 sidecar 退出、死锁回收、无残留） | 解锁会话后按 `scripts/verify-platform.sh` 人工清单复核窗口/托盘 |
| 真实跨主机 / VPN 远程 | 仅回环 TLS 代理 | Task 20 附录步骤；见 `docs/acceptance/clients.md` §5 |
| 多 Profile 隔离 | 真机仅 1 个 `Default` Profile | 需用户授权创建临时 Profile 后补测 |
| 公开站点 / iframe / 弹窗 / 上传下载真机 | 使用回环测试页与 fakeego 场景；部分高级能力由 `e2e_m1.py`/测试夹具覆盖 | 如需指定只读公开站点，另行安排 |

## 8. 清理与脱敏

- 所有测试仅使用隔离数据目录、临时 Key、自建 `egomcp-sess_*` Space 与回环测试页；用户原有 5 个 Space 保持 `5/0/5`，测试 sidecar 与编译进程全部退出，临时目录删除。
- 证据包已脱敏：绝对用户/工作区/临时路径替换为 `<home>`/`<workdir>`/`<tmp>`，API token 与 `Authorization` 头不落盘；原始 `state.db`、Key 文件与用户数据未包含。