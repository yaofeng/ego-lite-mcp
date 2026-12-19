# S1 技术验证报告：GPUI + 托盘 + IPC + 进程生命周期

日期：2026-12-18
负责人：软件开发智能体
对应计划：Task 1 的 S1 部分（Task 0 脚手架已同批完成；S2 真机探针由软件测试智能体负责）
状态：**原型与可复现验证命令已完成；macOS Intel 真机上的构建、托盘与运行行为待复测**（Linux 环境无法链接/运行 AppKit/Metal 二进制）。

## 1. 核实结果

### 1.1 仓库

| 检查 | 结果 |
| --- | --- |
| `gh repo view yaofeng/ego-lite-mcp --json isEmpty,defaultBranchRef` | 仓库存在但 `isEmpty: true`，无默认分支/引用 |
| `git ls-remote https://github.com/yaofeng/ego-lite-mcp` | 空输出（无任何引用） |
| `multica repo checkout https://github.com/yaofeng/ego-lite-mcp` | 失败：`cannot resolve default branch ... bare cache ... has no usable refs` |

处理：按 Athena 指示在独立目录 `ego-lite-mcp/` 从零搭建并提交，推送 `main`（首个提交即建立默认分支），并在验收评论附源码包，便于测试智能体在 Intel Mac 上独立复测。没有可对比的既有 design 文档或代码。

### 1.2 依赖（已实际解析/下载）

Go（本环境 `go1.26.0 linux/amd64`，`GOPROXY=https://goproxy.cn,direct`）：

| 模块 | 解析结果 | 备注 |
| --- | --- | --- |
| `github.com/modelcontextprotocol/go-sdk v1.9.1` | 可下载 | 常量确认支持 `2026-07-28`、`2025-11-25`、`2025-06-18`、`2025-03-26`、`2024-11-05`；与计划协议集合一致 |
| `modernc.org/sqlite v1.64.0` | 可下载 | `go.mod` 要求 Go 1.26.0 |
| `golang.org/x/net v0.65.0` | 可下载 | `go.mod` 要求 Go 1.26.0 |
| `golang.org/x/sys v0.51.0` | 已引入 `go.mod`（Windows Job Object） | `go.mod` 要求 Go 1.26.0 |

> 裁决：计划写 Go 1.25，但当前版本依赖均要求 Go 1.26.0，且本机工具链为 1.26.0，故 `go.mod` 使用 `go 1.26.0`（详见 `docs/decisions.md`）。

Rust（本环境 `rustc 1.100.1` / `cargo 1.100.1`，由 `static.rust-lang.org` 安装；`desktop/rust-toolchain.toml` 固定 1.100.1）：

| crate | 锁定版本 | 说明 |
| --- | --- | --- |
| `gpui` | `0.3.0` | Zed 官方 crate；`default-features = false, features = ["font-kit"]` |
| `gpui_platform` | `0.3.0` | 提供 `application()`；启用 `runtime_shaders` + `font-kit` |
| `gpui_platform_macos` / `gpui_platform_apple` | `0.3.0` | 传递依赖 |
| `tray-icon` | `0.28.0` | 原生托盘（macOS AppKit / Windows `Shell_NotifyIconW`） |
| `muda` | `0.22.3` | `tray-icon` 菜单实现 |
| `serde` / `serde_json` | `1.0.230` / `1.0.157` | IPC 序列化 |
| `async-channel` | `2.5.0` | 托盘菜单事件 → GPUI 主线程任务桥接 |
| `Cargo.lock` | 566 packages | 已提交 |

未采用 `gpui-tray 0.3.0`：它依赖 `gpui ^0.2.2`，而 `gpui 0.2.2` 会引入 `gpui_media`（`build.rs` 需 `xcrun` + macOS SDK + bindgen），在当前环境无法构建且与 `gpui 0.3.0` 不兼容。改用 `tray-icon` 直接集成，菜单事件经 `MenuEvent::set_event_handler` → `async-channel` → GPUI 主线程 `cx.update` 处理。

## 2. 原型实现

### 2.1 Go 侧（`cmd/egomcp`、`internal/ipc`、`internal/ego`）

- NDJSON v1 协议（`internal/ipc/protocol.go`）：请求 `{v,id,method,params}`；响应 `{v,id,ok,result|error}`；事件 `{v,event,seq,data}`。日志只走 stderr，stdout 只承载协议帧。
- S1 方法：`system.status`（版本、pid、运行时长、ego-browser 路径、活跃子进程列表）、`system.echo`、`system.probe_child`（用配置的 `EGOMCP_EGO_BROWSER_PATH` 运行一个最小脚本，支持 `env`/`timeout_ms`，返回 `exit_code/duration_ms/paused/timed_out/canceled/stdout/stderr/child_pid/marker_hit`）、`system.cancel_children`、`system.shutdown`；启动事件 `service.started`。
- 进程生命周期：stdin EOF（GUI 退出或被强杀）、`system.shutdown`、`SIGINT`/`SIGTERM` 均触发 `KillAll()` 终止子进程树，等待在途 handler 最多 1.2s 后以 0 退出。
- `internal/ego`：`ExecRunner` 以 `ego-browser nodejs` 启动，脚本走 stdin；Unix 使用 `Setpgid` 进程组 + `kill(-pgid, SIGKILL)`；Windows 使用 Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `TerminateJobObject`）。每次调用后 `Close()` 兜底清理残留组员；超时/取消/KillAll 均杀整棵进程树。
- `pause` 文本在退出码 0 时仍被识别：`RunResult.PauseDetected` 检查 stderr 是否含 `Control of this task space is with the user`。

> S1 的最小脚本渲染与 `probe_child` 是诊断原型；正式 `RenderScript`（转义）、`ParseResult`、`Doctor` 在 Task 8 实现。`Runner`/`RunOptions`/`RunResult` 保持与计划 §5 契约兼容并扩展了 S1 所需字段。
>
> 按 Athena 追加要求，`testdata/fakeego` 已补入 `delayed_write`（CLI 退出后独立 writer 延迟写入）与 `node_reuse`（跨调用 node_id 复用、同调用按需启用 DOM/CSS/Performance、selector 重新解析）两个场景，语义与用法见 `testdata/fakeego/README.md`；对 Task 13/14 的验收约束记录在 `docs/decisions.md`。

### 2.2 Rust 侧（`desktop`）

- `src/ipc.rs`：与 Go 端一致的 v1 信封解析/校验（错误 JSON、缺字段、版本不符均拒绝）。
- `src/sidecar.rs`：spawn 子进程（stdin/stdout 管道，stderr 继承）；reader 线程按 `id` 分发响应并转发事件；stdout 关闭即标记 `Stopped{reason}` 并唤醒在途请求为 `NotRunning`；`request/request_timeout`；`shutdown(grace)` 先 `system.shutdown` → 等待退出 → 超时强杀 → 关闭 stdin；`Drop` 兜底。
- `src/tray_protocol.rs`：托盘菜单 id ↔ 命令映射（`show` / `quit`）。
- `src/app.rs`（仅在 macOS/Windows 编译）：
  - `QuitMode::Explicit`；启动时 spawn sidecar，创建托盘（“显示窗口”“退出”），打开窗口。
  - 窗口每 1.5s 经后台线程调用 `system.status` 并显示 sidecar 状态、版本、pid、活跃子进程、ego-browser 路径；显示最近 8 条 sidecar 事件。
  - 关闭窗口只清空窗口句柄，进程与 sidecar 保持运行；托盘“显示窗口”重新打开窗口（并激活）。
  - 托盘“退出”：后台线程 `shutdown(3s)`，完成后隐藏托盘并 `cx.quit()`。
  - GUI 被 `SIGKILL` 时由内核关闭 stdin 管道，sidecar 自行在 2s 内退出（不依赖 Rust 清理路径）。
  - sidecar 路径解析顺序：`EGOMCP_BIN` → 可执行文件同目录 `egomcp(.exe)` → macOS `.app/Contents/Resources/egomcp` → `PATH` 中的 `egomcp`。

## 3. 本环境实际执行的验证

环境：Linux x86_64（Ubuntu 容器，Go 1.26.0，Rust 1.100.1）。

```bash
./scripts/verify-s1.sh
# 等价于：
go test ./...
go test ./testdata/fakeego   # Go ./... skips directories named testdata
cargo test --manifest-path desktop/Cargo.toml
```

| 验证项 | 结果 | 证据摘要 |
| --- | --- | --- |
| `go test ./...` + `go test ./testdata/fakeego` | **PASS** | `cmd/egomcp`（IPC 往返/状态、shutdown 杀进程树、stdin EOF 2s 内退出并杀进程树、cancel_children、probe 超时、pause/exit1/ok 场景、缺 ego 路径报错）；`cmd/testpage`（三个页面与必需元素、404、缺失目录）；`internal/buildinfo`；`internal/ego`（成功、exit1、pause+exit0 检测、超时杀树、取消杀树、KillAll、4 并发、**delayed_write 独立 writer 在进程组清理后仍完成迟到写入**）；`internal/ipc`；`testdata/fakeego`（输出通道/退出码/暂停/`delayed_write`/`node_reuse` 跨调用编号复用与按需域启用） |
| `cargo test --manifest-path desktop/Cargo.toml` | **PASS** | 18 passed：IPC 解析/编码 7、托盘菜单映射 2、sidecar 进程管理 4（请求/响应/事件/错误、退出检测、请求超时、顽固 sidecar 强制终止）、`ui_model` 回归 5（窗口共享状态/事件保留/活跃子进程 0→1→0/反复开关不重复接线/停止态） |
| `go vet ./...` | PASS | — |
| Go 交叉编译（`CGO_ENABLED=0`） | **PASS** | `darwin/amd64`、`darwin/arm64`、`windows/amd64` 的 `cmd/...` 全部编译通过（含 Windows Job Object 代码） |
| macOS 目标 Rust 类型检查 | **PASS** | `MACOSX_DEPLOYMENT_TARGET=13.0 cargo check --target x86_64-apple-darwin` 与 `--target aarch64-apple-darwin` 均 0 错误 0 警告（见下方限制） |
| Windows 目标 Rust 检查 | **PASS（2026-12-19 更新）** | 用真实 LLVM 18.1.3 `llvm-rc` 在干净 target 目录执行 `cargo check --target x86_64-pc-windows-msvc` 通过；Windows GUI 链接构建与真机运行留待 Task 21（见 `docs/acceptance/windows-11.md`） |

**macOS 目标类型检查的限制（非真机构建）**：本机不是 macOS，无法链接/运行 AppKit、Metal 二进制。为完成 Rust 类型检查，使用了两个仅本地有效的桩：

1. `CC_x86_64_apple_darwin=~/bin/cc-darwin-shim`：把 `ring` 构建脚本传给宿主 gcc 的 Apple 专用参数（`-arch`、`-mmacosx-version-min` 等）去掉，仅为让 `cargo check` 通过，不产生 macOS 产物。
2. `gpui_platform_apple` 的 `build.rs` 在非 macOS 宿主上按 `#[cfg(target_os = "macos")]` 被编译为空操作，因此 `OUT_DIR/stitched_shaders.metal` 不会生成；类型检查前在对应 `OUT_DIR` 放置了空占位文件。**真机 macOS 上该 build.rs 会正常生成 `stitched_shaders.metal`（`runtime_shaders` 模式）**。

因此该步骤只能证明 `app.rs` 使用的 GPUI 0.3.0 / tray-icon 0.28.0 API 与 macOS 目标类型正确；**链接、Metal 运行时着色器、窗口与托盘行为必须在 Intel Mac 上实测**。

## 4. Intel Mac 真机复测步骤（S1 验收）

前置：macOS 13+ 候选目标、Xcode Command Line Tools（`xcode-select --install`）、Go ≥ 1.26（`go version`）、rustup（`curl --proto '=https' --tlsv1.2 https://sh.rustup.rs -sSf | sh`；进入 `desktop/` 时由 `rust-toolchain.toml` 自动使用 1.100.1）。网络需可达 crates.io 与 Go 模块代理（如受限：`go env -w GOPROXY=https://goproxy.cn,direct`）。

```bash
git clone https://github.com/yaofeng/ego-lite-mcp.git
# 或解压验收评论附带的源码包
cd ego-lite-mcp
./scripts/verify-s1.sh
```

脚本在 macOS 上会：构建 Go 三个二进制 → `go test ./...` → `cargo test` → `cargo build` GUI → 启动 GUI（使用 `bin/egomcp` 与 `bin/fakeego`）→ 找到 sidecar 子进程 → `kill -9` GUI → 轮询确认 sidecar 在 2s 内退出。失败会非零退出并打印日志。

### 4.1 手工托盘清单（脚本无法代替）

启动：

```bash
EGOMCP_BIN="$PWD/bin/egomcp" EGOMCP_EGO_BROWSER_PATH="$PWD/bin/fakeego" \
  ./desktop/target/debug/ego-lite-mcp-desktop
```

逐项记录实测结果与截图：

1. 终端出现 `ego-lite-mcp-desktop: starting sidecar from .../bin/egomcp`；窗口标题 `EgoLite MCP`。
2. 窗口在 2s 内显示 `sidecar: 运行中`、`版本 0.1.0-internal.1 · pid <N> · 活跃子进程 0 · ego-browser: .../fakeego`；“最近事件”含 `#1 service.started {"version":"0.1.0-internal.1","pid":<N>}`（证明 NDJSON 往返与事件通道）。
3. 菜单栏出现托盘图标；点击显示菜单项“显示窗口”“退出”。
4. 点击窗口红色关闭按钮：窗口消失；`pgrep -fl ego-lite-mcp-desktop` 与 `pgrep -fl egomcp` 仍存在。
5. 托盘菜单“显示窗口”：窗口重新出现并刷新状态（`sidecar: 运行中`）。
6. 托盘菜单“退出”：应用退出；`pgrep -fl egomcp` 为空、`pgrep -fl fakeego` 为空；应用退出码 0。
7. （可选补充）`go test -v ./internal/ego ./cmd/egomcp` 在 macOS 上复跑进程组清理用例（验证 macOS 上 `Setpgid` + `kill(-pgid)` 与 `ps` 桩）。

### 4.2 `MACOSX_DEPLOYMENT_TARGET` 最低值

```bash
# 候选值 13.0（本次 Linux 类型检查使用值）
MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --manifest-path desktop/Cargo.toml --release
otool -l desktop/target/release/ego-lite-mcp-desktop | grep -A3 LC_BUILD_VERSION
# 再依次尝试 12.0、11.0、10.15，记录首个失败值与报错
```

本次**未能在真机测量最低可构建/可运行版本**；只能确认 13.0 下类型检查通过。请在报告中写明实际通过的最低值（以及启动运行的最低系统版本），不要推断未测版本。

### 4.3 已知风险与回退

- **托盘集成**：`tray-icon` 在 `applicationDidFinishLaunching` 回调（GPUI `run` 回调时机）中创建。若菜单栏不出现图标或菜单点击无效：窗口会显示 `托盘创建失败：...`（构建失败时）；菜单点击无效时检查 stderr。按计划此时应停止并上报 Athena 选择回退：① 用 `objc2` 直接创建 `NSStatusItem`；② 回退到 `gpui 0.2.2 + gpui-tray 0.3.0`（需完整 Xcode/SDK 并接受更大依赖树）；③ 将托盘延后到 M2。
- **`runtime_shaders`**：为避免构建机缺少 `xcrun metal` 而启用。若真机启动时窗口空白或 Metal 着色器报错：移除 `gpui_platform` 的 `runtime_shaders` 特性（需要完整 Xcode 的 metal 工具链）重试并记录。
- **关窗语义**：当前是“关闭窗口 = 销毁窗口并驻留托盘，Show 重建窗口”，不是 AppKit 级隐藏；若验收要求严格隐藏而非重建，请上报后调整。
- **Windows**：GUI 与 Job Object 未在真机验证；Go 侧 Windows 代码通过交叉编译，Rust 桌面端通过 `cargo check --target x86_64-pc-windows-msvc`（真实 `llvm-rc`）交叉检查；原生构建与实机验证留待 Task 21（`docs/acceptance/windows-11.md`）。

## 5. 复测回报材料建议

- macOS 版本与 build、`uname -m`、`go version`、`rustc --version`、`cargo --version`、仓库 commit。
- `./scripts/verify-s1.sh` 原始输出（含 `kill -9` 用例结果）。
- 手工清单第 1–6 项逐项结果 + 窗口与托盘菜单截图。
- `MACOSX_DEPLOYMENT_TARGET` 各候选值构建结果与 `LC_BUILD_VERSION` 输出。
- 任何失败项的完整 stderr/日志与复现命令。

## 6. Intel Mac 复测问题修复（2026-12-18，对应报告 `01a2890f`）

### 6.1 S1 窗口刷新缺陷修复

- **根因**：旧实现 `start()` 创建并接线了一个 `AppView`（`wire_events`/`wire_status_loop` 都更新它），但 `show_window()` 每次都用 `cx.new(|_| AppView::new(...))` 新建一个**未接线**的视图挂到窗口上；因此窗口永久停在初始占位态，托盘重开也会再建一个未接线视图。
- **修复**（`desktop/src/app.rs`）：
  - 提取平台无关的 `desktop/src/ui_model.rs`：`SharedViewModel`（`Rc<RefCell<ViewModel>>`，持 `sidecar_line`/`status_line`/`tray_line`/`events`）与 `WindowLifecycle`（`wire_once()` 保证事件转发与状态轮询整个进程生命周期只接线一次；记录窗口开/关次数）。
  - `start()` 只创建**一个** `SharedViewModel` 和**一个**持久 `AppView` 实体（绑定该 model），把 view 存入 `AppState`；事件与状态任务更新共享 model 并 `view.update(... cx.notify())`。
  - `show_window()` 通过 `AppState.view.clone()` 挂载同一个持久视图，不再新建视图；首次打开与托盘“显示窗口”重开渲染同一份实时状态。关闭窗口时仅 `WindowRegistry.record_closed()` 清空 handle 并通知 `WindowLifecycle`；model 仍持续接收事件/状态，重开后立即可见。
  - `begin_quit` 保持原有 3s `shutdown` 宽限与退出流程。
- **回归测试**（`desktop/src/ui_model.rs`，Linux/macOS 均可运行）：
  - `first_open_and_tray_reopen_show_same_live_state`：首次与重开视图绑定同一共享 model，更新后快照一致且含实时版本/pid/活跃子进程/事件。
  - `events_are_retained_while_window_closed_and_across_reopen`：窗口关闭期间到达的事件保留到重开，并验证上限 8 条保留最新。
  - `active_children_count_tracks_zero_one_zero`：状态 0→1→0 更新后 `活跃子进程 0/1/0` 与“运行中”正确。
  - `repeated_window_open_close_never_rewires`：`wire_once()` 仅首次成功；10 次开关循环后 `wire_calls=1`，事件仍保留。
  - `stopped_sidecar_state_shows_reason`：sidecar 退出后显示已停止与原因。
- **真机复测点**：S1 手工清单第 2、5 项——首次启动窗口应显示 `sidecar: 运行中`、版本/pid/活跃子进程/ego-browser 路径及 `#1 service.started`；关窗再用托盘“显示窗口”后窗口显示同一份实时状态（可注入 `system.probe_child` 观察 `活跃子进程 0→1→0` 变化）；截图应不再与初始占位态相同。

### 6.2 Go 测试时序修复（冷启动等待 vs 被测操作计时）

- **原则**：冷启动/进程启动/首次事件/子进程 ready 等准备阶段使用独立的宽松预算（`coldStartWait = 30s`，不作为延迟断言）；被测操作（500ms 超时、取消/超时后清理、退出时限）单独计时。**退出时限保持不变**：sidecar 在 stdin EOF / shutdown 后 2s 内退出（`exitDeadline = 2s`）的断言原样保留；超时/取消后进程清理上限仍为 1s/5s。
- **`internal/ego/runner.go`**：`RunOptions.Timeout` 的计时器改为在子进程 launch（`startProcessTree`）成功后才启动；调用方 `context` 取消/截止语义不变。
- **`internal/ego/runner_test.go`**：
  - 新增 `FAKEEGO_READY_FILE`（hang 场景派生孙进程并写完 pid 文件后落盘）与 `readyDeadlineContext`：`TestExecRunnerTimeoutKillsTree` 在 ready 之前不设 500ms 截止，ready 后才开始计时；测试注入 `FAKEEGO_STARTUP_DELAY_MS=800`（大于被测 500ms 超时）证明冷启动不再被计入超时，随后仍断言 5s 内完成清理与进程树消失。
  - `TestExecRunnerOptionTimeoutKillsTree`：1.5s 超时 + 独立冷启动等待（若 Run 在 ready 前返回则给出明确诊断），ready 后计时清理；`Cancel`/`KillAll`/`DelayedWrite`/`ConcurrentFour` 的准备等待改用 `coldStartWait`，退出/清理时限不变。
- **`cmd/egomcp/main_test.go`**：`waitStarted(t)` 以 `coldStartWait` 等待 `service.started`（修复 2s 冷启动偶发失败）；`waitPidFile`/`waitActiveChildCount(1)` 等准备等待使用 `coldStartWait`；普通 IPC 请求使用 `requestWait=10s`；`TestStdinEOFExitsWithin2sAndKillsChildren` 仍在 `Close` 前启动计时并断言 ≤ `exitDeadline`（2s）；`TestProbeTimeoutKillsTree` 等待 `FAKEEGO_READY_FILE`（注入 800ms 慢启动 + 2000ms probe 超时），ready 后才断言超时清理时长 ≤5s，并保持子进程/孙进程 1s 内消失、`waitActiveChildCount(0, exitDeadline)`。
- **`testdata/fakeego`**：新增 `FAKEEGO_READY_FILE`、`FAKEEGO_STARTUP_DELAY_MS`（详见 `testdata/fakeego/README.md`）；`TestFakeEgoDelayedWriteAfterExit` 移除包含冷启动的总耗时断言，改为断言“CLI 退出时迟到文件尚不存在、随后延迟写入出现”。
- **`scripts/verify-s1.sh`**：显式追加 `go test ./testdata/fakeego`（Go `./...` 会跳过 `testdata` 目录，之前未被 `./...` 覆盖）。

### 6.3 本环境重复测试结果（Linux x86_64，Go 1.26.0 / Rust 1.100.1）

| 命令 | 结果 |
| --- | --- |
| `go test -count=1 ./...` + `go test -count=1 ./testdata/fakeego` | **PASS**（全部包；`internal/ego` 约 6.2s，`cmd/egomcp` 约 2.8s，fakeego 约 3.0s） |
| `go test -count=5 ./...`（并行包） | **PASS**（`cmd/egomcp` 11.7s、`internal/ego` 30.1s；无失败） |
| `go test -count=5 ./testdata/fakeego` | **PASS**（14.8s） |
| `GOMAXPROCS=2 go test -count=4 ./... ./testdata/fakeego` | **PASS**（`cmd/egomcp` 9.6s、`internal/ego` 24.2s、fakeego 11.9s） |
| `cargo test --manifest-path desktop/Cargo.toml` 连续 5 次 | **PASS**，每次 18 passed / 0 failed |
| `cargo check --target x86_64-apple-darwin` 与 `aarch64-apple-darwin`（`MACOSX_DEPLOYMENT_TARGET=13.0`，类型检查桩同上） | **PASS**，0 错误 0 警告 |
| Go 交叉编译 `darwin/amd64`、`darwin/arm64`、`windows/amd64`（`cmd/...` + `testdata/fakeego`，`CGO_ENABLED=0`） | **PASS** |

> 以上仍为 Linux 环境验证；`app.rs` 仅通过 macOS 目标类型检查，窗口/托盘真实行为待 Intel Mac 复测确认。

### 6.4 Intel Mac 复测步骤（修复版）

```bash
git pull   # 修复提交（见验收评论中的 commit）
./scripts/verify-s1.sh
# 重点复测 S1 手工清单第 2、5 项：
#  - 首次打开窗口 2s 内显示 sidecar: 运行中、版本/pid/活跃子进程/ego-browser、#1 service.started
#  - 托盘注入活动 fakeego 子进程后，活跃子进程显示 0→1→0
#  - 关闭窗口→托盘“显示窗口”：新窗口立即显示与首次一致的实时状态与已保留事件；截图不再等于初始占位态
#  - 反复关窗/重开多次：事件不重复、无重复订阅（状态请求频率不翻倍）
#  - 托盘“退出”仍为 2s 级退出且无残留 sidecar/fakeego
go test -count=5 ./... && go test -count=5 ./testdata/fakeego
cargo test --manifest-path desktop/Cargo.toml
```
