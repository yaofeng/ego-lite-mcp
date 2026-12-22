# 项目状态与验收归档

> 本文件保留原 README 中的里程碑、Task 验收进度、内部打包与平台验收记录，供追溯与维护参考；面向 Harness 接入的使用说明见仓库根目录 [README](../README.md)。

## 1. 里程碑与当前进度

以下为 0.1.0-internal.2 阶段的验收记录（后续桌面端迭代与发布 tag 见 git 历史与 GitHub Releases）：

**M0 + S1 通过 G0；M1 Go 控制面通过 G1 验收（Task 2–15）；M2 GPUI 桌面管理端（Task 16–17）通过 G2 离屏复测**。M3 内部打包（Task 18）已实现：跨平台打包/冒烟脚本、无外部依赖 `egosmoke`、安装目录内嵌 sidecar 与本机 ego-browser 自动定位、安装包 README 与运维文档。`0.1.0-internal.1` 因导航后域名校验缺陷暂停分发，当前修复版为 **`0.1.0-internal.2`**（`75b0a04`；越域 302/新标签/批量/延迟跳转读取前复核、`domain_blocked` 阻断与无内容泄露、审计/安全关闭回归）。**Task 19 Intel Mac 真机验收通过（98/98，见 `docs/acceptance/intel-mac.md`）；Task 20 客户端互通通过（Codex app-server 直连 33/33、Claude Code HTTPS+GPUI 32/32，见 `docs/acceptance/clients.md` 与 `docs/clients.md`）；Windows x64 桌面交叉检查用真实 `llvm-rc` 通过**；Task 21（Apple Silicon / Windows 11 原生+真机 / 最低 macOS）脚本与缺口见 `docs/acceptance/`。桌面端构建与界面验收清单见 `docs/desktop-management.md`。

M1 已包含：配置/网络校验、SQLite 存储、API Key 鉴权、23 工具权限策略、域名/CDP 白名单/文件规则、脱敏审计与保留期、ego 适配器与 doctor、双协议 Streamable HTTP `/mcp`（2026-07-28 stateless + 2025 旧版 stateful）、会话状态机与显式用户授权恢复、高级能力（page_evaluate / 9 项 CDP 白名单 / 文件上传下载 / frp_credentials）、本地 NDJSON IPC 与 sidecar 生命周期。**内网穿透（PPY-49）**：桌面端新增「内网穿透」工作区，内嵌官方 frps 默认关闭，支持草稿/已生效配置、多个 frpc 对外接入地址与 frps 本机监听分开管理、状态/客户端/代理监控与 Token 一次性显示；MCP 工具 `frp_access_info` 返回全部生效接入地址、端口、认证方式、TLS 与可用的 frpc 配置，Token 仅向具备 `frp_credentials` 高级能力的 Key 返回，日志/活动历史/事件/IPC 状态均脱敏。详见 `docs/m1-implementation.md` 与 `docs/frp-server.md`。

## 2. 内部打包与冒烟（0.1.0-internal.2，未签名）

```bash
# 构建 egomcp / egosmoke / fakeego（本机 + 交叉编译）
CGO_ENABLED=0 go build -trimpath -o bin/egomcp ./cmd/egomcp
CGO_ENABLED=0 go build -trimpath -o bin/egosmoke ./cmd/egosmoke
CGO_ENABLED=0 go build -trimpath -o bin/fakeego ./testdata/fakeego

# 仓库/暂存目录冒烟（复制到独立安装目录后验证 egosmoke 定位内嵌 sidecar + IPC + /mcp）
scripts/smoke-sidecar.sh --dir bin --ego-browser bin/fakeego

# macOS 原生（Intel Mac 复验入口）：生成 EgoLiteMCP.app/.zip/.dmg + SHA256SUMS 并自动冒烟
scripts/package-internal.sh --all-arches
# 或单架构：scripts/build-macos.sh --arch x86_64 [--no-dmg]

# Windows 原生（PowerShell）：生成 EgoLiteMCP.exe/egomcp.exe/egosmoke.exe zip + SHA256 并自动冒烟
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1

# Linux/CI（无原生 GUI 链接器）：生成侧车暂存 zip + 安装目录解析/冒烟证据
scripts/package-internal.sh

# 打包/冒烟脚本回归（架构判定、异架构静态校验待实跑、本机运行失败报错、完整清单）
scripts/test-package-scripts.sh
```

打包脚本按宿主与二进制架构决定运行/静态校验：异架构产物做静态校验并明确标记 `PENDING real run`；本机可运行包运行失败会非零退出；`package-internal.sh` 无论单个架构成败都会生成完整 `SHA256SUMS.txt` 与 `VERIFICATION.txt`（Windows 为 `SHA256SUMS-windows.txt` / `VERIFICATION-windows.txt`）。

- 安装目录启动时桌面端自动定位内嵌 `egomcp`（macOS `Contents/Resources/egomcp` / Windows 同目录 `egomcp.exe`）与本机 `ego-browser`（`EGOMCP_EGO_BROWSER_PATH` → 应用目录/PATH → 常见安装位置）；可用 `EgoLiteMCP --print-resolution` 查看结果。
- 文档：内网穿透 `docs/frp-server.md`、远程接入 `docs/remote-access.md`、客户端 `docs/clients.md`、权限与审计 `docs/permissions-and-audit.md`、工具矩阵 `docs/tool-matrix.md`、故障排查 `docs/troubleshooting.md`、兼容性矩阵 `docs/compatibility-matrix.md`、验收归档 `docs/acceptance/`。

## 3. 版本 tag 自动构建

推送 `v<major>.<minor>.<patch>` tag（如 `v0.1.0`）会触发 `.github/workflows/release.yml`：校验 tag、从 tag 派生版本并注入 Go `buildinfo` 与 Rust 桌面构建（侧栏/`--version`/`build-info` 显示 `0.1.0`）、运行 Go/Rust 测试、构建 macOS x86_64/arm64 与 Windows x64 zip/dmg、生成合并 `SHA256SUMS.txt` 并创建 GitHub Release 附产物。tag 不匹配 `vX.Y.Z` 时不触发/不构建。详见 `docs/release-automation.md`。

```bash
python3 scripts/test-release-workflow.py   # 本地校验 workflow 结构与版本注入 hook
scripts/package-internal.sh --version 0.1.0
```

## 4. 平台验收（Task 19 / 20 / 21）

```bash
# Task 19 真实 ego-lite 验收（macOS 真机；Linux 可用 --allow-fake-ego 自检脚本）
scripts/verify-real-ego.sh --ego-browser "$(command -v ego-browser)"

# Task 21 macOS 平台验收（Apple Silicon / 最低 macOS；Linux 可 --static-only 静态校验）
scripts/verify-platform.sh --zip dist/ego-lite-mcp-0.1.0-internal.2-macos-arm64.zip \
  --arch arm64 --ego-browser "$(command -v ego-browser)" --require-run

# Task 21 Windows 11 平台验收（PowerShell，Windows 真机）
powershell -ExecutionPolicy Bypass -File scripts\verify-platform.ps1 \
  -Package dist\ego-lite-mcp-0.1.0-internal.2-windows-amd64.zip -EgoBrowser "C:\path\to\ego-browser.exe"

# Task 20 客户端复测（详见 scripts/client-smoke/README.md）
python3 scripts/client-smoke/codex_appserver.py --app /path/to/EgoLiteMCP.app
python3 scripts/client-smoke/claude_https_gpui.py --app /path/to/EgoLiteMCP.app \
  --harness-bin /path/to/gpui-acceptance --gui-tools /path/to/gpui-tools
```

- 未签名内部包仅限内部测试：macOS `xattr -dr com.apple.quarantine ...` / 右键打开；Windows SmartScreen“仍要运行”/`Unblock-File`。正式签名与公证为 Task 22。
- S1 真机托盘/窗口复测步骤与已知风险见 `docs/spikes/s1-gpui-ipc.md`；已确认的决策见 `docs/decisions.md`。
- 验收归档：`docs/acceptance/`（intel-mac、clients、apple-silicon、windows-11、macos-min、desktop-theme）。
- 兼容性、仍未实机覆盖的平台与后续缺口见 `docs/compatibility-matrix.md`。
