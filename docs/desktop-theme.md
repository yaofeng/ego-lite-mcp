# 桌面端亮暗主题实现说明

本轮桌面改版（方案 1 布局 + 亮暗双主题）基线：`main` `555ebab`（`desktop/` 产品源码自 `75b0a04` 未变）。只改 `desktop/`、测试夹具与验收脚本，不改 Go sidecar 的 IPC、鉴权、审计和审批语义。

## 1. 主题模型（Task 1/2）

- `desktop/src/theme.rs`
  - `ThemePreference::{System, Light, Dark}`（默认 `System`，序列化为 `system|light|dark`）。
  - `ThemeMode::{Light, Dark}`；`SystemAppearance` 镜像 GPUI `WindowAppearance`（`Vibrant*` 归一为亮/暗）。
  - `resolve(preference, appearance)`：`System` 跟随系统；强制 `Light`/`Dark` 忽略系统变化。
  - `ThemeState { preference, system_mode, theme }`：所有主题变更只修改这三个字段；**不进入 `AppModel`，不发 IPC、不重建 `AppView`/窗口**，因此页面、选中项、输入草稿、筛选项与审批对话框/倒计时天然保持不变。
  - `Theme`：§3 全部语义令牌（`bg/surface/surface_alt/sidebar/border/border_strong/text/text_muted/text_faint/accent/.../approval_*/dialog_*/avatar_*` 等）的 Light/Dark 两套值；视图只接收 `&Theme`，不直接写死颜色。
  - `contrast_ratio(fg, bg)`：WCAG 对比度；单测断言正文/状态/按钮/审批主按钮 ≥ 4.5:1。
  - 字体：macOS `PingFang SC` / `Menlo`，Windows `Microsoft YaHei UI` / `Consolas`（不打包字体文件）；关键数字使用 `tnum`。
- `desktop/src/ui_prefs.rs`
  - `UiPrefs { theme }` 持久化到 `desktop-ui.json`（`{"theme":"system|light|dark"}`）。
  - 默认路径：`EGOMCP_DATA_DIR/desktop-ui.json` → macOS `~/Library/Application Support/EgoLiteMCP/desktop-ui.json` → Windows `%LOCALAPPDATA%\EgoLiteMCP\desktop-ui.json` → 回退 `~/.config/EgoLiteMCP/desktop-ui.json`。
  - 原子保存（临时文件 + rename）；缺失/损坏/非法值回退 `System`；保存失败只写 stderr，不影响切换。
- `desktop/src/app.rs`
  - `AppView` 持有 `theme_state/appearance_sub/appearance_window/prefs_path`；`Render::render` 首帧读取 `window.appearance()`，按窗口 ID 注册一次 `ctx.observe_window_appearance`（托盘重开产生新窗口时重新注册，替换旧订阅）。
  - 外观回调：`apply_system_appearance` 只更新 `system_mode`/`theme` 并 `notify`。
  - 偏好切换：`set_theme_preference` 更新并保存偏好；macOS 调 `cx.set_window_appearance(Some(Light/Dark))` 同步原生标题栏，切回 `System` 调 `None` 并立即读取 `cx.window_appearance()` 重算；Windows 仅更新内容主题。
  - 窗口：默认 1280×800，最小 1100×720；保留系统原生标题栏（不做自绘标题栏）。

## 2. GPUI 0.3.0 外观通知源码结论（Task 0 核实）

| 项目 | 结论 | 源码依据 |
| --- | --- | --- |
| 公共 API | `Window::appearance()` 返回 `WindowAppearance::{Light,VibrantLight,Dark,VibrantDark}`；`Context::observe_window_appearance(window, cb)` 按实体/窗口注册观察者；`App::window_appearance()` 返回平台当前值；`App::set_window_appearance(Option<_>)` 仅 macOS 生效 | `gpui-0.3.0/src/window.rs`、`app/context.rs`、`app.rs` |
| 初始通知 | `open_window` 首帧后才 `defer` 触发 `appearance_changed`；首帧不能依赖观察者，必须直接读 `window.appearance()`（本实现 `ensure_appearance_observer` 在首帧读取） | `gpui-0.3.0/src/app.rs` |
| macOS | 内容视图 `viewDidChangeEffectiveAppearance` 监听 `NSWindow.effectiveAppearance`（Aqua/DarkAqua/Vibrant），系统外观或 `NSApplication.appearance` 变化都会触发；`set_window_appearance(Some)` 设置 `NSApplication.appearance` 并停止跟随系统，`None` 恢复跟随 | `gpui_platform_macos-0.3.0/src/window.rs`、`platform.rs` |
| Windows | 窗口过程处理 `WM_SETTINGCHANGE`（`lParam=="ImmersiveColorSet"`），按 `UISettings::GetColorValue(Foreground)` 重算亮暗并同步原生标题栏 `DWMWA_USE_IMMERSIVE_DARK_MODE`；`set_window_appearance` 为空操作 | `gpui_platform_windows-0.3.0/src/events.rs`、`util.rs`、`window.rs` |
| 平台限制 | Windows 强制非 System 偏好时原生标题栏仍随系统（GPUI 空操作）；无高对比度处理；`Vibrant*` 需归一 | 同上及 `gpui-0.3.0/src/platform.rs` |
| 自动化验证 | `TestWindow::simulate_appearance_change` 方法本身为 `pub`，但 `TestAppContext::test_window()` 在 0.3.0 为 `pub(crate)`（外部集成测试无法取得 `TestWindow`）；`open_window_sync` 还会延迟派发一次初始 `appearance_changed`，因此 `desktop/tests/appearance_observer.rs` 断言初始观察记录 = 首帧直接读取 + 1 次延迟初始通知（共 2 条且值一致，之后不重复），并验证主题映射；`ThemeState::apply_system_appearance` 单测覆盖所有外观变体。离屏驱动 `simulate-appearance` 调用与 GPUI `observe_window_appearance` 订阅相同的观察者处理函数 `on_window_appearance_observed`（`VisualTestAppContext` 不分发 AppKit 通知，且 `window.appearance_changed` 为 `pub(crate)`），并断言 `appearance_notifications` 递增、`render_count` 递增与截图像素/字节变化，覆盖模拟外观 → `ThemeState` → `notify` → 重绘完整路径；强制浅色/深色不随系统、切回跟随系统立即生效再随系统变化；真实 macOS 系统通知投递仍需真机复验 | `gpui-0.3.0/src/platform/test/window.rs`、`src/app/test_context.rs`、`src/app.rs`、`desktop/tests/appearance_observer.rs` |

## 3. 审批框事件处理（Athena 修正）

- 主题切换只改 `ThemeState` 并重绘：审批对话框保持打开，`approval_id`、理由、倒计时（绝对 `expires_at` 派生）不重置；草稿与当前焦点保持不变。
- **远程关闭会话或撤销 Key 导致审批取消**时：
  - `approvals.updated`（`status != awaiting_user_approval`，例如 `canceled`）立即自动关闭匹配的审批框，并更新缓存审批状态；不会发送 `approvals.decide`。
  - `session.updated`（`closed` / `revoked`）更新会话缓存记录（终态优先），清除列表/详情等待授权高亮与说明；`SessionsState::prune_dialog` 在会话列表/详情/审批列表刷新后同样自动关闭不可用审批框。
  - 两套配色（Light/Dark）下均通过单测与离屏验收覆盖；不会自动批准或拒绝任何审批。
- 仅用户显式点击“授权并继续”（`approval-approve`）或“拒绝恢复”（`approval-reject`）才发送一次 `approvals.decide`；过期后按钮替换为“关闭”（`approval-close-expired`），不可提交；X（`approval-cancel`）只关框不决定。

## 4. 页面与数据（Task 3–6）

- 壳层：208px 侧栏（品牌、本机工作区卡、四个导航项与待审批角标、ego-browser 连接卡、跟随系统/浅色/深色三态外观选择、版本）；右侧 66px 页头（面包屑/标题/页面操作）；全局横幅保留。
- 概览：98px 服务英雄卡（状态、版本/pid/活跃子进程、MCP 地址复制、网络模式说明、暂停/恢复/刷新/Doctor/重启）、4 指标卡（活跃会话、待审批、今日调用+成功率、平均耗时+昨日环比；无数据显示 `—`）、活动会话列表（最多展示非终态会话，空态提示）、最近活动（`audit.query limit=5`）、待审批卡（倒计时 + “查看会话”/“审核授权”）、接入端统计。`audit.stats` 今日/昨日按本地日界查询（Unix：`libc::localtime_r` 的 `tm_gmtoff`；Windows：`GetTimeZoneInformation`；无新增第三方日期库依赖）；每 4 次 1.5s 状态轮询（约 6s）刷新，事件触发后台刷新且不覆盖用户操作提示。
- API Key 与接入端 / 监听与权限：沿用原模型、校验、操作回调与全部 ElementId；仅改为方案 1 卡片布局与主题取色；缺数据时显示空态/占位。
- 活动历史：统计卡、筛选条、游标分页、记录详情与截图预览、会话/待审批段；标题行不显示常驻「实时」标签，首次取数显示「加载中…」，成功刷新后显示「最近更新 HH:MM:SS · 最近 500 条」，失败时保留更新时间与页内提示。
- 会话详情：独立子页面（返回保留选中会话、不请求）；标题+状态 pill、摘要条（已持续、调用次数=`audit.session.total`、Profile、脱敏说明；有待审批时显示琥珀倒计时摘要）、四个页签（活动时间线 / 工具调用 / 页面与快照 / 审计详情）及筛选计数、右栏会话信息（当前页面只显示 host+path 去 query）与页面预览（未加载截图时占位“仅临时预览 · 未持久化保存”）。
- 授权确认框：620px 居中全局模态（遮罩、顶部 5px 琥珀渐变、图标、标题、理由框、5 项详情、蓝底快照提示、倒计时、`拒绝恢复` / `授权并继续`；过期态仅“关闭”）；挂载在根节点最后一层，任何页面/主题切换下保持打开。

## 5. 验证与缺口

- Linux 宿主可运行：`cargo test --manifest-path desktop/Cargo.toml`（主题令牌/对比度/偏好持久化/概览指标/日界/会话行/审批卡/详情页签/审批详情/事件自动关框/草稿保留/夹具解析等）；`cargo check --target x86_64-apple-darwin`（类型检查；本机无 Metal/AppKit，使用既有 0 字节 `stitched_shaders.metal` 占位仅做类型检查，不提交）。
- 需要真机（Task 8 Intel Mac）：`desktop/tests/appearance_observer.rs`、离屏驱动 12 张亮暗截图与运行中切换验收脚本 `scripts/ui-theme-acceptance.py`、真实系统外观切换与原生标题栏、解锁桌面后的窗口/托盘交互；Windows 11 真机验证 `WM_SETTINGCHANGE` 与字体换行；Apple Silicon 同 Task 21。
- 已知取舍：原生标题栏替代效果图自绘标题栏；不显示个人姓名/owner；不显示运行时长（改显示 pid/活跃子进程）；概览不显示每会话调用数；不提供“打开浏览器 Space/帮助与诊断/设置”等无 IPC 支撑入口；不使用“暂不处理”文字（改为“查看会话”）；Windows 强制非 System 时原生标题栏仍随系统。


## 6. 布局溢出与复验修复（2ba638f 之后）

- **Keys 右侧详情卡**：标题改为可省略单行，操作按钮独立成行并 `flex_wrap` + `flex_none`，默认 1280×800 与 1100×720 下“禁用 Key / 轮换 secret / 撤销 Key / 保存权限”均完整可见可点；列表行 Key 名称/Profile 按可用宽度省略，状态徽标预留空间不收缩。
- **概览 Hero**：中间地址区 `flex_1 + min_w(0)`，MCP URL 与网络模式说明按可用宽度省略，复制按钮 `flex_none` 且始终复制完整地址；左侧状态区固定宽、右侧操作按钮 `flex_none`，1100×720 与长 URL 压力下 `刷新`/`Doctor`/`暂停服务` 全部可见可点。
- **会话详情标题**：标题栏左侧 `flex_1 + min_w(0)`、标题省略、状态徽标与刷新按钮 `flex_none`；摘要条标题与右栏信息值同样省略；长中文标题下状态徽标与刷新按钮不被挤出。
- **验收驱动与脚本**：`acceptance --width N --height N`（或 `--size WxH`）可直接指定窗口尺寸；`scripts/ui-theme-acceptance.py` 增加 1280×800 与 1100×720 的亮暗主题压力矩阵（`desktop/testdata/ui_fixture_stress.json`：长中文标题/长 URL/长 Key 名/长理由），并做按钮可见性与点击回归（概览暂停、Keys 撤销/保存、Settings 复制完整 URL、会话详情刷新与状态徽标、审批“授权并继续”）；修正真实 sidecar 阶段强制浅色断言；`gui_vision.py` 按钮色条合并阈值 4→8；`verify-real-ego.sh` 构建 Go 二进制注入 version/commit/build_time ldflags，`--expect-commit` 可直接复跑。


## 7. 会话详情滚动与验收脚本精确断言（157ce43 之后）

- **历史滚动 → 会话详情**：`workspace-scroll` 改为由 `ScrollHandle` 显式跟踪（普通构建同样启用）。进入会话详情时记录列表滚动偏移并将详情滚动重置到顶部，保证 84px 标题栏（返回/标题/刷新）位于固定 66px 页头下方可见；返回列表时恢复进入前的列表偏移并保持原行可见。详情正文可独立滚动到页签与操作行（取消在途调用/关闭会话/恢复会话）。1280×800、1100×720 × 亮/暗四组合均有滚轮进入详情、页签切换、正文滚动与操作、返回顶部刷新、返回列表位置恢复与列表再次滚动的回归。
- **外观模拟**：`simulate-appearance` 走窗口观察者处理函数并触发 `notify` 重绘；验收断言观察者已注册、初始通知计数、每次模拟通知 `+1`、`render_count` 递增、强制主题像素不变、切回 `system` 立即变暗/变亮且截图像素与字节变化。真实 macOS 系统通知投递、原生标题栏、真实滚轮硬件仍列为待测项。
- **请求与结果精确断言**：驱动 `state.model_meta.requests` 输出稳定变体名 `kind`（如 `KeyRevoke`、`SessionDetail`、`ApprovalDecide`，另附 `kind_debug` 诊断），验收逐项断言 `method`、`kind`、`origin`、完整 `params` 与 `respond` 后的实际模型结果（如 `last_result=已加载会话详情`/`已撤销 Key：…`/`已更新 Key：…`/`已取消会话 … 的在途调用（2 个）`/`已授权恢复（approval …）…`、`audit_rows`/`audit_total`、审批关闭与会话状态）。Keys 撤销与保存使用独立新驱动，互不影响布局与状态。


## 8. 详情提示去重与带提示条返回定位（T29 之后）

- **详情加载提示**：`sessions.get`（打开/刷新会话详情）成功只更新详情页内的蓝色内联结果 `已加载会话详情`（`sessions.last_result`），不再写入全局 `last_action`，因此不会出现绿色“执行结果：已加载会话详情”与蓝色“已加载会话详情”两条重复提示；也不会覆盖此前用户操作（如取消在途调用）的全局反馈。版本冲突/乱序的详情响应同样不产生全局提示条。
- **返回列表的会话行定位**：所有构建都会记录历史会话行（`session-select-*`）的实际绘制边界。进入详情时保存列表滚动偏移、原滚动视口位置/高度、列表最大偏移及目标行 id；返回列表时先恢复原偏移，再按当前滚动视口（包含此时存在的全局提示条造成的 41.5px 压缩）计算最小位移，使目标行完整位于视口内并保留上下 6px 安全边距；随后一帧用行实际绘制边界复核并在需要时再次校正。无提示条场景偏移保持精确不变；有提示条场景只向下微调（如 1280×800 实测 `-1280 → -1289`，行 `756..794`）。
- **回归**：`scripts/ui-theme-acceptance.py` 保留 1280×800/1100×720 × 亮/暗全部历史与外观断言，并在 1280×800 亮/暗新增 `history_clean.*` 场景：进入详情前无任何全局提示条，验证详情加载不新增全局提示条（滚动视口 top/height 不变）、返回无额外 IPC、偏移精确恢复且原行保留 6px 安全边距；原有 `history_navigation.*` 场景在正文取消操作产生全局提示条后返回，验证按当前布局最小校正偏移（期望偏移由行内容坐标与当前视口精确计算）且行安全边距满足。`layout.scroll` 新增视口 `left/top/bottom/width/height`。


## 9. 失败提示清理与完整会话卡片可见（T30 之后）

- **失败提示清理语义**：模型跟踪 `last_action_is_error` 与 `last_non_error_action`。`fail`/本地校验失败/重启失败将 `last_action` 标记为错误并保留最近一次显式成功反馈；静默成功路径（如 `SessionDetail`/`SessionAudit` 等 `message=None` 的 User 成功或过期/乱序的详情成功）调用 `clear_failure_feedback_after_success`：
  - 清除 `last_error`；
  - 若当前 `last_action` 是错误横幅，则恢复最近一次显式成功反馈（没有则清空），因此不会残留绿色“执行结果：操作失败：sidecar is not running”，也不会覆盖此前“已取消会话…”等显式操作反馈；
  - 过期/更早的响应仍受 `last_feedback_seq` 保护，不会清除更新的失败反馈。
  - 单测覆盖失败→成功、先成功→失败→成功、以及 `SessionAudit` 失败→成功；真实 sidecar 集成测试先注入一次失败的详情请求再执行真实成功请求，验证失败横幅被清除且此前显式反馈保留。
- **完整会话卡片可见**：历史会话行以完整 `session-row` 卡片（约 118px，含 URL 行与操作按钮）为跟踪/定位单位；`session_row_bounds` 在所有构建记录完整卡片边界，acceptance 构建同时暴露 `session-row-<id>` 控制边界（`session-select-<id>` 仍用于点击）。进入详情保存原偏移、卡片与视口信息；返回时按完整卡片与上下/左右 6px 安全边距计算最小校正，并在下一帧用实际卡片边界复核。无提示条场景偏移精确恢复；有提示条场景仅做必要下移（1280×800 fixture 完整卡片示例：`-1329 → -1359`，卡片底边 `794` 保留 6px）。
- **回归**：`history_navigation.*` 与 `history_clean.*` 均在 1280×800、1100×720 × 亮/暗下执行，滚动目标与返回断言改为完整卡片（新增 `card_visible_before_open`、`returned_card_visible`、`returned_card_visible_safe_margin`，保留原头部可见/安全边距断言）；`history_clean.*` 覆盖无全局提示条场景并扩展到两种尺寸；`detail_load_has_no_global_banner`、`refresh_does_not_overwrite_global_feedback`、`stress.*.refresh_has_no_global_banner` 均按新清理语义精确断言。


## 10. macOS 去标题栏（方案 A：侧栏一体式，macOS 专属）

- **窗口选项**（`desktop/src/app.rs` `show_window`）：仅 `target_os = "macos"` 启用 `TitlebarOptions { appears_transparent: true, traffic_light_position: Some(point(px(16.0), px(15.0))) }` 与 `WindowOptions.app_owns_titlebar_drag: true`；`window_min_size` 保持 1100×720。标准 12×12 AppKit 按钮下首灯中心约为 `(22, 21)` pt，左缘与侧栏品牌图标（x=16）对齐；灯距与点击区域由系统控制。Windows 保持原 `TitlebarOptions` 与 `app_owns_titlebar_drag: false`（原生标题栏），Go sidecar 不变。
- **布局（208px 侧栏 + 66px 页头延伸到窗顶）**：`desktop/src/views/shell.rs`
  - 侧栏：macOS 使用 34px 顶部保留行（替换原 18px 顶内边距，工作区卡片/导航下移 16px，卡片上沿约 y=95 与概览首卡 y≈94 对齐）；行内左侧留给原生信号灯，右侧为 `drag-sidebar` 热区（108×28，x≈84..192、y≈3..31），避开信号灯、窗口边缘与导航；品牌/导航/底部连接卡-主题切换-版本行在 1100×720 下不重叠不裁切；全屏时保留同样顶部占位，品牌/导航不随信号灯显隐跳动。
  - 页头：标题区 `flex_none`，右侧操作区 `flex_none`，中间为自适应 `drag-header` 热区（`flex_1 + min_w(16) + h44 + mx8`，随标题/按钮实际边界收缩，避开窗口边缘与按钮）；在会话详情中“返回/刷新”仍在正文内，不进入拖拽热区。
  - 拖拽/双击：`window_drag_mouse_down` 在 `click_count >= 2` 时调用 `Window::titlebar_double_click()`（遵循系统 AppleActionOnDoubleClick：填充/缩放还原/最小化/无操作），否则调用 `Window::start_window_move()`；Windows 不绑定这些热区。
- **验收覆盖**：`acceptance` 的 `layout.control_bounds` 暴露 `drag-sidebar`、`drag-header`、`nav-*` 与页头按钮 `notifications-bell/keys-refresh/keys-toggle-wizard/settings-refresh/settings-save/sessions-refresh`（概览页头自 PPY-54 起仅保留通知铃铛，不再有 `hdr-copy-url/hdr-refresh`，也不显示「自动更新中」等常规刷新文案或专用刷新图标）；活动历史额外暴露 `history-header-title/meta/row` 与 `audit.last_updated_label`，`theme.palette` 暴露 `bg` / `text_faint` / `success_soft` 供标题行对比度与无「实时」胶囊像素检查；`state.drag_events` 记录热区点击（acceptance 构建不触发真实 AppKit 拖拽/缩放）；`scripts/ui-theme-acceptance.py` 的 `shell_chrome.*` 在 1280×800/1100×720 × 亮/暗下断言热区边界与留白、不覆盖页头按钮/侧栏导航、点击导航/各工作区页头按钮生效（概览为铃铛开关消息中心）、拖拽热区命中（单击=move、双击=titlebar_double_click）且不产生额外 IPC；`history_title.*` 在 1280×800 × 亮/暗下验证标题行加载/成功/失败三态、对比度、失败提示位于标题上方并导出 `history-title-{loading,success,failure}-{light,dark}.png`。原有主题/草稿/焦点/倒计时/历史滚动/审批/外观断言保留。
- **仍需 Intel Mac 实机确认**：原生信号灯实际中心/间距与悬停/失焦外观（GPUI 不暴露按钮几何，`traffic_light_position` 可能需要 ±1–2px 微调）、`drag-sidebar`/`drag-header` 真实拖拽与双击系统偏好动作、全屏进入/退出及悬停显示信号灯时的占位与重贴、原生边缘缩放、强制亮暗下透明标题栏背景；离屏截图只含内容视图，不包含 AppKit 绘制的信号灯。
