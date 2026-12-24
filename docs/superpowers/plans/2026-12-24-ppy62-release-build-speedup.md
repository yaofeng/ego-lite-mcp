# PPY-62 Release Build 耗时优化 Implementation Plan

> **For agentic workers:** Execute task-by-task in this session (native execution). Steps use checkbox syntax.

**Goal:** 把 `Release Build` 的 macOS x86_64 14m01s 全量重编和 tag 级缓存污染问题解决掉：release 构建接入 Rust 依赖缓存并在 `main` 预热，macOS x86_64 改在 `macos-15`（arm64）上交叉编译。

**Architecture:** `release.yml` 的 `build-macos` / `build-windows` 用 `Swatinem/rust-cache@v2.9.3` 只恢复不写入（`save-if: false`，避免 tag ref 写入下次读不到的缓存）；`key` 按 `macos-x86_64-apple-darwin-aarch64-apple-darwin-release` / `windows-x86_64-pc-windows-msvc-release` 区分并关闭 `add-job-id-key`，保证 `main` 预热与 tag run 命中同一 key。`test.yml` 增加由 `workflow_dispatch` 输入 `warm_release_cache` 控制的 2 个预热 job（单 `macos-15` job 串行双架构、`windows-2025` job），除真实 `cargo build --release --locked` 外还运行真实打包/校验演练并上传 `warm-*` artifact；手动在 `main` 触发时写入 `refs/heads/main` 缓存。macOS 双架构改为单个 `macos-15` job 串行构建、校验并按架构暂存，保持 `release-macos-<arch>` artifact 名与内部文件名不变；`scripts/verify-macos-package.sh` 被 `release.yml` 与 `test.yml` 复用。

**Tech Stack:** GitHub Actions YAML、`Swatinem/rust-cache@v2.9.3`、Bash、PowerShell、Python 结构校验脚本。

**Spec:** PPY-62 描述 + Athena 派工评论 `01a2a694-187c-7a1a-afbc-7e63cc09357f`。

## Global Constraints
- `release.yml` 只能由 `push.tags: ['v[0-9]+.[0-9]+.[0-9]+']` 触发，不加 `workflow_dispatch` / `branches`。
- 产物形态与文件名不变：`dist/EgoLiteMCP.app`、zip+dmg、Windows zip、`release-macos-<arch>` / `release-windows-amd64` artifact、`build-info-*` / `VERIFICATION-*` / `*-version-*.txt`。
- `test.yml` 两个预热 job 的 cache key、`workspaces: "desktop -> target"` 必须与 `release.yml` 对应 job 完全一致；预热真实跑 `cargo build --release --locked`。
- `test` job 的 `setup-go` 保持 `cache: true` 不动；`release.yml` 的 `build-macos` / `build-windows` 改 `cache: false`。
- `scripts/build-macos.sh` 与 `scripts/build-windows.ps1` 的 `cargo build --release` 补 `--locked`。
- 不开 LTO / `codegen-units = 1`，不改 `Cargo.toml` 依赖与版本注入逻辑，不动 `v0.5.5` tag/Release。
- 只提目标为 `main` 的 PR，不合并、不改版本号/tag。

## Review Focus
- `macos-15` 上 x86_64 包若没有 Rosetta 2：Verify 必须走静态 Mach-O 架构 + `build-info.txt`/`Info.plist` 元数据校验，并在日志和 `VERIFICATION-macos-x86_64.txt` 写明跳过动态执行，`desktop-version`/`sidecar-version` 证据不得伪装成实际 `--version` 输出。
- 缓存 key 漂移：`add-job-id-key: false` 且两处 key 字面量一致，预热 job 的 job 级 env 不能出现 `RUST_*` / `CARGO_*` / `CC` / `CXX` / `CFLAGS` / `CMAKE`，否则 `main` 预热的缓存 tag run 无法命中。
- tag run 不得写缓存（`save-if: false`），否则每次发版在 tag ref 留下读取不到的缓存占用配额。
- 单 job 串行双架构时 `dist/EgoLiteMCP.app` 是固定路径：每个 arch 构建完成后必须立即校验并复制到 `release-out/macos-<arch>/`，否则两个产物都会是后一个 arch；artifact 名仍为 `release-macos-x86_64` / `release-macos-arm64`。
- `macos-15` runner 容量紧张，两个并行 job 容易被排队取消；单 job 只需一个 runner 槽位。
- `scripts/verify-macos-package.sh` 必须同时被 `release.yml` 与 `test.yml` 调用，避免两处校验逻辑漂移。
- `scripts/test-release-workflow.py` 必须覆盖单 job 双架构、交叉编译 target、共享 helper、rust-cache 配置、预热 job 演练与文档说明。

---

### Task 1: P0 Rust 缓存与 `--locked`（release.yml + build scripts）

**Files:**
- Modify: `.github/workflows/release.yml`
- Modify: `scripts/build-macos.sh`、`scripts/build-windows.ps1`

- [x] `release.yml` `build-macos` / `build-windows` 的 `actions/setup-go` 改 `cache: false`。
- [x] 在 `dtolnay/rust-toolchain@stable` 之后增加 `Swatinem/rust-cache@v2.9.3`：
  - `workspaces: "desktop -> target"`
  - macOS `key: macos-x86_64-apple-darwin-aarch64-apple-darwin-release`，Windows `key: windows-x86_64-pc-windows-msvc-release`
  - `add-job-id-key: false`、`save-if: false`
- [x] 两个 build 脚本 `cargo build --release` 加 `--locked`。
- [x] `bash -n` 校验通过。

### Task 2: P0 `test.yml` main 预热与文档

**Files:**
- Modify: `.github/workflows/test.yml`
- Modify: `docs/release-automation.md`

- [x] `workflow_dispatch` 增加布尔输入 `warm_release_cache`（默认 `false`）。
- [x] 增加 `warm-macos`（单 `macos-15` job 串行 `x86_64-apple-darwin` / `aarch64-apple-darwin`）与 `warm-windows`（`windows-2025`）job，`if: inputs.warm_release_cache == true`；checkout 使用 `inputs.ref || github.ref`，`rustup target add` + 相同 cache key 的 `rust-cache` + 计时 `cargo build --release --locked`，日志打印 `rust_cache_hit` 与 `cargo_build_seconds`；随后运行 `scripts/package-internal.sh` + `scripts/verify-macos-package.sh` / `scripts/build-windows.ps1` 做真实打包演练并上传 `warm-macos-x86_64`、`warm-macos-arm64`、`warm-windows-amd64` artifact。
- [x] `docs/release-automation.md` 第 3/4/5/6/7 节更新：单 job 交叉编译与 Rosetta 校验、缓存策略、`main` 预热步骤、演练 artifact 与配额说明。

### Task 3: P1 macOS x86_64 迁移到 `macos-15` 交叉编译

**Files:**
- Modify: `.github/workflows/release.yml`
- Create: `scripts/verify-macos-package.sh`
- Modify: `scripts/test-release-workflow.py`
- Modify: `docs/release-automation.md`

- [x] `build-macos` 改为单个 `macos-15` job 串行 `x86_64`（`x86_64-apple-darwin`）与 `arm64`（`aarch64-apple-darwin`），增加 `rustup target add x86_64-apple-darwin aarch64-apple-darwin`。
- [x] `scripts/verify-macos-package.sh` 封装版本元数据核对、host/package 架构判断：同架构或 `arch -x86_64 /usr/bin/true` 成功则动态执行 `--version`；否则静态校验 Mach-O 格式/架构与版本元数据，输出明确标记并追加 `verify_runtime=static ... reason=rosetta_unavailable` 到 `VERIFICATION`。
- [x] `scripts/test-release-workflow.py` 更新单 job 双架构、交叉编译 target、共享 helper、Rosetta 检测/静态分支、rust-cache 配置与预热 job 演练/文档检查。
- [x] 本地 `python3 scripts/test-release-workflow.py`（PyYAML）、`bash -n`、提取的 workflow bash 步骤、PowerShell 语法解析通过；`scripts/test-package-scripts.sh` 因本机无 Go 未执行（CI 验证）。
- [x] 用 fixture Mach-O 二进制验证 `scripts/verify-macos-package.sh` 动态与静态路径。

### Task 4: CI 实跑两次、PR 与交付说明

- [ ] 提交并推送分支，创建目标 `main` 的 PR（不合并）。
- [ ] `gh workflow run test.yml --ref <branch> -f ref=<branch> -f warm_release_cache=true` 实跑两次，记录运行链接、job 耗时、缓存写入/命中日志、`cargo build --release` 耗时。
- [ ] 下载两次运行的 artifact，核对 zip/dmg 文件名、`lipo -archs`、PE machine、`Info.plist`/`build-info.txt` 版本与 `VERIFICATION` 标记。
- [ ] 在 PPY-62 回复交付说明（PR、两次 run、与 `v0.5.5` 耗时对比、预热操作步骤）。
