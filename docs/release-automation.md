# 版本 tag 自动构建与 GUI 版本号

## 1. 触发条件

`.github/workflows/release.yml` 仅在推送形如 `v<major>.<minor>.<patch>` 的 Git tag 时触发：

- 触发过滤：`on.push.tags: ['v[0-9]+.[0-9]+.[0-9]+']`，例如 `v0.1.0`、`v1.0.0`、`v12.34.56`。
- 不触发的 tag：`v0.1`、`v1`、`1.0.0`、`v1.0.0-rc1`、`v1.2.3.4`、`vfoo`、`V1.0.0` 等（即使被其他规则触发，`guard` 也会用 `scripts/release-version.sh` 校验，`valid=false` 时所有测试/构建/发布 job 均跳过）。
- 版本号由 tag 去掉前缀 `v` 派生（`scripts/release-version.sh`）：`v0.1.0 → 0.1.0`、`v1.0.0 → 1.0.0`。不在仓库内硬编码版本；本地/内部构建仍回退到 `0.1.0-internal.2`。

## 2. 版本注入位置

| 位置 | 注入方式 |
| --- | --- |
| Go sidecar `egomcp` | 构建时 `-ldflags "-X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Version=${VERSION} -X ...Commit=... -X ...BuildTime=..."`；`egomcp --version`/IPC `status.version` 输出 tag 版本 |
| Rust 桌面端 | 构建脚本设置 `EGOMCP_VERSION` / `EGOMCP_COMMIT` / `EGOMCP_BUILD_TIME`；`desktop/build.rs` 编译期注入 `EGOMCP_BUILD_VERSION/COMMIT/TIMESTAMP`，`build_info` 模块对外提供 `VERSION`、`version_line()`；未设置时回退 `CARGO_PKG_VERSION`（`0.1.0-internal.2`） |
| GUI 侧栏版本 | `desktop/src/views/shell.rs` 的 `displayed_version()` 读取 `build_info::VERSION`，侧栏底部显示 `0.1.0`（而非硬编码/`internal`）；概览英雄卡继续显示 sidecar 状态版本（tag 构建同为 `0.1.0`） |
| GUI 验收/诊断 | `EgoLiteMCP --version` 输出 `EgoLiteMCP <version> (commit <sha>, built <time>)`；acceptance 驱动 `state` 暴露 `build_info` 与 `ui_version`；`scripts/ui-theme-acceptance.py` 断言 `ui_version == build_info.version`，可用 `--expect-build-version 0.1.0` 校验 |
| macOS 包 | `build-info.txt` 的 `version=`、`Info.plist` 的 `CFBundleShortVersionString`、应用内 `README.txt` 版本行均写入 tag 版本 |
| Windows 包 | `build-info.txt`、`README.txt` 版本行写入 tag 版本；exe 内嵌版本与 `--version` 一致 |
| sidecar 暂存包/README | `package-internal.sh` 的 `build-info.txt` 与 README 版本行替换为 tag 版本 |

## 3. Workflow job 结构（`.github/workflows/release.yml`）

1. **guard**（`ubuntu-24.04`）：校验 `GITHUB_REF_NAME` 是否匹配 `^v[0-9]+\.[0-9]+\.[0-9]+$`，输出 `valid/version/tag`；后续 job 均以 `needs.guard.outputs.valid == 'true'` 为条件。
2. **test**（`ubuntu-24.04`）：校验 `release-version.sh`/shell 脚本语法；`CGO_ENABLED=0 go test ./...`；用 tag 版本 ldflags 构建 `bin/egomcp`、`bin/fakeego` 并核对 `egomcp --version`；以 `EGOMCP_VERSION=$VERSION`、`EGOMCP_EXPECT_BUILD_VERSION=$VERSION`、`EGOMCP_EXPECT_SIDECAR_VERSION=$VERSION` 运行 `cargo test --manifest-path desktop/Cargo.toml --locked` 并核对 `cargo run --bin ego-lite-mcp-desktop -- --version`。
3. **build-macos**（matrix：`macos-15-intel`/`x86_64` 与 `macos-15`/`arm64`）：执行 `scripts/package-internal.sh --arch "$ARCH" --version "$VERSION"`（调用 `build-macos.sh` + 冒烟），核对 `build-info.txt`、`Info.plist`、`egomcp --version`、`EgoLiteMCP --version` 均为 tag 版本，上传 zip/dmg/VERIFICATION/build-info/版本证据 artifact。
4. **build-windows**（`windows-2025`，x64）：执行 `scripts/build-windows.ps1 -Version $env:VERSION`（含 fakeego 冒烟），核对 `build-info.txt`、`egomcp.exe --version`、`EgoLiteMCP.exe --version`，上传 zip/VERIFICATION/SHA256SUMS-windows/build-info/版本证据 artifact。
5. **release**（`ubuntu-24.04`，`permissions: contents: write`）：下载全部 artifact，汇总资产并生成合并 `SHA256SUMS.txt` 及 `sha256sum -c` 自检；通过 `gh release create`（已存在则 `gh release upload --clobber`）创建/更新 GitHub Release 并附全部资产；另上传 checksum/version 证据 artifact。

## 4. tag `v0.1.0` 预期产物与检查点

预期资产（Release 附件与合并校验和）：

- `ego-lite-mcp-0.1.0-macos-x86_64.zip`、`ego-lite-mcp-0.1.0-macos-x86_64.dmg`
- `ego-lite-mcp-0.1.0-macos-arm64.zip`、`ego-lite-mcp-0.1.0-macos-arm64.dmg`
- `ego-lite-mcp-0.1.0-windows-amd64.zip`
- `SHA256SUMS.txt`（对上述全部文件及版本证据计算 SHA-256；`sha256sum -c` 全通过）
- 证据文件：`build-info-{macos-x86_64,macos-arm64,windows-amd64}.txt`、`VERIFICATION-*.txt`、`desktop-version-*.txt`、`sidecar-version-*.txt`、`SHA256SUMS-windows-amd64.txt`
- GitHub Release 标题 `EgoLite MCP v0.1.0`，附上述资产（未签名测试包说明写入 release notes）

检查点：

1. 推送 `v0.1.0` 后仅触发 `Release Build` workflow；`guard` 输出 `valid=true`、`version=0.1.0`、`tag=v0.1.0`；不出现针对 `main` 分支提交的运行。
2. `test` job 通过：Go 测试全绿；Rust 全量测试（含 `build_info` 注入断言、真实 sidecar 集成测试）通过；日志中 `egomcp --version` 与 `EgoLiteMCP --version` 均含 `0.1.0`。
3. 两个 macOS matrix job 与 Windows job 均成功；各自 `build-info.txt` 写入 `version=0.1.0`，`Info.plist` 的 `CFBundleShortVersionString=0.1.0`，桌面/侧车 `--version` 与构建信息一致；冒烟 `RESULT runtime=tested ... status=pass`。
4. `release` job 的合并 `SHA256SUMS.txt` 自检通过；GitHub Release 已创建并附全部 zip/dmg/校验和/证据文件。
5. 桌面 GUI（从任一 macOS 包启动）：侧栏底部版本显示 `0.1.0`（非 `0.1.0-internal.2`），概览英雄卡显示 `版本 0.1.0`；包内 `build-info.txt` 与 `Info.plist` 同为 `0.1.0`；`EgoLiteMCP --version` 显示 `EgoLiteMCP 0.1.0 (...)`。
6. 包仍未签名/未公证（macOS）/未 Authenticode 签名（Windows），属测试/内部发布用途；正式签名与公证另行处理。

## 5. 本地验证命令（不创建 tag）

```bash
# workflow 结构/触发规则/版注入 hook 校验（需要 PyYAML）
python3 scripts/test-release-workflow.py

# shell / PowerShell 语法
bash -n scripts/build-macos.sh scripts/package-internal.sh scripts/smoke-sidecar.sh scripts/release-version.sh
pwsh -NoProfile -Command '[System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path "scripts/build-windows.ps1"),[ref]$null,[ref]$e); if($e){$e; exit 1}'

# 版本派生
scripts/release-version.sh v0.1.0      # -> 0.1.0
scripts/release-version.sh v1.0.0      # -> 1.0.0
! scripts/release-version.sh v0.1      # 非 vX.Y.Z 返回非零

# Go/Rust 测试 + tag 版本注入（桌面 --version 显示 0.1.0）
CGO_ENABLED=0 go test ./...
mkdir -p bin
CGO_ENABLED=0 go build -trimpath \
  -ldflags "-X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Version=0.1.0 -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Commit=deadbeef -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.BuildTime=2026-12-19T00:00:00Z" \
  -o bin/egomcp ./cmd/egomcp
CGO_ENABLED=0 go build -trimpath -o bin/fakeego ./testdata/fakeego
EGOMCP_VERSION=0.1.0 EGOMCP_COMMIT=deadbeef EGOMCP_BUILD_TIME=2026-12-19T00:00:00Z \
EGOMCP_EXPECT_BUILD_VERSION=0.1.0 EGOMCP_EXPECT_SIDECAR_VERSION=0.1.0 \
  cargo test --manifest-path desktop/Cargo.toml
EGOMCP_VERSION=0.1.0 EGOMCP_COMMIT=deadbeef EGOMCP_BUILD_TIME=2026-12-19T00:00:00Z \
  cargo run --manifest-path desktop/Cargo.toml --bin ego-lite-mcp-desktop -- --version

# Linux/CI 打包脚本冒烟（验证 build-info/README/Info.plist/desktop --version 注入）
scripts/package-internal.sh --version 0.1.0
scripts/test-package-scripts.sh
```

## 6. 已知边界

- GitHub 托管 macOS runner 使用 `macos-15-intel`（x64）与 `macos-15`（arm64）；若未来 runner 标签变化，只需调整 `build-macos.strategy.matrix`，版本注入与校验逻辑不变。
- 本工作流不创建/移动 tag；tag 由维护者推送后触发。重复执行会更新已有 Release 资产（`--clobber`）。
- Windows 原生桌面链接/打包仅能在 GitHub Windows runner 或真实 Windows 机器验证；Linux 宿主只能完成交叉类型检查与 Go 包冒烟。
- 真实 macOS 系统外观通知、原生标题栏、硬件滚轮等既有未覆盖项与发布构建无关，仍按既有验收清单待测。

## 7. 手动触发测试 workflow（`.github/workflows/test.yml`）

`.github/workflows/test.yml`（workflow 名称 `Manual Tests`）仅由 `workflow_dispatch` 手动触发，不在 push / PR 时自动运行，也不会创建 tag 或 GitHub Release。它把原本只在发版打 tag 时才执行的测试（尤其是 Windows 专属测试）变成可随时手动运行的任务。

### 触发方式

- GitHub Web：Actions → `Manual Tests` → `Run workflow`。`Use workflow from` 选择包含本 workflow 的分支（合并后保持 `main`）；`ref` 输入要测试的分支、tag 或 commit SHA，默认 `main`。
- GitHub CLI：

  ```bash
  gh workflow run test.yml --ref main -f ref=main
  gh workflow run test.yml --ref main -f ref=v0.1.0
  gh workflow run test.yml --ref main -f ref=feature/my-branch
  ```

- 若 `ref` 匹配 `v<major>.<minor>.<patch>` 的 tag，Ubuntu 任务用 `scripts/release-version.sh` 从 tag 派生版本号；其他分支或 commit 回退到 `desktop/Cargo.toml` 的包版本（当前 `0.1.0-internal.2`）。两种情况下都执行与发版一致的 `EGOMCP_VERSION` / `EGOMCP_EXPECT_*` 版本注入校验。

### 任务内容

| 任务 | runner | 内容 |
| --- | --- | --- |
| `test-ubuntu` | `ubuntu-24.04` | 命令与 `release.yml` 的 `test` 任务一致：`python3 scripts/test-release-workflow.py`（PyYAML 可用时）、`release-version.sh` 与 shell 脚本语法校验、`CGO_ENABLED=0 go test ./...`、构建 `bin/egomcp` 与 `bin/fakeego` 并核对 `egomcp --version`、以 `EGOMCP_VERSION` / `EGOMCP_EXPECT_*` 注入运行 `cargo test --manifest-path desktop/Cargo.toml --locked` 及桌面端 `--version` |
| `test-windows` | `windows-2025` | 覆盖 Windows 专属测试（如 `//go:build windows` 的 Go 测试与 `#[cfg(target_os = "windows")]` 的桌面端测试）：`CGO_ENABLED=0 go test ./...`、`CGO_ENABLED=0 go test ./testdata/fakeego`，构建 `bin/egomcp.exe` 与 `bin/fakeego.exe`（与 `release.yml` 的 Windows 产物命名一致，桌面端测试按 `.exe` 后缀查找），再执行 `cargo test --manifest-path desktop/Cargo.toml --locked` |

两个任务的工具链与 `release.yml` 保持一致：`actions/setup-go@v5`（`go-version-file: go.mod`、`cache: true`）与 `dtolnay/rust-toolchain@stable`。

`test-windows` 的 Go 测试、fakeego 测试、sidecar 构建与 Rust 测试步骤设置了 `continue-on-error: true`，前一步失败仍会继续执行后面的独立步骤，便于一次运行暴露全部 Windows 问题。由于 `continue-on-error` 会把步骤结论显示为成功，任务末尾的 `Check test results` 步骤（`if: always()`）会读取各步骤的 `outcome` 并写入汇总日志，只要任一步骤不是 `success` 就以退出码 1 结束，确保任务最终仍为失败状态；随后仍会上传失败日志。

### 查看结果与失败日志

- Actions → `Manual Tests` 中打开对应运行，可分别查看 `test-ubuntu` / `test-windows` 的状态与完整步骤日志。
- 任一任务失败时，该任务会把全部步骤输出汇总到 `logs/ubuntu.log` 或 `logs/windows.log`，并以 artifact `test-logs-ubuntu` / `test-logs-windows` 上传（保留 14 天）。Windows 任务即使中途多个步骤失败也会先跑完剩余独立步骤，并在 `logs/windows.log` 的 `test result summary` 段列出各步骤 `outcome`。在运行页面底部 `Artifacts` 区域下载即可一次定位全部失败原因，无需重新运行。
- 本地校验两个 workflow 的结构（需要 PyYAML）：`python3 scripts/test-release-workflow.py`，同时校验 `release.yml` 与 `test.yml`。
