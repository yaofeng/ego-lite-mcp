# Task 21 验收记录：macOS Apple Silicon（arm64）

- 状态：**待真机执行（PENDING）**。本轮（Linux 开发宿主）只完成 arm64 包静态校验，未在 Apple Silicon 实机运行；不得据此宣称 Apple Silicon 运行时支持。
- 目标版本：`0.1.0-internal.2`，commit `75b0a04`。
- 已知产物：`ego-lite-mcp-0.1.0-internal.2-macos-arm64.zip`，13,514,432 bytes，SHA-256 `37f45a71401572ff232332443a87b456e9f40eb8519da6f06f839969fd74a6a9`；`build-info.txt`：`version=0.1.0-internal.2 arch=arm64 commit=75b0a04`；打包清单 `75b0a04-VERIFICATION.txt` 记录 `arch=arm64 runtime=pending status=pass`（仅静态：Mach-O arm64、Info.plist、README）。

## 复测前置

1. Apple Silicon Mac（arm64），已解锁登录会话；`ego-browser` 已安装并登录（记录 CLI/app/skill 版本）。
2. 从 Intel Mac 验收分卷重组 arm64 ZIP 并核对 SHA-256（见 `docs/acceptance/intel-mac.md` §1 / 评论 `01a28b8d-9f8c-7126-8949-b7aa51417c7b` 的分卷清单）。
3. 本仓库检出 `75b0a04` 或更新版本（包含 `scripts/verify-platform.sh` 与 `scripts/lib/platform_checks.py`）。

## 执行步骤

```bash
# 1) 校验分卷/包（若使用分卷）
shasum -a 256 ego-lite-mcp-0.1.0-internal.2-macos-arm64.zip
# 期望 37f45a71401572ff232332443a87b456e9f40eb8519da6f06f839969fd74a6a9

# 2) 运行平台验收（macOS 原生；首次使用先建 Go/Rust 仅用于构建仓内脚本所需二进制）
scripts/verify-platform.sh \
  --zip /path/to/ego-lite-mcp-0.1.0-internal.2-macos-arm64.zip \
  --arch arm64 \
  --ego-browser "$(command -v ego-browser)" \
  --expect-version 0.1.0-internal.2 --expect-commit 75b0a04 \
  --require-run \
  --out build/verify-platform/apple-silicon
```

脚本自动执行并输出 `PASS/FAIL/SKIP/MANUAL` 与 `RESULT platform=macos host=Darwin/arm64 arch=arm64 runtime=tested status=...`：

- 静态：`.app` 文件齐全、Info.plist（版本/Bundle ID/`LSMinimumSystemVersion`）、build-info、`lipo`/`file` 确认 desktop/sidecar/egosmoke 均为 Mach-O arm64 且一致、宿主 macOS ≥ 声明最低版本、`egomcp --version` 含版本/commit。
- 运行：`scripts/smoke-sidecar.sh`（隔离安装副本 `--print-resolution` + `egosmoke`）；`scripts/lib/platform_checks.py`（doctor、18 核心工具、核心链路、handoff/显式 IPC 批准、4 并发会话无串页、超时/取消进程树、允许域重定向阻断、Space 前后计数）；安装包 `EgoLiteMCP.app` 单实例与 GUI 退出后 sidecar 退出检查。
- 人工（脚本打印 MANUAL 清单）：真实窗口启动、关窗驻留托盘、托盘显示/退出、History 页显式审批对话框、设置风险提示与重启。

## 验收需记录并回填

- 主机：macOS 版本/build、芯片型号（`sw_vers`、`sysctl -n machdep.cpu.brand_string`）。
- 结果：`build/verify-platform/apple-silicon/report.txt` 与 `platform-checks.json`（全部 PASS/FAIL/SKIP/MANUAL 计数），附脱敏截图（窗口/托盘/审批框）。
- 客户端：可追加运行 `scripts/client-smoke/codex_appserver.py` 与 `claude_https_gpui.py`（需真实 Codex/Claude Code 与离屏 GPUI harness），结果记录至 `docs/acceptance/clients.md`。
- 通过后更新：`docs/compatibility-matrix.md` 将 arm64 行从“未在 Apple Silicon 实机运行”改为实测通过并记录 macOS 版本；如发现缺陷另开修复任务并复跑。

## 当前缺口

| 缺口 | 说明 |
| --- | --- |
| arm64 真机运行 | 本轮未执行；仅静态校验通过 |
| Apple Silicon 上的客户端互通 | 仅在 Intel Mac 验证，arm64 需复测 |
| 真实窗口/托盘人工交互 | 需解锁桌面会话 |
| 最低 macOS 版本 | 见 `docs/acceptance/macos-min.md`（在最低可得版本执行） |