# Task 21 验收记录：Windows 11 x64

- 状态：**2026-12-24 已在 Windows 11 x64 实机完成修复后自动化验收（PowerShell 7，MSVC 14.44.35207 + Windows SDK 10.0.26100.0 本地构建，68 PASS / 0 FAIL / 6 MANUAL；人工项已复核，见 §5.2）。§1–4 为 2026-12-19 首次交叉检查的 PENDING 历史记录。**
- 目标版本：`0.1.0-internal.2`，commit `75b0a04`。
- 本开发宿主：Linux 6.8.0 x86_64（非 Windows），Go 1.26.0 linux/amd64，rustc/cargo 1.100.1。

## 1. 已完成：Windows x64 交叉检查（真实 `llvm-rc`，干净构建目录）

此前 `cargo check --target x86_64-pc-windows-msvc` 因缺少 `llvm-rc` 在 `gpui` 的 Windows 清单 build.rs 阶段失败；本轮改用**真实 LLVM Resource Converter**验证通过，未使用占位/空资源桩（中断会话遗留的 `scripts/tools/llvm-rc` 空桩未纳入仓库、未参与本轮）。

### 工具链

- 从 Ubuntu 24.04（noble）官方归档下载并解包到本地目录（不提交仓库）：
  - `llvm-18_18.1.3-1_amd64.deb`（提供 `/usr/bin/llvm-rc-18`、`llvm-windres-18`）
  - `libllvm18_18.1.3-1_amd64.deb`、`llvm-18-runtime`、`llvm-18-linker-tools`、`libpfm4`
- `llvm-rc -V /?` 输出 `OVERVIEW: LLVM Resource Converter`，含 `/no-preprocess` 选项（`embed-resource` 以此识别 LLVM-RC 变体）。版本：LLVM 18.1.3。

### 命令与结果

```bash
# 干净目标目录（预先删除，仅此一次）
export PATH="<llvm-18-bin>:$HOME/.cargo/bin:/home/ubuntu/.local/go/bin:$PATH"
export LD_LIBRARY_PATH="<llvm-18-root>/usr/lib/x86_64-linux-gnu"
CARGO_TARGET_DIR=<clean>/crosscheck-windows-x64-target \
  cargo check --offline --manifest-path desktop/Cargo.toml --target x86_64-pc-windows-msvc
# -> Finished `dev` profile ... in 1m 03s, exit 0 (desktop 0.1.0-internal.2)
```

- `cargo check --tests --target x86_64-pc-windows-msvc` 同样通过（`Finished ... in 2.19s`，exit 0）。
- 资源编译证据（`embed-resource 3.0.12` + 真实 `llvm-rc` 输出，位于干净 target 目录）：
  - `.../x86_64-pc-windows-msvc/debug/build/gpui/4b94db8b9a90066c/out/gpui-preprocessed.rc`：275 bytes（`gcc -E -DRC_INVOKED` 预处理，内容 `1 24 "gpui.manifest.xml"`），SHA-256 `6e68cdb8a32ffa1516d6b71befaa39dc10e3dff6d78682c81e0225043ca28eea`。
  - `.../out/gpui.lib`：**1460 bytes**，`file` 识别为 `MSVC .res`，内含完整 gpui manifest 文本（`<assembly ...>`、`requestedExecutionLevel`、`dpiAware`、`Common-Controls` 等），SHA-256 `a7e39e33c6731d9f956834068223e7952b357a69269baf49cf958df428eb08bf`。
  - 对比：空桩会生成 0 字节文件；本条为真实资源编译产物，证明 `llvm-rc` 实际被调用并产出清单资源。
- Go Windows 交叉编译（`CGO_ENABLED=0`）：

| 产物 | 类型 | SHA-256 |
| --- | --- | --- |
| `build/windows-crosscheck-go/egomcp.exe` | PE32+ x86-64（20,446,720 bytes） | `0a9e240a792b93713b42ef6f1f0d3726c3b0f1d7e9a587ed735c78a3b507afc3` |
| `build/windows-crosscheck-go/egosmoke.exe` | PE32+ x86-64（9,281,536 bytes） | `40efcc112d1eb3456ca412ecc5380bb881740c9aa834e29c7ee27241815f9afe` |
| `build/windows-crosscheck-go/fakeego.exe` | PE32+ x86-64（3,589,632 bytes） | `94bf93411551832b6ff5f78937eb44ad970ab1b2858db820a2b9734fd97cf66e` |

### 平台验收脚本的本地自检

- `scripts/verify-platform.ps1` 已用真实 PowerShell 7.7.1 解析器（`[System.Management.Automation.Language.Parser]::ParseFile`）语法检查通过（0 错误，7086 tokens）。
- 使用 Go 交叉编译的 PE 文件构造测试夹具运行 `-StaticOnly`：13/13 PASS（zip SHA-256 与 `SHA256SUMS-windows.txt` 一致、文件齐全、build-info、三个 PE 均 x86_64、expected version/commit）；非 Windows 宿主 `runtime=pending` 退出 0、`-RequireRun` 退出 1。
- 该夹具用于验证脚本逻辑，**不是**产品 Windows 安装包；`EgoLiteMCP.exe` 桌面二进制尚未在 Windows 原生链接。

## 2. 待执行：Windows 11 原生构建与真机验收

### 2.1 原生构建（缺口）

- 交叉检查只做 `cargo check` 类型检查，不进行 MSVC 链接；Linux 环境没有 Windows SDK/CRT 库，无法产出真正的 `EgoLiteMCP.exe`。`build-windows.ps1` 也未在 Windows 上执行过。
- 需在 Windows 11 x64 主机（Rust MSVC 工具链 + Visual Studio Build Tools/Windows SDK，`x86_64-pc-windows-msvc` 目标）执行：

```powershell
# 原生构建 zip（含 EgoLiteMCP.exe/egomcp.exe/egosmoke.exe/README.txt/build-info.txt）并冒烟
pwsh -File scripts\build-windows.ps1
# 或仅构建：脚本内部调用 cargo build --release --manifest-path desktop/Cargo.toml
```

### 2.2 真机验收步骤

```powershell
pwsh -File scripts\verify-platform.ps1 `
  -Package dist\ego-lite-mcp-0.1.0-internal.2-windows-amd64.zip `
  -EgoBrowser "C:\path\to\ego-browser.exe" `
  -ExpectVersion 0.1.0-internal.2 -ExpectCommit 75b0a04 `
  -ReportPath build\verify-platform\windows-11-report.txt
```

脚本执行（`PASS/FAIL/SKIP/MANUAL`）：

- 静态：zip 与 `SHA256SUMS-windows.txt`、包内文件、build-info、PE 架构（`EgoLiteMCP.exe`/`egomcp.exe`/`egosmoke.exe` 均为 x86_64）、版本/commit。
- `scripts/smoke-sidecar.ps1`：隔离安装副本的 `EgoLiteMCP.exe --print-resolution` 与 `egosmoke.exe`（IPC + `/mcp` 工具列表/调用 + Key 401/403 + 干净退出）。
- 核心 MCP：doctor、18 核心工具、session/navigate/snapshot/click/wait_for/fill/extract/screenshot/handoff/被拒/session 等完整链路、等待授权不自动批准 + IPC 显式批准 + 新 snapshot 要求、真实 ego-browser Space 前后计数与清理。
- 路径规则（通过真实 `file_upload` + 高级 Key）：相对路径、UNC、`\\?\`、`\\.\COM1`、盘符相对 `C:file.txt`、根相对 `\Windows\...`、NUL、root 外文件 → `file_outside_allowed_dir`；盘符大小写变体（`C:` vs `c:`）→ 接受。保留名（`CON.txt`/`NUL`/`COM1`/`LPT9.log`）由仓库 Go 单元测试 `TestSanitizeDownloadNameWindowsReserved` 覆盖（脚本在本机有 Go 时自动运行，否则标 SKIP 并注明）。
- 超时与进程树：`wait_for` 超时返回 `upstream_error`/`upstream_timeout` 且 `active_children=0`；在途 `wait_for` 经 IPC `sessions.cancel` 取消，返回 `canceled`，子进程 PID 退出、`active_children=0`。
- 网络/防火墙：默认 `127.0.0.1` loopback；`loopback` 模式下 `0.0.0.0` 被 `plaintext_remote_forbidden` 拒绝、`reverse_proxy` 非回环被 `reverse_proxy_requires_loopback` 拒绝、`dev_plaintext` 无 ack 被 `plaintext_remote_forbidden` 拒绝；实际非回环绑定触发的 Windows Defender 防火墙提示为 **MANUAL** 清单项。
- GUI/托盘/单实例：启动 `EgoLiteMCP.exe` 观察锁文件与唯一 sidecar 子进程；第二实例被拒绝并退出；杀 GUI 后 sidecar 退出。窗口/托盘图标交互、关窗驻留托盘、托盘退出为 **MANUAL** 清单项。

### 2.3 需记录并回填

- Windows 版本/build、CPU、PowerShell 版本；`report.txt` 与 `manual` 项人工核对结果；脱敏截图（窗口/托盘/防火墙提示）。
- 通过后更新 `docs/compatibility-matrix.md` 的 Windows 行，并在 `docs/acceptance/windows-11.md` 补实测记录；如失败另开修复任务复跑。

## 3. 当前缺口汇总

| 缺口 | 说明 |
| --- | --- |
| Windows 原生桌面构建/链接 | 需 Windows 11 + Rust MSVC + Windows SDK 执行 `scripts/build-windows.ps1`；Linux 仅完成 Rust `cargo check`（真实 `llvm-rc`）与 Go 交叉编译 |
| Windows 11 真机运行 | `scripts/verify-platform.ps1` 尚未在 Windows 上实跑；doctor/GUI/托盘/单实例/真实 ego-lite/接管审批/路径规则/进程树/防火墙提示均待真机结果 |
| 真实 Windows 安装包 SHA-256 | 尚无原生构建产物；现有 `75b0a04` 交付包仅 macOS x86_64/arm64 |
| WSL / Wine | 未作为验收环境；不作为替代 |

## 4. 证据与复现

- 交叉检查原始日志：`llvm-rc-help.txt`、`cargo-check.log`、`cargo-check-tests.log`、`gpui-build-script-stderr.txt`、`resource-sha256.txt`、`go-windows-binaries.txt`（本轮开发工作区 evidence/windows-crosscheck；未提交二进制到仓库）。
- 复现要点：安装/解包真实 LLVM 18.1.3 `llvm-rc`（或 Windows 原生 `rc.exe`/`llvm-rc`），确保 `llvm-rc` 在 `PATH`（或设置 `RC`）且 `LD_LIBRARY_PATH` 指向 `libLLVM.so.18.1`，在全新 `CARGO_TARGET_DIR` 运行上文的 `cargo check`；检查 `out/gpui.lib` 为约 1.4KB 的 `MSVC .res` 而非空文件。

## 5. 2026-12-24 Windows 11 x64 实机修复与复测

首轮在 Windows 11 真机（Windows 11 家庭版中文版 10.0.26300，x64；ego-lite / ego-browser 0.6.5.39，指南 2.3.1）对官方 v0.5.3 包（commit `0cbb462`）实测，发现并修复以下问题；当前 HEAD 与 v0.5.3 仅有文档差异：

- **GUI Profile 下拉框崩溃**：打开“新建 Key / 绑定 Profile”下拉（例如输入不存在的 Profile 名称）后点击面板外任意位置会 panic（`RefCell already borrowed`，`desktop/src/app.rs:948`），连带 sidecar 退出。修复为先复制 `profile_dropdown.field` 释放 `RefCell` 借用，再在点击外部时关闭下拉；新增 GPUI 回归测试 `outside_mouse_down_closes_open_profile_dropdown`（修复前精确复现 panic，修复后通过）。
- **frps 日志句柄泄漏**：每次启动/重启内嵌 frps 都新建 `RotateFileWriter`，旧 `frps.log` 句柄未关闭；Windows 下 3 个 `internal/frp` 单测与 `internal/app` 的 FRP 单测因此清理临时目录失败。修复为持有并关闭 logger writer，`manager.go` 在停止/失败/重启路径释放，关闭后丢弃迟到日志避免重开文件（合并上游后采用 `internal/frp/logsink.go` 实现，保留我们的 Windows 回归 `TestStopReleasesFRPLogFileHandle`）。E2E 中 5 次 `frp.restart` 前后 egomcp 句柄数由 262→271 的泄漏变为 **248→248**。
- **桌面端 Console 子系统**：`EgoLiteMCP.exe` 原 PE Subsystem=3，Windows 上额外出现 `conhost.exe`。release 构建在 `desktop/src/main.rs` 设置 `#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]`，实测 PE Subsystem=2，GUI 进程仅启动一个 `egomcp.exe` 子进程。`scripts/smoke-sidecar.ps1` 与 release workflow 的 GUI CLI 调用改为 `... | Out-String` 以等待 GUI-subsystem 程序并捕获输出；`scripts/verify-platform.ps1` 增加 `static.desktop_gui_subsystem` 检查。
- **Windows 版本资源**：`desktop/build.rs` 在图标资源之外写入 `VERSIONINFO`；实测 `FileVersion=0.5.3.0`、`ProductVersion=0.5.3`、`FileDescription=EgoLite MCP Desktop Control Panel`、`OriginalFilename=EgoLiteMCP.exe`；`verify-platform.ps1` 增加 `static.desktop_version_info` 检查。
- **Windows 下 Go 测试**：修复测试侧的 `syscall.Kill`/`ps`、`fakeego` 无 `.exe`、`/screenshots/` 与 `/tmp/other` 硬编码、POSIX mode 断言等，`cmd/egomcp` 的 9 个测试在 Windows 编译并运行；最终 `go test -count=1 ./...` 为 250 个测试级事件全部通过（15 个包 PASS，2 个包无测试文件）。
- **Windows 下 Rust 测试**：sidecar 单测在 Windows 改用系统自带 Windows PowerShell 生成等价 mock（保留 spawn/响应/超时/强制回收 4 项覆盖）；macOS `.app` 路径测试按平台拆分并保留跨平台 env/PATH/bundle 覆盖；`real_sidecar_workspaces` 在 Windows 查找 `bin/egomcp.exe` 与 `bin/fakeego.exe` 并按 `build_info::VERSION`/env 对齐版本。本机最终 `cargo test` 为 165 passed / 0 failed（lib 163 + appearance_observer 1 + real_sidecar_workspaces 1）。
- **PowerShell 5.1 下 IPC 首帧失败**：Windows PowerShell 5.1 的 `Process.StandardInput` 首行带 UTF-8 BOM，导致 `egomcp` 的首个 `system.status` 被判 `invalid_json`、验收脚本挂起。`internal/ipc/protocol.go` 在 `DecodeRequest` 中剥离 UTF-8 BOM，新增 `TestDecodeRequestAcceptsUTF8BOM` / `TestServerAcceptsBOMOnFirstFrame`。同时 `verify-platform.ps1` 改为用 .NET `Process` 原样读取 ego-browser 的 stderr（PS 5.1 的 `2>&1` 会把 JSON 包装成错误记录），并在脚本入口明确要求 PowerShell 7（`pwsh`）；README/文档命令已从 `powershell` 改为 `pwsh`。Windows PowerShell 5.1 下 smoke-sidecar 已验证可跑，`verify-platform.ps1` 则明确提示需 PowerShell 7 并退出。
- **验收脚本/CI**：`verify-platform.ps1` 修正了 18→19 工具、doctor 无 `ok` 字段、`Write-Host` 捕获、`SHA256SUMS-windows-amd64.txt` 清单名、恢复后 `wait_for` 竞态、子进程按名字过滤 `egomcp.exe` 等问题；`release.yml` 的 `build-windows` job 增加 Windows 上的 Go/Rust 测试。合并上游后，上游 `.github/workflows/test.yml` 仍提供手动触发的 Windows/Ubuntu 测试；原先本地新增的重复 `windows-tests.yml` 已删除。
- **loopback 端口变更后白名单未刷新（人工验收新发现）**：在“监听与权限”把端口从 38471 改为 38473 并保存后，`allowed_hosts` / `allowed_origins` 仍停留在旧端口，带 `Origin: http://127.0.0.1:38473` 的请求返回 403 `origin_not_allowed`。修复 `desktop/src/model/settings.rs` 的 `SettingsForm::to_patch`：loopback 模式下保存时把自动生成的 loopback Host/Origin 建议刷新到当前端口，保留自定义条目；新增回归测试 `test_loopback_port_change_refreshes_auto_loopback_whitelists`（修复前失败、修复后通过）。MSVC 复测：38473→38474 后白名单更新为 38474，Origin 38474 返回 200、旧 Origin 403；`cargo test` 165 passed / 0 failed；`verify-platform.ps1` 仍 68 PASS / 0 FAIL / 6 MANUAL。

### 5.1 复测结果（修复后）

- `scripts/verify-platform.ps1`（PowerShell 7.7.1，真实 ego-browser，`-Profile "Profile 1"`，`-RequireRun`）：**68 PASS / 0 FAIL / 0 SKIP / 6 MANUAL**；`static.desktop_gui_subsystem`、`static.desktop_version_info`、`tools.default_19_core`、`doctor.compatible`、`runtime.smoke_sidecar`、`gui.first_instance_still_running_single_sidecar` 均 PASS。
- `scripts/build-windows.ps1 -Version 0.5.3`（PowerShell 7）：打包、GUI `--print-resolution`/`--version`、`egosmoke` 全部 PASS（见 §5.2 工具链说明）。
- `e2e_m1.py` 的真实 ego-browser 适配副本：12 步 ALL PASS（19 核心/23 全量工具、高级工具、上传下载、审批、旧版有状态协议、审计脱敏）。
- 追加 E2E：65 项检查全部 PASS（设置/网络/暂停/热换端口/Key scope/域名阻断/batch_steps/审批拒绝/会话上限/FRP 全流程），其中 FRP 重启句柄数 248→248。
- 工具有关测试：`go test -count=1 ./...` 全部通过；`cargo test --manifest-path desktop/Cargo.toml --locked` 165 passed / 0 failed；`verify-platform.ps1` 的静态/运行检查见上。

### 5.2 测试环境与限制

- 首轮宿主机没有 MSVC；为在 Windows 上跑通测试，先用 `x86_64-pc-windows-gnu` + w64devkit（GCC 16.2）构建，并用系统 `d3dcompiler_47.dll` 的 `D3DCompileFromFile` 真实编译 GPUI shader 作为过程验证。随后安装了 PortableBuildTools 2.10.2（MSVC 14.44.35207，非管理员用户目录 `C:\Users\uangs\tools\vs_BuildTools`），并通过 NuGet 的 Microsoft.Windows.SDK.CPP / CPP.x64（10.0.26100.0）补齐 Windows SDK 头文件/库及 `rc.exe`/`fxc.exe`。最终验证包改为 **MSVC 工具链真实构建**：`cargo test`（`x86_64-pc-windows-msvc`）165 passed / 0 failed；`scripts/build-windows.ps1 -Version 0.5.3` 成功（`fxc.exe` 真实编译 16 个 shader，无占位）；`verify-platform.ps1` 对 MSVC 构建包 **68 PASS / 0 FAIL / 0 SKIP / 6 MANUAL**（`build/windows-test/verify-platform-msvc.log`）。GNU 工具链仅作为备用保留。
- PortableBuildTools 不写系统注册表，使用前需在 PowerShell 会话加载 `C:\Users\uangs\tools\vs_BuildTools\devcmd.ps1` 设置 `INCLUDE`/`LIB`/`PATH`；Rust 默认工具链已切换为 `stable-x86_64-pc-windows-msvc`（MSVC 14.44）。新增/修改的 GitHub Actions 工作流尚未在 GitHub 上实际执行，本地已完成 YAML 结构检查与等价命令实跑；首次 push/PR 或发布 tag 时需观察 CI 结果。
- **Windows 安装器**：2026-12-24 新增 `packaging/windows/installer.iss` 与 `scripts/build-windows-installer.ps1`，用 Inno Setup 6.7.4 生成 `dist/EgoLiteMCP-Setup-0.5.3-windows-amd64.exe`（14,413,612 字节，SHA-256 `f44dde3d2f1bac3583c163670a290c29a21e96728754a55b4e92953284b3107e`）。静默安装/卸载测试通过：逐用户安装（无需管理员）、开始菜单快捷方式、卸载程序、HKCU 卸载项、可选桌面快捷方式（`/TASKS=desktopicon`）；安装后从安装目录启动 GUI+sidecar 正常；卸载后文件/快捷方式/注册表项全部清理。安装器当前未签名、未加入 GitHub Release 自动构建。
- **人工验收（2026-12-24，用户在有桌面的 Windows 会话操作；重建 exe 的 CUA 授权请求超时，故由用户点击）**：`window.starts` PASS；`tray.icon_menu` PASS（托盘图标存在，右键菜单“显示窗口/退出”，关窗驻留托盘，显示窗口恢复；仅“退出”菜单项未点击，最后直接结束测试进程）；`approval.dialog` PASS（History 页等待授权高亮→审核授权→“授权恢复浏览器会话？”→授权并继续；MCP 复核会话从 `waiting_user` 恢复 `active` 并正常关闭；提示条用户未注意）；`non_loopback.risk_banner` PASS（切换 VPN/内网明文后显示“中风险：VPN/内网明文”及 `0.0.0.0:38471` 预览）；`firewall.prompt` PASS（保存后 Windows 防火墙提示出现，用户点击“确定/允许”，系统新增 `egomcp.exe` 的 Public 入站允许规则；随后切回 loopback 并保存，监听恢复 `127.0.0.1`）；`settings.save_restart` PASS（38471→38473→38474，旧端口关闭、新端口监听、URL 更新；并发现/修复上述白名单问题）。测试产生的两条 `egomcp` 防火墙规则需管理员执行 `Remove-NetFirewallRule -DisplayName egomcp` 清理；测试进程与临时 token 已清理。
- 官方 v0.5.3 发布资产不包含这些修复；需要重新打 tag/发布（或单独构建）后分发。CI 现已包含 Windows 测试步骤和 Windows PowerShell 7 验收命令说明。
- **合并 `origin/main`（v0.5.6，上游 HEAD `706094a`）后复测**：上游已包含早期 Windows 测试修复（`34843b1`、GUI 下拉 `41e4f63` 等）；冲突处理保留上游实现（FRP 使用 `internal/frp/logsink.go`、GUI 回归使用上游 `root_click_tests`），并保留本分支独有修复：IPC BOM 兼容、VERSIONINFO 与 GUI 子系统、loopback 端口白名单刷新、`verify-platform.ps1`/smoke 脚本改动、安装器。复测：`go test ./...` 与 `go test ./testdata/fakeego` 全部通过；MSVC `cargo test` **174 passed / 0 failed**（lib 172 + appearance_observer 1 + real_sidecar_workspaces 1）；`scripts/test-release-workflow.py` **ALL CHECKS PASSED**；`build-windows.ps1 -Version 0.5.6` + smoke PASS；`verify-platform.ps1` 对 0.5.6 包 **68 PASS / 0 FAIL / 6 MANUAL**（`build/windows-test/verify-platform-rebased.log`）；Inno Setup 安装器 `EgoLiteMCP-Setup-0.5.6-windows-amd64.exe`（14,420,769 字节，SHA-256 `86d266339eaa6e954316a0cf41df006b120dab373004a6b92b8177e573cbd99a`）静默安装/卸载通过。
