# 兼容性与平台矩阵（0.1.0-internal.1）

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
| Claude Code | 配置模板见 `docs/clients.md`；**具体版本/命令待 Task 20 实测回填** |
| Codex | 配置模板见 `docs/clients.md`；**具体版本/配置片段待 Task 20 实测回填** |
| 本机 HTTPS 反向代理 | nginx/Caddy 配置见 `docs/remote-access.md`；真实 TLS 代理/第二主机远程为 Task 20 覆盖项 |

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
