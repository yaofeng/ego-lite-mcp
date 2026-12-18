# EgoLite MCP

将本机 ego-lite 浏览器通过 Streamable HTTP MCP 提供给远程 Agent，并提供 macOS / Windows 的 GPUI 桌面管理端。

当前进度：**M0 + S1 通过 G0；M1 Go 控制面通过 G1 验收（Task 2–15）**。M2 GPUI 桌面管理端（Task 16–17）已实现（单实例/托盘/重启、四个工作区接入真实 Go 服务、显式审批与审计/截图视图），等待 G2 验收；M3 打包与真机验收按计划后续推进。桌面端构建与界面验收清单见 `docs/desktop-management.md`。

M1 已包含：配置/网络校验、SQLite 存储、API Key 鉴权、22 工具权限策略、域名/CDP 白名单/文件规则、脱敏审计与保留期、ego 适配器与 doctor、双协议 Streamable HTTP `/mcp`（2026-07-28 stateless + 2025 旧版 stateful）、会话状态机与显式用户授权恢复、高级能力（page_evaluate / 9 项 CDP 白名单 / 文件上传下载）、本地 NDJSON IPC 与 sidecar 生命周期。详见 `docs/m1-implementation.md`。

## 目录

```
cmd/egomcp/           Go sidecar（MCP Streamable HTTP 服务 + NDJSON IPC）
cmd/testpage/         本机回环测试页服务
internal/             M1 Go 控制面（config/store/auth/policy/audit/ego/session/files/tools/mcpapi/ipc/app/buildinfo）
testdata/fakeego/     可控 fake ego-browser（场景、输出通道、hang/孙进程、延迟写入、节点复用）
testdata/testpage/    测试页（计数按钮、表单、文件上传/下载、iframe、page2、重定向、外链）
testdata/egoruntime/  脱敏真机 API 夹具（harness.js + sample.png，执行生成的适配脚本校验参数/返回值）
desktop/              Rust 桌面端（gpui 0.3.0 + gpui_platform 0.3.0 + tray-icon 0.28.0；管理模型/视图/单实例/重启）
docs/                 实现/验证报告与决策（docs/m1-implementation.md、docs/desktop-management.md、docs/spikes/s1-gpui-ipc.md、docs/decisions.md）
scripts/verify-s1.sh  S1 可复现验证脚本
scripts/e2e_m1.py     M1 端到端调用脚本（IPC + MCP 2026 stateless + 旧版 stateful）
```

## 快速验证

```bash
# Go 侧（Linux/macOS/Windows 交叉编译；执行生成脚本的 Node 回归夹具在
# node 不可运行时会显式 SKIP，可用 EGOMCP_NODE=/path/to/node 指定可运行 Node）
CGO_ENABLED=0 go test ./...

# Rust 侧（任意主机可跑 IPC/sidecar 单测；macOS 上同时构建 GUI）
cargo test --manifest-path desktop/Cargo.toml

# 一键 S1 验证（macOS 上额外验证 kill -9 GUI 后 sidecar 2s 内退出）
./scripts/verify-s1.sh

# M1 端到端（构建 bin/ 后运行；真机复测：--ego-browser "$(command -v ego-browser)"）
CGO_ENABLED=0 go build -trimpath -o bin/egomcp ./cmd/egomcp
CGO_ENABLED=0 go build -trimpath -o bin/testpage ./cmd/testpage
CGO_ENABLED=0 go build -trimpath -o bin/fakeego ./testdata/fakeego
python3 scripts/e2e_m1.py
# 真实 ego-browser（仅自建临时 Space/回环测试页，结束关闭 Space）：
python3 scripts/e2e_m1.py --ego-browser "$(command -v ego-browser)"
```

S1 真机托盘/窗口复测步骤与已知风险见 `docs/spikes/s1-gpui-ipc.md`；已确认的决策见 `docs/decisions.md`。