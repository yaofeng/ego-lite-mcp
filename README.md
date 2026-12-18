# EgoLite MCP

将本机 ego-lite 浏览器通过 Streamable HTTP MCP 提供给远程 Agent，并提供 macOS / Windows 的 GPUI 桌面管理端。

当前进度：**M0 基线 + S1 原型**（Task 0 脚手架、Task 1 的 S1：GPUI 窗口 + 托盘 + IPC + sidecar 生命周期）。M1 控制面、M2 桌面端、M3 打包按开发计划后续任务推进。

## 目录

```
cmd/egomcp/           Go sidecar（S1：NDJSON IPC + 子进程树管理；M1 扩展为完整控制面）
cmd/testpage/         本机回环测试页服务
internal/ipc/         GUI ↔ sidecar NDJSON 协议 v1
internal/ego/         ego-browser 进程适配器（S1 原型：ExecRunner + 进程树清理）
internal/buildinfo/   版本信息
testdata/fakeego/     可控 fake ego-browser（场景、输出通道、hang/孙进程）
testdata/testpage/    测试页（计数按钮、表单、iframe、page2、重定向、外链）
desktop/              Rust 桌面端（gpui 0.3.0 + gpui_platform 0.3.0 + tray-icon 0.28.0）
docs/                 决策记录与验证报告（docs/spikes/s1-gpui-ipc.md）
scripts/verify-s1.sh  S1 可复现验证脚本
```

## 快速验证

```bash
# Go 侧（Linux/macOS/Windows 交叉编译）
CGO_ENABLED=0 go test ./...

# Rust 侧（任意主机可跑 IPC/sidecar 单测；macOS 上同时构建 GUI）
cargo test --manifest-path desktop/Cargo.toml

# 一键 S1 验证（macOS 上额外验证 kill -9 GUI 后 sidecar 2s 内退出）
./scripts/verify-s1.sh
```

S1 真机托盘/窗口复测步骤与已知风险见 `docs/spikes/s1-gpui-ipc.md`；已确认的决策见 `docs/decisions.md`。