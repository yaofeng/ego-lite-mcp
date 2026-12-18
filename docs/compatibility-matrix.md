# 兼容性与平台矩阵（0.1.0-internal.2）

> 只声明已实际构建/运行验证的结果；未验证项明确标为缺口，由 Task 19/20/21 在真机补齐。

## 1. 构建与运行状态

| 平台 / 架构 | 构建目标 | 本轮（Linux CI 宿主）结果 | 原生验证状态 |
| --- | --- | --- | --- |
| macOS Intel（x86_64） | `darwin/amd64` Go sidecar + `x86_64-apple-darwin` GPUI | Go 二进制交叉编译通过；sidecar 暂存包生成；Rust 目标 `cargo check --target x86_64-apple-darwin` 通过 | 完整 `.app`/`.zip`/`.dmg` 需在 Intel Mac 原生运行 `scripts/package-internal.sh`（已排期打包复验）；此前 G2 已在 Intel Mac macOS 26.3.1 离屏/原生进程验证管理端 |
| macOS Apple Silicon（arm64） | `darwin/arm64` Go sidecar + `aarch64-apple-darwin` GPUI | Go 交叉编译通过；sidecar 暂存包生成；`cargo check`（arm64 目标随 SDK 由 macOS 构建验证） | **未在 Apple Silicon 实机运行**（Task 21） |
| Windows 11 x64 | `windows/amd64` Go sidecar + `x86_64-pc-windows-msvc` GPUI | Go 交叉编译通过；sidecar 暂存包生成；Rust 交叉 `cargo check` 在本机因缺少 `llvm-rc` 在 `gpui` 构建脚本阶段失败（工具链环境限制，非代码错误） | 需在 Windows 11 原生运行 `scripts/build-windows.ps1` 并实机验证（Task 21） |
| Linux x86_64（开发/CI） | `linux/amd64` Go sidecar + 自检二进制 | Go 全量测试通过；`egosmoke` 对真实 `egomcp`+`fakeego` 通过；安装目录 `.app` 布局解析 + 迁移后冒烟通过；GPUI 窗口不构建（仅用于 IPC/模型/脚本验证） | 非目标发布平台；GPUI 窗口不可用 |

- 当前 Go 构建：`go1.26.x`，`CGO_ENABLED=0 -trimpath`，sqlite 使用纯 Go `modernc.org/sqlite`。
- 当前 Rust 构建：`rustc/cargo 1.100.1`；GPUI `0.3.0` / `gpui_platform 0.3.0` / `tray-icon 0.28.0`。
- 本轮 Go 交叉编译目标：`darwin/amd64`、`darwin/arm64`、`windows/amd64`、`linux/amd64` 均成功产出 sidecar + egosmoke 并生成带 SHA-256 的 sidecar 暂存包（见交付评论与 `dist/SHA256SUMS.txt`）。**完整 GUI 包（.app/.dmg/Windows zip）无法在 Linux 链接原生框架**，须由原生构建脚本在对应平台生成；不要将 sidecar 暂存包当作完整安装包。

## 2. 运行时依赖

| 组件 | 最低/验证版本 | 说明 |
| --- | --- | --- |
| macOS | Info.plist 声明 `LSMinimumSystemVersion 13.0`（策略值）；实际运行验证：macOS 26.3.1 (a) Intel x86_64 | 旧版本（13/14/15）未实测，Task 21 在可得最低版本运行后更新；未实测前不宣称支持旧系统 |
| Windows | Windows 11 x64（目标） | 尚未实机验证（Task 21） |
| ego-lite / ego-browser | 已实测 CLI 0.6.5.30、指南 v2.3.1（最低指南 `>=2.3.0`） | 真实运行时 `profiles()` 返回 `{id, name, isDefault}`；`createTaskSpace(name,{profileId})`；截图返回 PNG 路径；多标签 `task.tabs()/task.page(label)`；要求本机已安装并登录 |
| Go | 1.26+（构建/运行 sidecar） | 仅打包/开发需要；最终用户机器不需要 Go |
| Rust | 1.100.1（构建桌面端） | 仅源码构建需要；安装包不含 Rust |
| 浏览器/ego 扩展 | 由本机 ego-lite 提供 | Windows/macOS 遵循 ego-lite 支持矩阵 |

## 3. 协议与客户端兼容

| 项 | 支持状态 |
| --- | --- |
| MCP Streamable HTTP 2026-07-28（无状态） | 已实现并通过 fakeego e2e 与真机 MCP 12 步验收；需要 `Mcp-Method`/`Mcp-Name`/`_meta` |
| MCP 2025-11-25 / 2025-06-18 / 2025-03-26（有状态 `Mcp-Session-Id`） | 已实现；2025-06-18 状态流在 e2e 中验证 |
| Claude Code | **2.1.347 已实测全链路通过**（隔离 `CLAUDE_CONFIG_DIR`；`claude mcp add --scope user --transport http ... --header "Authorization: Bearer ..."`；HTTP 直连 18 核心工具 + handoff/显式批准/snapshot/close；审计 2026-07-28/stateless）；详见 `docs/clients.md` §3 |
| Codex | **0.148.0-alpha.9 配置/健康检查通过**：`codex mcp add egolite --url <url> --bearer-token-env-var EGOLITE_TOKEN`，`config.toml` 使用 `bearer_token_env_var`（非旧模板 `http_headers`），`mcp list --json` 识别 streamable_http/bearer_token；**模型未登录导致 MCP 工具全链路未执行**（OpenAI 401 wss://api.openai.com/v1/responses），需登录环境补测；详见 `docs/clients.md` §4 |
| 本机 HTTPS 反向代理 | **回环自签 CA 代理已实测**：`reverse_proxy` + `allowed_hosts/allowed_origins` + curl/Python MCP 会话链 + 坏 Host/Origin 403 + 审计 stateless 2026-07-28 成功；**真实跨主机/VPN 未覆盖**（双主机复测步骤见 `docs/clients.md` §5） |

## 4. 已知缺口与后续任务

- Task 19：Intel Mac 真机完整集成（真实 ego-lite 全链路、4 Space 并发、取消/超时/进程树、崩溃恢复、截图模式、域名阻断等）。
- Task 20：Codex/Claude Code 真实客户端接入、HTTPS 反向代理、跨主机/VPN（无第二主机时标为未覆盖缺口）。
- Task 21：Apple Silicon、Windows 11、最低 macOS 版本实测。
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
