# Task 21 验收记录：最低 macOS 版本

- 状态：**待真机执行（PENDING）**。当前只实测过 macOS 26.3.1（Intel x86_64，见 `docs/acceptance/intel-mac.md`）；`Info.plist` 的 `LSMinimumSystemVersion=13.0` 仍为策略值，未在任何 13/14/15 系统上运行，**不得宣称支持这些旧版本**。
- 策略：在可获得的最低 macOS 版本（13 / 14 / 15 虚拟机或真机）跑完整冒烟；记录实际通过的最低版本并回填 `packaging/macos/Info.plist`、`scripts/build-macos.sh`（`MACOSX_DEPLOYMENT_TARGET` 默认 13.0）、`docs/compatibility-matrix.md` 与 `packaging/macos/README.txt`。若无法获得旧系统，最低版本记为已实测最低版本并在报告与兼容矩阵标明缺口。

## 前置

1. 可用的最低版本 macOS 主机/虚拟机（记录 `sw_vers -productVersion` 与 build、芯片/架构）。
2. 对应架构的 `0.1.0-internal.2`（`75b0a04`）内部包：Intel 用 x86_64 ZIP（SHA-256 `ca32cfd3cb79d10bf9c25096add3efe0aabc2f29e96baf4788cd90c35c065427`），Apple Silicon 用 arm64 ZIP（SHA-256 `37f45a71401572ff232332443a87b456e9f40eb8519da6f06f839969fd74a6a9`）。
3. 本仓库检出含 `scripts/verify-platform.sh` 的提交；本机安装真实 `ego-browser`（记录版本）或先验证安装/启动/doctor（无真实 ego 时以 `--allow-fake-ego` 仅做脚本自检，不计真机通过）。

## 执行

```bash
# 在最低版本 macOS 上，用对应架构包运行；宿主 macOS 低于 plist 声明最低版本会直接失败
scripts/verify-platform.sh \
  --zip /path/to/ego-lite-mcp-0.1.0-internal.2-macos-<arch>.zip \
  --arch <x86_64|arm64> \
  --ego-browser "$(command -v ego-browser)" \
  --expect-version 0.1.0-internal.2 --expect-commit 75b0a04 \
  --require-run \
  --out build/verify-platform/macos-min
```

脚本检查项见 `docs/acceptance/apple-silicon.md`（静态 + `smoke-sidecar.sh` + `platform_checks.py` + 单实例/生命周期 + MANUAL 清单）。

## 记录与回填

- 实际最低通过版本：`macOS <version> (build <build>)`，主机架构/芯片，ego-browser 版本。
- `report.txt` 与 `platform-checks.json` 结果、脱敏截图（窗口/托盘/审批框）。
- 若该版本 < 26.3.1 且通过：更新 `docs/compatibility-matrix.md` 运行时表格，将其列为已实测最低版本；如与 `LSMinimumSystemVersion=13.0` 不一致，同步更新 `packaging/macos/Info.plist`（构建前由 `scripts/build-macos.sh` 写入）与文档策略（只声明已实测支持的最低版本）。
- 若旧版本启动失败/依赖缺失：记录失败现象与最低依赖（例如 GPUI/系统库要求），将 `LSMinimumSystemVersion` 提高到实际可运行版本并在兼容矩阵标明；该失败不阻塞其它平台记录，但 G4 前必须闭环。

## 当前缺口

| 缺口 | 说明 |
| --- | --- |
| macOS 13/14/15 实机或虚拟机 | 尚未获得/执行；当前仅 26.3.1 Intel 实测 |
| 旧系统上的真实 ego-browser 兼容性 | 取决于 ego-lite 官方支持矩阵，需在目标系统记录版本 |
| 旧系统上的窗口/托盘真人工交互 | 需解锁桌面会话按 MANUAL 清单核对 |