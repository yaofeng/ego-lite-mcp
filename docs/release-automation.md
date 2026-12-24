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
2. **test**（`ubuntu-24.04`）：校验 `release-version.sh`/shell 脚本语法；`CGO_ENABLED=0 go test ./...`；用 tag 版本 ldflags 构建 `bin/egomcp`、`bin/fakeego` 并核对 `egomcp --version`；以 `EGOMCP_VERSION=$VERSION`、`EGOMCP_EXPECT_BUILD_VERSION=$VERSION`、`EGOMCP_EXPECT_SIDECAR_VERSION=$VERSION` 运行 `cargo test --manifest-path desktop/Cargo.toml --locked` 并核对 `cargo run --bin ego-lite-mcp-desktop -- --version`。`actions/setup-go@v5` 保持 `cache: true`。
3. **build-macos**（单个 `macos-15`（arm64）job 串行构建双架构：先 `x86_64` 交叉编译 `x86_64-apple-darwin`，再 `arm64` 原生构建 `aarch64-apple-darwin`）：`setup-go` 设 `cache: false`；`rustup target add x86_64-apple-darwin aarch64-apple-darwin` 后恢复 `Swatinem/rust-cache@v2.9.3` 缓存（`workspaces: "desktop -> target"`、`key: macos-x86_64-apple-darwin-aarch64-apple-darwin-release`、`add-job-id-key: false`、`save-if: false`，只读 `main` 预热缓存，不往 tag ref 写缓存）。按 `x86_64`、`arm64` 顺序循环执行 `scripts/package-internal.sh --arch "$arch" --version "$VERSION"`（调用 `build-macos.sh`，`cargo build --release --locked` + 冒烟），然后执行 `scripts/verify-macos-package.sh --arch "$arch" --version "$VERSION" --out "release-out/macos-${arch}"`：立即核对 `build-info.txt`、`Info.plist` 与版本证据并按架构分目录暂存（`dist/EgoLiteMCP.app` 是固定路径，会被下一个架构覆盖）；同架构或 Rosetta 2 可用（`/usr/bin/arch -x86_64 /usr/bin/true` 成功）时动态执行 `egomcp --version` / `EgoLiteMCP --version`，否则静态校验 Mach-O 格式/架构与 `build-info.txt`/`Info.plist` 版本元数据，并在日志和 `VERIFICATION-macos-<arch>.txt` 明确写入 `verify_runtime=static ... reason=rosetta_unavailable`（不伪装成动态测过）；最后分两次上传原有 `release-macos-x86_64` 与 `release-macos-arm64` artifact（zip/dmg/VERIFICATION/build-info/版本证据文件名不变）。
4. **build-windows**（`windows-2025`，x64）：`setup-go` 设 `cache: false`；在 `dtolnay/rust-toolchain@stable` 后恢复 `Swatinem/rust-cache@v2.9.3` 缓存（`workspaces: "desktop -> target"`、`key: windows-x86_64-pc-windows-msvc-release`、`add-job-id-key: false`、`save-if: false`）。执行 `scripts/build-windows.ps1 -Version $env:VERSION`（含 `cargo build --release --locked` 与 fakeego 冒烟），核对 `build-info.txt`、`egomcp.exe --version`、`EgoLiteMCP.exe --version`，上传 zip/VERIFICATION/SHA256SUMS-windows/build-info/版本证据 artifact。
5. **release**（`ubuntu-24.04`，`permissions: contents: write`）：下载全部 artifact，汇总资产并生成合并 `SHA256SUMS.txt` 及 `sha256sum -c` 自检；通过 `gh release create`（已存在则 `gh release upload --clobber`）创建/更新 GitHub Release 并附全部资产；另上传 checksum/version 证据 artifact。

> 缓存 key 说明：`Swatinem/rust-cache@v2.9.3` 会自动把 runner OS/架构、rustc 版本、Cargo.toml/Cargo.lock 哈希加入 key；`key` 的 `macos-x86_64-apple-darwin-aarch64-apple-darwin-release`（单 job 同时构建两个 macOS target，cargo 在 `desktop/target/<triple>/` 下天然隔离两个架构的产物）与 `windows-x86_64-pc-windows-msvc-release` 区分平台/target/profile，`add-job-id-key: false` 保证 `test.yml` 预热 job 与 `release.yml` 构建 job 命中同一缓存。release job 的 `save-if: false` 避免 tag ref 残留下次 tag 读不到的缓存；缓存写入只由 `main` 上的预热 job 完成（见第 7 节）。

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
3. `macos-15` 双架构 job（单 job 先 x86_64 交叉编译、后 arm64 原生构建）与 Windows job 均成功；各自 `build-info.txt` 写入 `version=0.1.0`，`Info.plist` 的 `CFBundleShortVersionString=0.1.0`；arm64 包冒烟 `RESULT runtime=tested ... status=pass`，x86_64 包在 arm64 runner 上按 Rosetta 可用性输出动态 `--version` 或静态校验（`RESULT runtime=pending ... status=pass`、`verify_runtime=static ... reason=rosetta_unavailable`），`desktop-version-macos-<arch>.txt` / `sidecar-version-macos-<arch>.txt` 如实记录结果；产物仍为 zip + dmg，文件名与下载后的 artifact 名不变（`release-macos-x86_64`、`release-macos-arm64`）。
4. `release` job 的合并 `SHA256SUMS.txt` 自检通过；GitHub Release 已创建并附全部 zip/dmg/校验和/证据文件。
5. 桌面 GUI（从任一 macOS 包启动）：侧栏底部版本显示 `0.1.0`（非 `0.1.0-internal.2`），概览英雄卡显示 `版本 0.1.0`；包内 `build-info.txt` 与 `Info.plist` 同为 `0.1.0`；`EgoLiteMCP --version` 显示 `EgoLiteMCP 0.1.0 (...)`。
6. 包仍未签名/未公证（macOS）/未 Authenticode 签名（Windows），属测试/内部发布用途；正式签名与公证另行处理。
7. 若已在 `main` 运行 `warm_release_cache=true` 预热，则 `build-macos` / `build-windows` 日志出现 rust-cache 恢复命中（`cache-hit` 为 `true` 或 partial restore）且 `cargo build --release` 只重编 `ego-lite-mcp-desktop` 本 crate；tag run 不产生 tag 级 Rust 缓存条目。

## 5. 本地验证命令（不创建 tag）

```bash
# workflow 结构/触发规则/版注入 hook 校验（需要 PyYAML）
python3 scripts/test-release-workflow.py

# shell / PowerShell 语法
bash -n scripts/build-macos.sh scripts/package-internal.sh scripts/verify-macos-package.sh scripts/smoke-sidecar.sh scripts/release-version.sh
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

- GitHub 托管 macOS runner 统一使用 `macos-15`（arm64）：arm64 包原生构建，x86_64 包通过 `x86_64-apple-darwin` 交叉编译，不再依赖 `macos-15-intel`（历史上 Intel runner 排队 2m29s、`cargo build --release` 约 14m01s，而 Apple Silicon 上同代码约 3m01s）。选择**单 job 串行双架构**而非两个并行 job：只需抢占一个 `macos-15` runner 槽位，避免两个并行 job 在容量紧张时互相排队（分支验证期间实测出现过两个并行 `macos-15` job 排队 15 分钟后被 GitHub 以 `job was not acquired by Runner of type hosted` 取消的情况）；同一 runner 上 host proc-macro / build script 在两个 target 间共享编译；macOS 缓存为一个 entry，按 `<triple>` 子目录隔离两个架构产物。代价是冷构建时两个架构串行叠加（预热命中后每个架构仅重编 workspace crate + 打包），但在 `main` 预热后串行总耗时仍远低于原 Intel 构建。若未来 runner 标签或容量变化，只需调整 `build-macos` 的 matrix/loop 配置，版本注入与校验逻辑不变。`scripts/verify-macos-package.sh` 封装了元数据核对、Rosetta/静态 Mach-O 校验与按架构暂存，`release.yml` 与 `test.yml` 复用同一逻辑。
- x86_64 包在 `macos-15`（arm64）runner 上是否可执行取决于 Rosetta 2：可执行时 Verify 动态运行 `--version`（`verify_runtime=rosetta`），否则静态校验 Mach-O 架构与版本元数据并显式记录 `verify_runtime=static ... reason=rosetta_unavailable`；`smoke-sidecar.sh` 对异架构包同样输出 `RESULT runtime=pending`。真实 x86_64 运行时验证仍需 Intel Mac 或安装 Rosetta 的环境补测。
- Rust release 缓存策略：`release.yml` 只恢复不保存（`save-if: false`），避免 tag ref 写入其他 tag 无法读取的缓存；缓存写入由 `test.yml` 的 `warm-macos` / `warm-windows` job 完成，缓存归属 `refs/heads/main`（或手动触发时的分支 ref）。缓存 key 包含 runner OS/架构、rustc 版本、Cargo.toml/Cargo.lock 哈希以及 target/profile key；`Cargo.lock`、依赖或 Rust 工具链变化后需要重新预热。rust-cache 保存前自动清理 workspace crate、增量产物与非依赖文件，单平台缓存体积可控；如分支预跑留下多余缓存，可用 GitHub Cache API 清理。
- `main` 预热是手动按需方案（默认 `warm_release_cache: false`，普通 Manual Tests 与每次合并 `main` 都不会额外占用 runner 或写入重复缓存）：合并到 `main` 后、发版打 tag 前执行一次 `gh workflow run test.yml --ref main -f ref=main -f warm_release_cache=true`，待 `warm-macos` / `warm-windows` 两个预热 job 成功后推送 tag；若未预热，tag run 仍可冷构建，只是耗时较长。
- 本工作流不创建/移动 tag；tag 由维护者推送后触发。重复执行会更新已有 Release 资产（`--clobber`）。
- Windows 原生桌面链接/打包仅能在 GitHub Windows runner 或真实 Windows 机器验证；Linux 宿主只能完成交叉类型检查与 Go 包冒烟。
- 真实 macOS 系统外观通知、原生标题栏、硬件滚轮等既有未覆盖项与发布构建无关，仍按既有验收清单待测。

## 7. 手动触发测试 workflow（`.github/workflows/test.yml`）

`.github/workflows/test.yml`（workflow 名称 `Manual Tests`）仅由 `workflow_dispatch` 手动触发，不在 push / PR 时自动运行，也不会创建 tag 或 GitHub Release。它把原本只在发版打 tag 时才执行的测试（尤其是 Windows 专属测试）变成可随时手动运行的任务，并提供可选的 `main` release 缓存预热任务（`warm_release_cache`）。

### 触发方式

- GitHub Web：Actions → `Manual Tests` → `Run workflow`。`Use workflow from` 选择包含本 workflow 的分支（合并后保持 `main`）；`ref` 输入要测试的分支、tag 或 commit SHA，默认 `main`；需要预热 release 缓存时勾选 `warm_release_cache`。
- GitHub CLI：

  ```bash
  # 普通手动测试（不触发预热 job）
  gh workflow run test.yml --ref main -f ref=main
  gh workflow run test.yml --ref main -f ref=v0.1.0
  gh workflow run test.yml --ref main -f ref=feature/my-branch

  # 发版前在 main 预热 release 缓存（写入 refs/heads/main）
  gh workflow run test.yml --ref main -f ref=main -f warm_release_cache=true
  ```

- 若 `ref` 匹配 `v<major>.<minor>.<patch>` 的 tag，Ubuntu 任务用 `scripts/release-version.sh` 从 tag 派生版本号；其他分支或 commit 回退到 `desktop/Cargo.toml` 的包版本（当前 `0.1.0-internal.2`）。两种情况下都执行与发版一致的 `EGOMCP_VERSION` / `EGOMCP_EXPECT_*` 版本注入校验。
- 缓存归属 **workflow 运行的 ref**（即 `gh workflow run --ref <branch>` 或 Web 上的 `Use workflow from` 所选分支），不是 `ref` 输入。因此在分支上验证预热只会写入该分支 ref；只有 `--ref main` 才会写入 `refs/heads/main` 供后续 tag run 命中。

### 任务内容

| 任务 | runner | 内容 |
| --- | --- | --- |
| `test-ubuntu` | `ubuntu-24.04` | 命令与 `release.yml` 的 `test` 任务一致：`python3 scripts/test-release-workflow.py`（PyYAML 可用时）、`release-version.sh` 与 shell 脚本语法校验、`CGO_ENABLED=0 go test ./...`、构建 `bin/egomcp` 与 `bin/fakeego` 并核对 `egomcp --version`、以 `EGOMCP_VERSION` / `EGOMCP_EXPECT_*` 注入运行 `cargo test --manifest-path desktop/Cargo.toml --locked` 及桌面端 `--version` |
| `test-windows` | `windows-2025` | 覆盖 Windows 专属测试（如 `//go:build windows` 的 Go 测试与 `#[cfg(target_os = "windows")]` 的桌面端测试）：`CGO_ENABLED=0 go test ./...`、`CGO_ENABLED=0 go test ./testdata/fakeego`，构建 `bin/egomcp.exe` 与 `bin/fakeego.exe`（与 `release.yml` 的 Windows 产物命名一致，桌面端测试按 `.exe` 后缀查找），再执行 `cargo test --manifest-path desktop/Cargo.toml --locked` |
| `warm-macos`（仅 `warm_release_cache=true`） | `macos-15`（单 job 串行 `x86_64-apple-darwin` + `aarch64-apple-darwin`） | `setup-go`（`cache: false`）+ `rustup target add x86_64-apple-darwin aarch64-apple-darwin` + `Swatinem/rust-cache@v2.9.3`（与 `release.yml` `build-macos` 相同的 `workspaces: "desktop -> target"`、`key: macos-x86_64-apple-darwin-aarch64-apple-darwin-release`、`add-job-id-key: false`）→ 两个 target 分别计时执行 `cargo build --release --locked --manifest-path desktop/Cargo.toml --target "$target"`（设置与 `build-macos.sh` 一致的 `MACOSX_DEPLOYMENT_TARGET` 与 `EGOMCP_*` 环境变量）→ 再按架构运行 `scripts/package-internal.sh` 与 `scripts/verify-macos-package.sh` 做真实打包/校验演练（含 `lipo -archs`、`Info.plist`、`build-info.txt` 校验，foreign arch 静态校验与 `verify_runtime=static ... reason=rosetta_unavailable` 记录），并上传 `warm-macos-x86_64` / `warm-macos-arm64` artifact |
| `warm-windows`（仅 `warm_release_cache=true`） | `windows-2025` | `setup-go`（`cache: false`）+ `Swatinem/rust-cache@v2.9.3`（与 `release.yml` `build-windows` 相同的 `workspaces: "desktop -> target"`、`key: windows-x86_64-pc-windows-msvc-release`、`add-job-id-key: false`）→ 计时执行 `cargo build --release --locked --manifest-path desktop/Cargo.toml` → 再运行 `scripts/build-windows.ps1` 做真实打包/冒烟演练，核对版本与 PE machine（`0x8664`）并上传 `warm-windows-amd64` artifact（zip/VERIFICATION/SHA256SUMS/build-info/版本与 PE 证据） |

`test-ubuntu` / `test-windows` 的工具链与 `release.yml` 的 `test` 任务保持一致：`actions/setup-go@v5`（`go-version-file: go.mod`、`cache: true`）与 `dtolnay/rust-toolchain@stable`；`warm-macos` / `warm-windows` 使用 `actions/setup-go@v5`（`go-version-file: go.mod`、`cache: false`，供打包演练调用 `go build`）与 `dtolnay/rust-toolchain@stable`，不恢复/写入 Go 缓存。预热 job 不在 job 级设置 `RUST_*` / `CARGO_*` / `CC` / `CXX` / `CFLAGS` / `CMAKE` 变量（这些会被 rust-cache 计入 key），避免与 `release.yml` 构建 job 的 key 产生漂移。

`test-windows` 的 Go 测试、fakeego 测试、sidecar 构建与 Rust 测试步骤设置了 `continue-on-error: true`，前一步失败仍会继续执行后面的独立步骤，便于一次运行暴露全部 Windows 问题。由于 `continue-on-error` 会把步骤结论显示为成功，任务末尾的 `Check test results` 步骤（`if: always()`）会读取各步骤的 `outcome` 并写入汇总日志，只要任一步骤不是 `success` 就以退出码 1 结束，确保任务最终仍为失败状态；随后仍会上传失败日志。

### release 缓存预热（发版前步骤）

- 合并/推送到 `main` 后、推送 `vX.Y.Z` tag 前，在 `main` 上执行一次：

  ```bash
  gh workflow run test.yml --ref main -f ref=main -f warm_release_cache=true
  ```

  等待 `warm-macos` 与 `warm-windows` 两个 job 成功，即把三个 target 的 release 依赖缓存写入 `refs/heads/main`，后续 tag run 的 `build-macos` / `build-windows` 以相同 key 命中（`save-if: false` 只恢复不写回）。若 `Cargo.lock`、`Cargo.toml` 依赖或 Rust 工具链版本变化，key 会变化，需要重新预热；未预热时 tag run 仍可冷构建，只是耗时较长。
- 预热 job 的日志会显式输出 `rust_cache_hit`（首次写入为 `false`，再次运行为 `true`）与 `cargo_build_seconds`（`cargo build --release` 实际耗时），用于核对缓存写入/命中效果。打包演练阶段还会输出 `package_seconds`、`artifact_lipo_archs` / `artifact_pe_machine`、`verify_runtime=...` 与 `VERIFICATION` 内容，用于核对产物文件名、架构、版本元数据及 foreign arch 跳过记录。
- 选择手动按需预热而不是 `push` 到 `main` 自动预热：合并到 `main` 不会每次都多占 macOS/Windows runner 与重复尝试写入同一 key 的缓存；普通 Manual Tests 也不会启用 `warm-macos` / `warm-windows`。分支上预跑写入的缓存归属分支 ref，过期后可由 GitHub Cache API 清理。

### 查看结果与失败日志

- Actions → `Manual Tests` 中打开对应运行，可分别查看 `test-ubuntu` / `test-windows` / `warm-macos` / `warm-windows` 的状态与完整步骤日志。启用 `warm_release_cache` 的运行还会在 `Artifacts` 上传打包演练产物：`warm-macos-x86_64`、`warm-macos-arm64`（zip/dmg/`VERIFICATION-macos-<arch>.txt`/`build-info`/`sidecar-version`/`desktop-version`）与 `warm-windows-amd64`（zip/`VERIFICATION-windows-amd64.txt`/`SHA256SUMS-windows-amd64.txt`/`build-info-windows-amd64.txt`/版本与 PE machine 证据），可直接核对宿主机上的内部架构与版本元数据。
- 任一任务失败时，`test-ubuntu` / `test-windows` 会把全部步骤输出汇总到 `logs/ubuntu.log` 或 `logs/windows.log`，并以 artifact `test-logs-ubuntu` / `test-logs-windows` 上传（保留 14 天）。Windows 任务即使中途多个步骤失败也会先跑完剩余独立步骤，并在 `logs/windows.log` 的 `test result summary` 段列出各步骤 `outcome`。在运行页面底部 `Artifacts` 区域下载即可一次定位全部失败原因，无需重新运行。
- 本地校验两个 workflow 的结构（需要 PyYAML）：`python3 scripts/test-release-workflow.py`，同时校验 `release.yml` 与 `test.yml`。
