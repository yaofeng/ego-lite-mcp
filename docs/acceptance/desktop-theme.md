# Task 8 验收记录：桌面端亮暗主题改版（方案 1）

- 状态：**代码与验收工具已就绪，待 Intel Mac 独立验收（Task 8）**。
- 基线：`555ebab`；本改版提交见交付评论（`feat(desktop): scheme-1 light/dark theme rework`）。
- 范围：`desktop/`、`desktop/testdata/ui_fixture.json`、`desktop/tests/appearance_observer.rs`、`scripts/ui-theme-acceptance.py`、`scripts/client-smoke/*`、文档；未改 Go sidecar。

## 1. 构建命令（干净检出）

```bash
export PATH="<cargo-home>/bin:$PATH"   # rustc/cargo 1.100.1；Go 1.26+ 如需跑 verify-real-ego
cargo test --manifest-path desktop/Cargo.toml --offline
cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance --offline
cargo build --manifest-path desktop/Cargo.toml --offline   # 可选：构建桌面端（macOS 原生）
```

- 本开发宿主（Linux）已验证：`cargo test` 全部通过（72 项，含主题令牌/对比度/偏好持久化/概览指标/日界/会话行/审批卡/详情页签/审批详情/事件自动关框/草稿保留/夹具解析/长 URL 复制与压力夹具）；`cargo check --target x86_64-apple-darwin --tests` 与 `--features acceptance --bin acceptance` 通过（仅类型检查，使用 0 字节 `stitched_shaders.metal` 占位；未提交）。
- 需 Intel Mac 执行：`cargo test --test appearance_observer`（初始通知计数已按 GPUI 延迟初始 `appearance_changed` 修正为 2 条且不重复）、离屏 acceptance 驱动构建与运行（`acceptance` 使用 macOS `VisualTestAppContext`，GPUI 0.3.0 仅在 macOS 提供；Linux/Windows 不支持该驱动；支持 `--width/--height/--size`）、`scripts/ui-theme-acceptance.py`（含压力矩阵）、更新后的 `scripts/client-smoke/claude_https_gpui.py`（32/32，`gui_vision.py` 行间距阈值 4→8）。

## 2. 离屏验收（Intel Mac，锁屏可用）

```bash
python3 scripts/ui-theme-acceptance.py \
  --driver desktop/target/debug/acceptance \
  --out build/ui-theme-acceptance
# 可选追加真实 sidecar（fakeego/真实 ego-browser 均可；仅切换主题，不创建会话/Key）：
python3 scripts/ui-theme-acceptance.py --driver desktop/target/debug/acceptance \
  --out build/ui-theme-acceptance --egomcp /path/to/EgoLiteMCP.app/Contents/Resources/egomcp \
  --ego-browser "$(command -v ego-browser)"
```

脚本断言并写入 `build/ui-theme-acceptance/results.json`：

- **12 张亮暗截图**：`overview|keys|settings|history|session-detail|approval-dialog` × `light|dark`，均为 2560×1600；成对 `state` 除 `theme` 外逐字段相等；审批倒计时同为 `01:38`；关键像素采样与 §3 令牌一致（侧栏/背景/卡片/遮罩/审批主色；深色无大块纯白遗留）。
- **压力矩阵（T26 溢出回归）**：1280×800 与 1100×720 × 5 屏（overview/keys/settings/session-detail/approval-dialog）× light/dark，共 20 张（2200×1440 或 2560×1600）；使用 `desktop/testdata/ui_fixture_stress.json`（长中文标题/长 URL/长 Key 名/长理由）；校验 `connection_url` 与 `detail_title` 在模型中保留完整值、侧栏/背景令牌与遮罩色、深色无大块纯白、亮暗成对 state 一致；并在有 `sips` 的 macOS 上做按钮可见性与点击回归：概览暂停按钮、Keys `撤销 Key` 与 `保存权限`（像素定位完整位于窗口内并点击后 `next_request_seq` 递增）、Settings `复制 URL`（点击后 `clipboard_notice` 含完整长 URL 且无 IPC）、会话详情状态徽标可见 + 刷新按钮可点（+2 IPC）、审批“授权并继续”按钮可见可点。
- **运行中切换**：System→Light→Dark→System 与 `simulate-appearance`；`next_request_seq` 不变（无额外 IPC）；页面、选中 Key/会话、Keys 向导草稿与 ack、Settings 未保存端口/保留期、History 筛选、详情页签、审批对话框与剩余秒数、`focused_field` 全部保持；强制的 Dark 忽略系统变亮，切回 System 立即跟随。
- **输入焦点与草稿**：Settings 聚焦端口输入并键入后切换亮暗，端口文本与焦点保留且仍可继续输入。
- **倒计时**：`tick 10000` 后剩余 88s；切换主题不重置；继续到期后 `expired=true`、`can_submit=false`；不产生 `approvals.decide`。
- **远程取消审批（亮/暗各一套）**：注入 `approval.updated(canceled)` 后审批框立即自动关闭、待审批清空；随后 `session.updated(closed)` / `session.updated(revoked)` 清除等待授权高亮与说明；`keys.updated(revoke)` 场景同样通过；全程无 `approvals.decide` 请求。
- **偏好持久化**：`theme dark` 写入隔离 `EGOMCP_DATA_DIR/desktop-ui.json`，重启驱动后恢复为 dark；非法 JSON 回退 `system`。

## 3. 客户端链路回归

```bash
python3 scripts/client-smoke/claude_https_gpui.py \
  --app <75b0a04 Intel 包解包目录>/EgoLiteMCP.app \
  --ego-browser "$(command -v ego-browser)" \
  --claude-bin "$(command -v claude)" \
  --harness-bin desktop/target/debug/acceptance \
  --gui-tools scripts/client-smoke \
  --expect-version 0.1.0-internal.2 --expect-commit 75b0a04 \
  --out <isolated-out> --base-dir <isolated-base>
```

- 审批框已改为 620px 居中模态，主按钮为 `approval_primary`（浅色 `#b45309` / 深色 `#d88a2d`，文字“授权并继续”）；脚本按模式选择两色并在模态右下区域匹配点击；`gui_vision.py` 改为按 1280×800@2x → 640×400 缩放（每缩放像素=2 逻辑点）。
- 预期 32/32 通过：pending 可见且未自动批准 → 打开显式确认框（`can_submit=true`）→ 点击“授权并继续” → `approved/active/fresh_read_required=true` → 审计 `session.resumed` → 第二次调用先重新 snapshot 再 click/extract/close。
- Codex app-server 33/33（不经 GUI）不受影响；`go test ./...` 本轮未改 Go 亦应保持通过。

## 4. 人工核对项（解锁桌面会话时）

- [ ] 真实窗口启动/托盘：关闭窗口驻留托盘、托盘显示窗口、托盘退出无残留（沿用 `docs/desktop-management.md` G2 清单）。
- [ ] macOS 系统外观切换（系统设置/AppleScript）实时更新已打开页面，无重启/白闪；强制浅色/深色时原生标题栏随内容主题（`set_window_appearance`），切回跟随系统恢复。
- [ ] 托盘关闭再重开后系统外观切换仍生效且只更新一次（观察者重建）。
- [ ] 真实鼠标交互核对侧栏/概览/Key/Settings/历史/会话详情/授权框在 1280×800 与 1100×720 下无裁切/溢出/中文缺字；长 URL 省略且复制按钮可见。
- [ ] 人工点“拒绝恢复”/X/过期“关闭”均不产生 `approvals.decide`；过期后按钮禁用/仅“关闭”。
- [ ] 与定稿图第 1/4 张对照亮/暗效果，确认可读性与配色（允许 §3 可读性加深的少量色值）。

## 5. 已知差异与缺口

- 原生标题栏替代效果图自绘标题栏；侧栏不显示个人姓名/owner，底部为 ego-browser 连接卡+三态外观选择+版本。
- 不显示运行时长（以版本/pid/活跃子进程代替）、概览不显示每会话调用数、无“打开浏览器 Space/帮助与诊断/设置”入口、无“暂不处理”文案（改为“查看会话”）。
- Windows 11：`set_window_appearance` 为空操作，强制非 System 偏好时原生标题栏仍随系统（默认 System 跟随系统不受影响）；`WM_SETTINGCHANGE` 系统切换、Microsoft YaHei UI 字体换行与托盘需 Windows 11 真机验证。
- Apple Silicon：同 Task 21 缺口，需 arm64 真机运行上述验收。
- GPUI 0.3.0 外部集成测试无法取得 `TestWindow` 触发 `simulate_appearance_change`（`test_window()` 为 `pub(crate)`）；`VisualTestAppContext` 下 `set_window_appearance(Some(...))` 也不会分发 `observe_window_appearance` 回调。离屏驱动 `simulate-appearance` 因此调用与观察者回调相同的处理函数 `on_window_appearance_observed`，并触发 `notify` → 重绘；验收断言观察者已注册、`appearance_notifications` 每次 `+1`、`render_count` 递增、强制主题不随系统、切回 `system` 立即跟随模拟深/浅色且截图像素/字节变化。**真实 macOS 系统外观通知投递、原生标题栏和托盘生命周期仍列为未覆盖项，需解锁桌面真机复验。**
- 会话详情滚动（T28）：进入详情重置 `workspace-scroll` 到顶部，返回列表恢复进入前偏移；验收覆盖 1280×800/1100×720 × 亮/暗的“活动历史滚动 → 会话行 → 详情顶部 → 页签/正文滚动与操作 → 返回顶部刷新 → 返回列表位置恢复与再次滚动”，并逐项断言实际请求（方法/类型/来源/参数）与应用后的模型结果。


## 7. 详情返回防裁切与提示去重回归（T29 之后）

- 进入详情前无全局提示条的场景（1280×800 亮/暗）：打开详情只显示页内蓝色 `已加载会话详情`，不产生全局绿色“执行结果”提示条，`layout.scroll.top/height` 与进入前一致；返回列表无额外 IPC、偏移精确恢复、原会话行完整可见且保留 6px 安全边距。
- 存在全局提示条（正文取消操作产生）的场景：返回时按当前视口（含提示条压缩）计算最小位移并复核绘制边界，1280×800 偏移由 `-1280` 微调至约 `-1289`，行底边不超过 `H-6`；1100×720 及原有脚本全部断言保留，期望偏移按行内容坐标与当前视口精确断言。
- 真实 macOS 系统外观通知、原生标题栏、硬件滚轮仍为待测项。


## 8. 失败提示清理与完整卡片回归（T30 之后）

- fixture 占位 sidecar 先失败、`respond` 后成功的路径已在模型层修复：静默成功清除旧失败 `last_action` 并恢复此前显式成功反馈，不再出现绿色“执行结果：操作失败：sidecar is not running”提示条或压缩视口；真实 sidecar 先失败后成功同理。
- 返回列表断言覆盖完整 `session-row` 卡片（约 118px，`session-row-<id>`）而非仅 38px 头部：1280×800、1100×720 × 亮/暗 × 有/无提示条均断言完整卡片位于滚动视口内且满足 6px 安全边距；无提示条场景偏移精确恢复，有提示条场景按完整卡片计算最小校正；无额外 IPC。


## 9. macOS 去标题栏（方案 A）验收补充

- 新截图基线（macOS）：侧栏顶部增加 34px 信号灯/拖拽保留行，品牌/工作区卡片/导航相对旧基线整体下移 16px（工作区卡片上沿约 y=95，与内容首卡 y≈94 对齐），底部连接卡/主题切换/版本行保持贴底；66px 页头延伸到窗口 y=0（内容区不再被原生标题栏下推）。离屏截图仍为 1280×800 内容视图，不包含 AppKit 原生信号灯/窗口装饰。
- `shell_chrome.{1280x800,1100x720}.{light,dark}.*` 新增覆盖：`drag-sidebar`（x≥76、≤200、y 3..31、宽≥80）、`drag-header`（位于标题与页头按钮之间、距按钮≥8px、y 11..55）、拖拽热区与侧栏导航/页头按钮无重叠、点击 `nav-*` 切换工作区、点击 `notifications-bell`（概览页头）与 `keys-toggle-wizard`/`keys-refresh`/`settings-refresh`/`settings-save`/`sessions-refresh` 均生效且不产生 `drag_events`（PPY-54 移除了概览页头 `hdr-copy-url`/`hdr-refresh`，验收断言二者不存在）、`draghit` 命中两个热区分别记录 `start_window_move`/`titlebar_double_click` 且无额外 IPC。
- 既有主题像素/成对状态/草稿焦点倒计时/审批自动关框/历史滚动返回/外观观察者回归保留；Windows 原生标题栏与验收不受影响。
- 需 Intel Mac 实机复验：信号灯实际灯位与品牌留白（必要时微调 `traffic_light_position`）、拖拽与双击缩放/填充/最小化、全屏过渡与全屏悬停信号灯占位、原生边缘缩放、1100×720 真实窗口目视、强制亮暗透明标题栏与信号灯重绘。
