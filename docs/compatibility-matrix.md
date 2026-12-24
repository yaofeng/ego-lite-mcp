# 兼容性与平台矩阵（0.1.0-internal.2）

> 只声明已实际构建/运行验证的结果；未验证项明确标为缺口，由 Task 19/20/21 在真机补齐。

## 1. 构建与运行状态

| 平台 / 架构 | 构建目标 | 本轮（Linux CI 宿主）结果 | 原生验证状态 |
| --- | --- | --- | --- |
| macOS Intel（x86_64） | `darwin/amd64` Go sidecar + `x86_64-apple-darwin` GPUI | 原生构建 `0.1.0-internal.2`（`75b0a04`）x86_64 zip/dmg；`package-internal.sh --all-arches` PKG_RC=0、x86_64 `runtime=tested status=pass` | **已实机验证**：macOS 26.3.1 Intel，Task 19 回归 98/98 通过（核心 56 + 域名 28 + 加测 14），G2 离屏验收通过；见 `docs/acceptance/intel-mac.md` |
| macOS Apple Silicon（arm64） | `darwin/arm64` Go sidecar + `aarch64-apple-darwin` GPUI | 原生构建 arm64 zip/dmg；静态校验 PASS（Mach-O arm64、Info.plist、build-info），`runtime=pending` | **未在 Apple Silicon 实机运行**（Task 21）；复测脚本 `scripts/verify-platform.sh`，见 `docs/acceptance/apple-silicon.md` |
| Windows 11 x64 | `windows/amd64` Go sidecar + `x86_64-pc-windows-msvc` GPUI | Go `windows/amd64` 交叉编译通过（egomcp/egosmoke/fakeego PE32+ x86-64）；Rust 交叉 `cargo check --target x86_64-pc-windows-msvc`（含 `--tests`）在**干净构建目录**用**真实 LLVM 18.1.3 `llvm-rc`**通过（`gpui.lib` 为 1460B `MSVC .res` 含 manifest）；`scripts/verify-platform.ps1` 语法与 `-StaticOnly` 本地自检通过 | **已实机验证（2026-12-24，修复后）**：Windows 11 x64，MSVC 14.44.35207 + Windows SDK 10.0.26100.0 本地构建，verify-platform.ps1 68 PASS / 0 FAIL / 6 MANUAL；见 `docs/acceptance/windows-11.md` §5 与 §9 |
| Linux x86_64（开发/CI） | `linux/amd64` Go sidecar + 自检二进制 | Go 全量测试通过；`egosmoke` 对真实 `egomcp`+`fakeego` 通过；安装目录 `.app` 布局解析 + 迁移后冒烟通过；GPUI 窗口不构建（仅用于 IPC/模型/脚本验证） | 非目标发布平台；GPUI 窗口不可用 |

- 当前 Go 构建：`go1.26.x`，`CGO_ENABLED=0 -trimpath`，sqlite 使用纯 Go `modernc.org/sqlite`。
- 当前 Rust 构建：`rustc/cargo 1.100.1`；GPUI `0.3.0` / `gpui_platform 0.3.0` / `tray-icon 0.28.0`。
- 本轮 Go 交叉编译目标：`darwin/amd64`、`darwin/arm64`、`windows/amd64`、`linux/amd64` 均成功产出 sidecar + egosmoke 并生成带 SHA-256 的 sidecar 暂存包（见交付评论与 `dist/SHA256SUMS.txt`）。**完整 GUI 包（.app/.dmg/Windows zip）无法在 Linux 链接原生框架**，须由原生构建脚本在对应平台生成；不要将 sidecar 暂存包当作完整安装包。

## 2. 运行时依赖

| 组件 | 最低/验证版本 | 说明 |
| --- | --- | --- |
| macOS | Info.plist 声明 `LSMinimumSystemVersion 13.0`（策略值）；实际运行验证：macOS 26.3.1 (a) Intel x86_64 | 旧版本（13/14/15）未实测，Task 21 在可得最低版本运行后更新；未实测前不宣称支持旧系统 |
| Windows | Windows 11 x64（目标） | Windows 11 x64 修复后实机自动验收已通过（2026-12-24，verify-platform.ps1 68 PASS / 0 FAIL / 6 MANUAL，见 §9 与 `docs/acceptance/windows-11.md` §5）；MSVC 14.44 + Windows SDK 10.0.26100.0 本地构建也通过 |
| ego-lite / ego-browser | 已实测 CLI 0.6.5.30、指南 v2.3.1（最低指南 `>=2.3.0`）；`createProfile(name)` 需 ego-lite ≥ 0.6.4.22 | 真实运行时 `profiles()` 返回 `{id, name, isDefault}`；`createProfile(name)` 返回 `{id, name}`（旧版缺失时返回 `profile_create_unsupported`）；`createTaskSpace(name,{profileId})`；截图返回 PNG 路径；多标签 `task.tabs()/task.page(label)`；要求本机已安装并登录 |
| Go | 1.26+（构建/运行 sidecar） | 仅打包/开发需要；最终用户机器不需要 Go |
| Rust | 1.100.1（构建桌面端） | 仅源码构建需要；安装包不含 Rust |
| 浏览器/ego 扩展 | 由本机 ego-lite 提供 | Windows/macOS 遵循 ego-lite 支持矩阵 |

## 3. 协议与客户端兼容

| 项 | 支持状态 |
| --- | --- |
| MCP Streamable HTTP 2026-07-28（无状态） | 已实现并通过 fakeego e2e 与真机 MCP 12 步验收；需要 `Mcp-Method`/`Mcp-Name`/`_meta` |
| MCP 2025-11-25 / 2025-06-18 / 2025-03-26（有状态 `Mcp-Session-Id`） | 已实现；2025-06-18 状态流在 e2e 中验证 |
| 内嵌 frps / frpc 接入（PPY-49） | 已实现：官方 `fatedier/frp v0.72.1` 以 Go 库内嵌，默认关闭；桌面端「内网穿透」工作区（草稿/已生效、多 frpc 对外接入地址、状态/客户端/代理、Token 一次性）；MCP `frp_access_info` 返回生效地址/端口/认证/TLS/完整 frpc 配置，`frp_credentials` 高级能力控制 Token 可见性；审计/日志/事件/IPC 脱敏。当前 19 核心/23 总工具。验证见 `docs/frp-server.md` §5 |
| Claude Code | **2.1.347 已实测全链路通过（`75b0a04` 32/32）**：HTTP 直连与回环 HTTPS 反向代理均通过；隔离 `CLAUDE_CONFIG_DIR`；HTTPS 自定义 CA 经 **`NODE_EXTRA_CA_CERTS`** 注入（未注入报 `UNABLE_TO_VERIFY_LEAF_SIGNATURE`，注入后 Connected）；GPUI History 页**显式审批点击**恢复（非 IPC 自动批准，审计 `session.resumed` `actor=local_user`）；审计 2026-07-28/stateless；详见 `docs/clients.md` §3、`docs/acceptance/clients.md` |
| Codex | **0.148.0-alpha.9 自带 app-server 客户端直连通过（33/33）**：`codex mcp add --url ... --bearer-token-env-var EGOLITE_TOKEN`（`config.toml` 用 `bearer_token_env_var`），`mcpServerStatus/list` 列出 18 核心工具、`mcpServer/tool/call` 完成 17 步全链路（审计 2025-06-18/stateful，管理 IPC 批准）；**模型驱动在隔离无登录环境为 `blocked_missing_openai_login`（401）**，需已登录 OpenAI 环境补测；详见 `docs/clients.md` §4、`docs/acceptance/clients.md` |
| 本机 HTTPS 反向代理 | **回环自签 CA 代理已实测**：`reverse_proxy` + `allowed_hosts/allowed_origins`；curl/Python MCP、Claude Code（`NODE_EXTRA_CA_CERTS`）+ GPUI 审批、坏 Host/Origin 403、暂停 403/恢复 200、停止后直连拒绝/代理 502；审计 stateless 2026-07-28 成功；**真实跨主机/VPN 未覆盖**（双主机复测步骤见 `docs/clients.md` §3.4） |

## 4. 已知缺口与后续任务

- Task 19：**Intel Mac 真机验收已通过**（`75b0a04` 98/98 + 恢复 17/17 + GUI 20/20，归档 `docs/acceptance/intel-mac.md`）；剩余缺口为真窗口/托盘人工交互、多 Profile 隔离、arm64。
- Task 20：**Intel Mac 客户端互通已通过**（Codex app-server 客户端直连 33/33、Claude Code HTTPS+GPUI 32/32，归档 `docs/acceptance/clients.md`，复测脚本 `scripts/client-smoke/`）；待测：Codex 模型驱动（需 OpenAI 登录）、真实跨主机/VPN、arm64 真机。
- Task 21：**待真机**——Apple Silicon（`docs/acceptance/apple-silicon.md`）、Windows 11 原生构建+运行（`docs/acceptance/windows-11.md`，交叉检查已完成）、最低 macOS 13/14/15（`docs/acceptance/macos-min.md`）；验收脚本 `scripts/verify-platform.sh` / `scripts/verify-platform.ps1` 已就绪。
- Task 22：正式签名/公证流水线（当前仅未签名内部测试包；不得对外宣称正式发布）。


## 5. 本轮（Linux CI 宿主）实际构建与运行记录

- Go 交叉编译（`CGO_ENABLED=0 -trimpath -ldflags "-s -w -X buildinfo..."`）成功：
  - `darwin/amd64`：`build/sidecar-macos-amd64/egomcp`、`egosmoke`（Mach-O 64-bit x86_64 executable）
  - `darwin/arm64`：`build/sidecar-macos-arm64/egomcp`、`egosmoke`（Mach-O arm64）
  - `windows/amd64`：`build/sidecar-windows-amd64/egomcp.exe`、`egosmoke.exe`（PE32+ x86-64）
  - `linux/amd64`：`build/sidecar-linux-amd64/egomcp`、`egosmoke`
- 安装目录冒烟（`scripts/package-internal.sh` → 复制 `.app` 布局到独立临时安装目录 → 桌面自检二进制 `--print-resolution` + `egosmoke` 不传 `-egomcp`）：
  - `sidecar=<install>/EgoLiteMCP.app/Contents/Resources/egomcp`、`sidecar_found=true`、`sidecar_source=bundle_resources`
  - `ego_browser=<install>/bin/ego-browser`（PATH 中的本地 ego-browser）、`ego_browser_found=true`、`ego_browser_source=path`
  - `egosmoke`：`ipc.service.started`、`ipc.status`、`ipc.profiles.list`、`ipc.keys.create`、`mcp.tools/list`（18 核心工具/0 高级，2026-07-28）、`mcp.tools/call session_list`、错误 token 401、撤销 Key 403、`sidecar.shutdown clean exit`，最终 `ALL PASS (egosmoke)`。
- 仓库内 `scripts/smoke-sidecar.sh --dir bin --ego-browser bin/fakeego` 同样 `ALL PASS (egosmoke)`。
- Rust：`cargo test --manifest-path desktop/Cargo.toml` 46 passed + 真实 Go sidecar 集成测试 1 passed；`cargo check --target x86_64-apple-darwin` 通过；Linux 自检二进制 `--print-resolution` 通过安装布局验证。
- Go 测试：`go test -count=1 ./...`（含 cmd/egosmoke 真实 sidecar 测试）全部通过；`./testdata/fakeego` 通过；`scripts/e2e_m1.py` fakeego `ALL PASS (12 steps)`。
- 产物与 SHA-256 见交付评论及 `dist/SHA256SUMS.txt`（Linux 暂存侧车 zip；`dist/` 不入库，可在本地按脚本复现相同构建流程，哈希随构建元数据/Go 版本可能变化）。
- 本机无法链接 macOS/Windows GUI 二进制：`.app/.zip/.dmg` 与 Windows 完整 zip 由 `scripts/build-macos.sh` / `scripts/build-windows.ps1` 在原生平台构建；Intel Mac 复验执行 `scripts/package-internal.sh --all-arches`（含自动冒烟与 SHA256SUMS）。


## 6. 双架构打包脚本校验规则（2026-12-19 修复）

- **按宿主与二进制架构决定是否运行**：`scripts/lib/arch.sh` 用 `file`（macOS 上结合 `lipo -archs`）识别 Mach-O/ELF/PE 与 x86_64/arm64/universal；`scripts/smoke-sidecar.sh` 仅在宿主 OS/架构与二进制格式/架构匹配（Darwin+Mach-O 同架构、universal 含宿主架构；Linux+ELF 同架构）时执行动态运行。
- **异架构静态校验并标明待实跑**：构建产物在 `build-info.txt` 写入 `version/arch/platform/commit/build_time`；冒烟脚本校验 Info.plist/README、所有二进制格式与架构一致且匹配 expected arch，异架构时只做静态校验，输出 `STATIC PASS`、`PENDING real run on <arch> host` 与 `RESULT runtime=pending ... status=pass`（退出 0）；`--require-run` 时异架构返回非零（供 Apple Silicon/Intel 定向实跑门禁）。
- **本机运行失败仍报错**：同宿主可运行包若 `--print-resolution` 校验失败或 `egosmoke` 非 0/未输出 `ALL PASS (egosmoke)`，脚本输出 `RESULT runtime=tested ... status=fail` 并以非零退出；静态校验不通过（如 build-info 与二进制架构不一致、混用格式、非可执行文件）无论宿主/异架构均非零退出。
- **完整校验清单**：`scripts/package-internal.sh` 累积本次实际构建的全部产物（macOS 每个架构的 zip 与 dmg；Linux 各 sidecar staging zip），即使某架构构建或本机冒烟失败也会生成 `dist/SHA256SUMS.txt`（排序、原子写入）与 `dist/VERIFICATION.txt`（host、各 arch `RESULT runtime=tested|pending|none status=pass|fail`），之后才以非零退出；Windows 对应 `SHA256SUMS-windows.txt` 与 `VERIFICATION-windows.txt`。
- **回归测试**：新增 `scripts/test-package-scripts.sh`（7 项）：架构识别、异架构静态通过+PENDING、`--require-run` 拒绝、build-info/架构不匹配静态失败、同宿主包动态验证通过、同宿主运行时失败非零退出、SHA-256 清单完整性与 args/list 两种生成方式一致。Linux 实测 `ALL PASS (7 script regression checks)`；Linux 打包输出 `VERIFICATION.txt` 中 macos-amd64/arm64、windows-amd64 标为 `runtime=pending`（静态通过），linux-amd64 与安装布局标为 `runtime=tested status=pass`。


## 7. `0.1.0-internal.2` 域名越权修复

- 背景：`0.1.0-internal.1` 任务 19 发现允许域页面 302 到本地 `localhost` 时，`navigate` 当次返回成功、会话保持 `active`，直到下一次动作才拒绝；`0.1.0-internal.1` 暂停分发，修复版定为 `0.1.0-internal.2`（`internal/buildinfo.DefaultVersion`、`Info.plist`、`desktop/Cargo.toml`、打包脚本默认版本与文档已同步更新；`CFBundleVersion=2`）。
- 修复：
  - `navigate` 运行时返回后立即调用 `VerifyDomainsAfterAction`（302/重定向到非允许域时当次返回 `domain_not_allowed`，不更新 `CurrentURL`，不返回成功）；`wait_for` 结束后同样复核（等待期间发生延迟跳转）。
  - 所有浏览器工具（含读取：`page_info`/`snapshot`/`tabs_list`/`extract`/`screenshot` 以及 `page_evaluate`/`cdp_command`/`file_upload`/`file_download`）在运行时调用前先复核全部标签 URL（失败即 `MarkDomainBlocked` 并在读取前拒绝）；批量步骤每步执行前复核；`page_evaluate`/`cdp_command` 返回前与 `file_download` 交付前再复核；`tab_new`/`tab_select`/`tab_close`/`click`/`fill` 保持动作后复核。
  - 越域后会话状态 `domain_blocked`，后续读取/动作在调用运行时前返回 `domain_not_allowed`，响应仅含 `error_code/message`，不返回页面 URL/标题/快照/提取项/求值结果（无页面内容泄露）；`session_close` 仍可用并正常 `finish`。
- 回归测试（Linux 全量通过）：
  - `TestDomainNavigateSameDomainAndCrossDomainRedirect`：同域重定向成功；越域 302 在 `navigate` 当次返回 `domain_not_allowed`、会话 `domain_blocked`、后续 9 类读取/动作均被拒且运行时零调用、响应无哨兵页面内容/无内容字段、`session_close` 安全关闭且 `finish` 恰一次。
  - `TestDomainDelayedRedirectBlocksReadsAndWait`：空闲延迟跳转后首次读取（`page_info`/`snapshot`/`extract`）即触发阻断且不泄露，后续读取不再触达运行时；`wait_for` 等待期间跳转当次失败并阻断。
  - `TestDomainNewTabAndBatchNavigationRedirects`：新标签越域 302 被拒且不持久化 `SelectedTab`/不返回 `tab_id`，同域新标签成功；批量导航越域时当次失败、后续 `extract` 记为 skipped 且未调用运行时、审计步骤 `denied/domain_not_allowed` + `skipped`，同域批量成功。
  - `TestDomainRedirectAuditNoLeakAndSafeClose`（真实 `/mcp` HTTP + 审计）：`navigate` 与后续 `page_info/snapshot/extract/tabs_list/click` 审计行均为 `decision=deny`/`result_status=denied`/`error_code=domain_not_allowed`，`result_summary` 仅错误码、无哨兵页面内容；`session_close` 审计 `success/allow`、`finish` 一次、关闭后读取 `session_closed` 且无内容。


### 7.1 初始占位页与 `wait_for` 超时路径补强（`0.1.0-internal.2` 新 SHA）

- **初始占位页**：真实新建 Space 初始标签 URL 为 `chrome://newtab/`（不是 `about:blank`）。现有标签检查（`VerifyDomainsAfterAction`）仅精确跳过空 URL、`about:blank` 与 `chrome://newtab/` 这一初始占位页，且不因一个占位页跳过其余标签的校验；`chrome://settings/`、`chrome://newtab`（无斜杠）、`chrome://newtab/?x=1` 及其它内部地址仍被拒绝。显式 `navigate` 目标仍走 `ValidateURL`（仅 http/https），`chrome://newtab/` 等内部地址显式导航继续返回 `domain_not_allowed` 且不触达运行时。
- **`wait_for` 超时/错误路径**：`wait_for` 无论成功、超时还是上游错误，在请求上下文未取消时都执行动作后域名复核。若等待期间页面延迟跳转到非允许域：当次调用返回 `domain_not_allowed`（`decision=deny`）、会话置 `domain_blocked`，原始上游错误文案（可能含页面文本）不返回给客户端、不写入审计；审计 `wait_for` 行为 `deny/denied/domain_not_allowed`，`result_summary` 仅错误码，无页面内容/越域 URL/标题。若为同域超时：保留原始错误（`upstream_error` 及原始 message），会话保持 `active`，审计为 `allow/error/upstream_error`。
- **回归测试**：`TestDomainInitialChromeNewTabAndFirstNavigation`（预设白名单新会话：初始 `chrome://newtab/` 下首次允许 `navigate` 成功且 `active`，随后 302 当次 `domain_not_allowed` + `domain_blocked`；显式内部地址全部拒绝且不触达运行时；占位页不掩盖其它越域标签）；`TestDomainWaitForTimeoutPaths`（同域超时保留 `upstream_error`；越域延迟跳转+超时当次阻断且覆盖含哨兵的上游错误）；`TestDomainWaitForTimeoutAudit`（真实 MCP：同域超时 `allow/error/upstream_error`，越域超时 `deny/denied/domain_not_allowed`，响应与审计无哨兵、`result_summary` 仅错误码，安全关闭成功）。


## 8. 2026-12-19 验收归档与交叉检查（0.1.0-internal.2 / 75b0a04）

- **Task 19 Intel Mac 归档**：`docs/acceptance/intel-mac.md`（最终 `75b0a04`：核心 56/56、域名 28/28、加测 14/14 共 98/98；恢复 17/17 与 GUI 20/20 于 `5a0fc56` 批次；缺陷链路 `5a0fc56 → 238c066 → 75b0a04`）。可复现脚本 `scripts/verify-real-ego.sh`（Linux 用 `--allow-fake-ego` 自检 35/35 + e2e 12 步通过；真实 ego 断言在 macOS 执行）。
- **Task 20 归档**：`docs/acceptance/clients.md`、`docs/clients.md`。Codex 自带 app-server 客户端直连 33/33（协议 2025-06-18/stateful；`mcpServerStatus/list` + `mcpServer/tool/call`）；模型驱动分离记录为 `blocked_missing_openai_login`（401）。Claude Code 经回环 HTTPS 代理 32/32（2026-07-28/stateless；`NODE_EXTRA_CA_CERTS` 信任自定义 CA；GPUI 显式审批点击恢复并审计 `session.resumed`）。复测脚本在 `scripts/client-smoke/`（已去硬编码路径、统一脱敏、参数化；GPUI harness 由 `--harness-bin`/`--gui-tools` 指定）。
- **Task 21 平台验收脚本**：
  - `scripts/verify-platform.sh`：macOS（arm64/Intel）静态 + `smoke-sidecar.sh` + `scripts/lib/platform_checks.py` + 单实例/生命周期 + MANUAL 窗口托盘清单；异架构/非 Darwin 仅静态并标 PENDING（`--require-run` 拒绝）。已用真实 `75b0a04` Intel ZIP 在 Linux 完成 `--static-only` 自检（18/18 PASS）及 pending/require-run 分支验证。
  - `scripts/verify-platform.ps1`：Windows 11 x64 静态 + `smoke-sidecar.ps1` + IPC/MCP 核心链路（doctor/18 工具/审批/路径规则/超时取消进程树/loopback 与防火墙提示/单实例）+ MANUAL 清单。已用 PowerShell 7.7.1 解析器语法检查与 `-StaticOnly` 夹具自检（13/13），并在 Linux 上验证 C# LoopbackServer/HTTP MCP 客户端（tools/list 18、tools/call、异步调用）。
- **Windows x64 桌面交叉检查（真实 `llvm-rc`）**：在 Linux 干净 `CARGO_TARGET_DIR` 中用 Ubuntu noble `llvm-18`（LLVM 18.1.3 `llvm-rc`，非空桩）执行 `cargo check --offline --target x86_64-pc-windows-msvc` 通过（1m03s，`--tests` 2.19s）；资源产物 `gpui.lib` 1460 bytes `MSVC .res` 含完整 manifest；Go `windows/amd64` 交叉编译产出三个 PE32+ x86-64。详见 `docs/acceptance/windows-11.md`。
- **仍待真机/原生**：Apple Silicon arm64 实跑；最低 macOS 13/14/15 实跑；真实跨主机/VPN；Codex 模型驱动（登录环境）；macOS 真实窗口/托盘人工交互。Windows 11 原生 MSVC 构建与 `verify-platform.ps1` 实跑已于 2026-12-24 完成（§9）。

## 9. 2026-12-24 Windows 11 x64 修复后复测

- 在 Windows 11 家庭版中文版 10.0.26300 x64、ego-lite / ego-browser 0.6.5.39（指南 2.3.1）上，以修复后的源码构建包实跑 `scripts/verify-platform.ps1`（PowerShell 7.7.1，`-RequireRun`）：**68 PASS / 0 FAIL / 0 SKIP / 6 MANUAL**。Go `go test -count=1 ./...` 全部通过（250 个测试级事件，15 个包通过）；Rust `cargo test` **165 passed / 0 failed**（lib 163 + appearance_observer 1 + real_sidecar_workspaces 1）；`e2e_m1` 真实浏览器 12 步 ALL PASS；追加 E2E 65 项 ALL PASS。
- 修复与复测期间先以 GNU 工具链（`x86_64-pc-windows-gnu` + w64devkit + 由 `d3dcompiler_47.dll` 真实编译的 shader）验证；随后安装 PortableBuildTools 2.10.2（MSVC 14.44.35207）并补齐 Windows SDK 10.0.26100.0（NuGet Microsoft.Windows.SDK.CPP/CPP.x64）。最终用 **MSVC 工具链**重跑：`cargo test` 165 passed / 0 failed、`scripts/build-windows.ps1 -Version 0.5.3` 成功（`fxc.exe` 真实编译 shader）、MSVC 构建包 `verify-platform.ps1` **68 PASS / 0 FAIL / 6 MANUAL**（`build/windows-test/verify-platform-msvc.log`）。`.github/workflows/release.yml` 的 build-windows job 已增加 Windows Go/Rust 测试步骤；上游另有手动触发的 `.github/workflows/test.yml`；这些工作流尚未在 GitHub 上实际执行，只做了本地 YAML 结构检查与等价命令实跑。
- 修复要点与证据：GUI Profile 下拉外部点击崩溃（`desktop/src/app.rs`，上游已有 GPUI 回归）；frps 日志句柄泄漏（合并上游后用 `internal/frp/logsink.go`，5 次 restart 句柄 248→248，保留我们的 Windows 回归 `TestStopReleasesFRPLogFileHandle`）；release 桌面端改 Windows GUI 子系统并嵌入 VERSIONINFO（实测 PE Subsystem=2、FileVersion 0.5.3.0）；`verify-platform.ps1` 更新到 19 个核心工具及当前 doctor/smoke/清单契约并明确要求 PowerShell 7（`pwsh`）；Go/Rust 测试在 Windows 下全部可运行（含 `real_sidecar_workspaces` 不再静默 SKIP）。完整记录见 `docs/acceptance/windows-11.md` §5。
- **合并 `origin/main`（v0.5.6，上游 HEAD `706094a`）后复测**：Go `go test ./...` 与 `go test ./testdata/fakeego` 通过；MSVC `cargo test` **174 passed / 0 failed**（lib 172 + appearance_observer 1 + real_sidecar_workspaces 1）；`scripts/test-release-workflow.py` ALL CHECKS PASSED；`scripts/build-windows.ps1 -Version 0.5.6` + smoke PASS；`verify-platform.ps1` **68 PASS / 0 FAIL / 6 MANUAL**；Inno Setup 安装器 `EgoLiteMCP-Setup-0.5.6-windows-amd64.exe` 静默安装/卸载验证通过。
- 人工项复核（2026-12-24）：window.starts、托盘菜单/关窗驻留/显示窗口、审批确认框（授权后 MCP 复核 active）、非回环风险提示、防火墙提示、设置保存重启均通过；托盘“退出”菜单项未点击（直接结束测试进程），测试产生的 `egomcp` Public 入站防火墙规则需管理员执行 `Remove-NetFirewallRule -DisplayName egomcp` 清理。人工验收中新发现并修复了 loopback 端口变更后 `allowed_hosts`/`allowed_origins` 未刷新导致新端口 Origin 403 的问题（`desktop/src/model/settings.rs`，回归测试 `test_loopback_port_change_refreshes_auto_loopback_whitelists`）。官方 v0.5.3 发布资产不含这些修复，需重新发布。
