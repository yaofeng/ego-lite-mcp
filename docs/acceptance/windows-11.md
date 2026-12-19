# Task 21 验收记录：Windows 11 x64

- 状态：**交叉检查通过；原生构建与 Windows 11 真机运行待执行（PENDING）**。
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
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
# 或仅构建：脚本内部调用 cargo build --release --manifest-path desktop/Cargo.toml
```

### 2.2 真机验收步骤

```powershell
powershell -ExecutionPolicy Bypass -File scripts\verify-platform.ps1 `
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