# Offscreen GPUI acceptance driver（主题改版版，复用 T25 驱动；macOS）

驱动源码已纳入仓库，直接基于干净检出构建，无需补丁：

- `desktop/src/acceptance.rs`：离屏驱动模块（由 T25 可移植附件
  `egomcp-offscreen-gpui-driver-555ebab/desktop-src/acceptance.rs` 适配主题改版，
  保留原 JSONL 命令协议并新增 `fixture` / `theme` / `simulate-appearance` /
  `nav` / `open-approval` / `focus` / `layout` / `respond` 命令、`state.theme`
  与 `state.scroll` 字段）。
- `desktop/src/bin/acceptance.rs`：`acceptance` 二进制入口。
- `desktop/Cargo.toml`：`[[bin]] acceptance`（`required-features = ["acceptance"]`）与
  `acceptance` feature（启用 `dep:image` 与 GPUI/`gpui_platform` 的 `test-support`）；
  普通 `cargo build` / `cargo test` 不启用该 feature，产品依赖不变。
- `scripts/client-smoke/g2lib.py`：T25 附件中去硬编码路径后的便携 `g2lib.py`
  （`claude_https_gpui.py` 默认使用 `scripts/client-smoke` 作为 `--gui-tools`）。

## 构建

```bash
export PATH="<cargo-home>/bin:$PATH"   # rustc/cargo 1.100.1
cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance --offline
# 产物：desktop/target/debug/acceptance
```

（如 cargo 缓存不完整，可去掉 `--offline` 或先用同版本网络环境构建一次。）

## 运行模式

- 夹具/截图模式（不启动真实 sidecar）：

  ```bash
  EGOMCP_DATA_DIR=/tmp/isolated-data TMPDIR=/tmp/isolated-tmp \
    desktop/target/debug/acceptance --fixture desktop/testdata/ui_fixture.json --screen overview \
    --width 1100 --height 720        # 或 --size 1100x720；默认 1280x800
  ```

  通过 stdin 发送 JSONL 命令：`theme light|dark|system`、`simulate-appearance light|dark`、
  `tick <ms>`、`shot <png>`、`state`、`layout`、`respond {"seq":N,"value":{...}}`、
  `fixture <path> [screen]`、`focus <field-key>`、
  `message {"type":"push_event",...}`、`quit`。

  `layout` 返回 `workspace-scroll` 的当前/最大偏移和控件绘制边界
  （`control_bounds`，逻辑像素）。验收脚本按边界的中心点击，不再估算坐标。
  `state.model_meta.requests` 保留最近请求（`kind` 为稳定变体名，另附 `kind_debug`、
  `method`、`origin`、`params`）；`respond` 仅在夹具模式可用，用于把确定性响应应用到
  指定 `seq`，验证点击后的模型结果（实际结果消息、列表/审计/审批状态）。静默成功
  （如 `SessionDetail`/`SessionAudit`）会清除此前失败横幅并恢复上一次显式成功反馈。
  `state.theme` 含 `appearance_observer_registered`、`appearance_notifications` 与
  `render_count`。`state.build_info` / `state.ui_version` 暴露桌面构建期注入的版本
  （`EGOMCP_VERSION`/`EGOMCP_COMMIT`/`EGOMCP_BUILD_TIME`，本地默认 Cargo 版本；
  tag 构建为 `0.1.0`），`ui_version` 即侧栏显示的版本；`scripts/ui-theme-acceptance.py`
  支持 `--expect-build-version` 校验。`simulate-appearance` 调用与 GPUI `observe_window_appearance` 订阅相同的
  观察者处理函数（`VisualTestAppContext` 不分发 AppKit 通知），随后 `notify` 重绘；
  模拟值独立于用户主题偏好。真实操作系统外观通知与原生标题栏行为仍需解锁的
  Intel Mac 单独复验。
  macOS 方案 A：`layout.control_bounds` 额外暴露 `drag-sidebar`/`drag-header` 拖拽热区、
  `nav-*` 侧栏导航与页头按钮边界；`state.drag_events` 记录 acceptance 模式下热区点击
  （`draghit x y [click_count]` 命令可模拟带 click_count 的按下，不触发真实 AppKit 拖拽/缩放）。
  会话详情进入时会将 `workspace-scroll` 重置到顶部，返回列表恢复进入前偏移
  并按当前滚动视口（含全局提示条）校正，使完整 `session-row` 卡片（约 118px，
  `control_bounds` 暴露 `session-row-<id>`；`session-select-<id>` 用于点击）完整可见
  且保留 6px 安全边距（普通构建同样生效）；`layout.scroll` 返回偏移及视口
  `left/top/bottom/width/height`，可验证两侧滚动与提示条导致的视口变化。详情加载只在
  页内显示 `已加载会话详情`，不写入全局 `last_action`。
- 客户端 smoke / 真实 sidecar 模式（原 T25 协议）：
  `state/click/move/scroll/type/key/pump/tick/shot/a11y/layout/message/hold/apply_held/sidecar/quit`。
  `scripts/client-smoke/claude_https_gpui.py` 继续用该模式驱动真实 sidebar/session/approval UI。
- 窗口尺寸：`--width N --height N` 或 `--size WxH`（默认 1280x800；离屏窗口逻辑尺寸，2x 截图为 2 倍像素，如 1100x720 → 2200x1440）。
- 压力夹具 `desktop/testdata/ui_fixture_stress.json`：长中文标题/长 URL/长 Key 名/长理由，用于 1280x800 与 1100x720 的溢出与按钮点击回归。

## 验收脚本

```bash
python3 scripts/ui-theme-acceptance.py \
  --driver desktop/target/debug/acceptance \
  --out build/ui-theme-acceptance
```

生成 6 屏 × 亮/暗 12 张 1280×800@2x（2560×1600）PNG、成对 `state` 对比、运行中切换/焦点/草稿/
倒计时回归、远程关闭会话与撤销 Key 的审批自动关框回归（两套配色）、偏好持久化与非法文件回退；
可选 `--egomcp`/`--ego-browser` 追加真实 sidecar 主题切换无额外 IPC 检查。
压力矩阵还覆盖两种尺寸 × 亮/暗主题下的活动历史滚轮滚动、会话详情进入（重置顶部）、
页签/正文滚动与操作、返回列表位置恢复与刷新，以及两种尺寸下的外观模拟观察者计数、
`render_count` 与截图像素重绘断言；所有点击按 `layout.control_bounds` 实际边界执行。
