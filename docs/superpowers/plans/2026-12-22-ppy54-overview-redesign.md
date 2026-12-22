# PPY-54 概览页改版（双服务卡片 + 自动刷新 + FRP 指标）Implementation Plan

> **For agentic workers:** Execute task-by-task in this session (native execution). Steps use checkbox syntax.

**Goal:** 按已确认线框图和指标口径重做桌面端概览页：移除页头手动刷新/复制按钮，全页自动刷新，并排展示 Ego-Lite MCP 与内网穿透（frps）两张服务卡片，状态区与指标区之间的分割线在说明换行、FRP 未启用、数据过期时保持等高。

**Architecture:** 沿用 `AppModel` 事件/轮询后台刷新框架（1.5s 状态、约 6s 页面刷新、诊断每 60s）；新增概览区域的新鲜度时间戳/stale 标记，`model/overview.rs` 提供可单测的 FRP 卡片视图计算；`views/overview.rs` 以等宽 `items_stretch` 两列卡片 + `flex_1` 状态区 + 固定高度底部指标区实现分割线等高，窄窗（<1000px）上下堆叠。

**Tech Stack:** Rust GPUI desktop + Python offscreen acceptance + Go sidecar（无需改 Go）。

**Spec:** 议题 PPY-54 已确认线框图（评论 `01a2993d-301f-7c33-bfbd-8bc0bb2f9174`）与 Athena 派工评论 `01a29961-82fa-7d7c-96d6-76f82478115c`。

## Global Constraints
- 指标口径：在线 frpc=`frp.metrics.online_clients`；已注册代理=`metrics.registered_proxies`；当前连接=已注册代理 `conns` 之和；MCP 4 项沿用原口径。
- FRP 未启用/启动中/已停止/启动失败时隐藏连接数字（显示 `—`），保留分割线与指标区占位以对齐；只有新鲜快照确认为零才显示 0。
- 数据过期（`frp.stale` 或后台 `frp.get` 失败、MCP 状态轮询失败）：受影响卡片显示琥珀色「数据已过期 · 上次成功 HH:mm:ss」，旧值淡化，恢复后清除。
- 刷新不弹成功通知、不覆盖用户反馈、不重置滚动；移除 `hdr-copy-url`、`hdr-refresh`、`ov-refresh`，保留通知铃、地址旁复制图标、诊断、暂停/恢复/重启。
- 不展示「隧道已连通」结论，保留「尚未检测 MCP 入口是否可达」。

## Review Focus
- 两卡并排时任意一侧正文换行（压力夹具长风险说明/长 FRP 文案）不得让分割线错位。
- FRP 未启用与 stale 时指标区仍保留固定高度与占位，分割线与其他卡片等高；数值不显示过期连接数。
- 窄窗（720/800/900/999）堆叠时卡片、URL、风险说明与指标值不溢出窗口。
- 未启用 FRP 的卡片不显示旧连接数，提供设置入口；运行中空闲显示「代理已注册，当前空闲」。
- 首次未取到 FRP 数据时显示「未知／—」，不得把默认 0 误当实时零。

---

### Task 1: 模型层 — 概览新鲜度与 FRP 卡片视图

**Files:**
- Modify: `desktop/src/model/app.rs`（`OverviewState`、`apply_status_poll`、`apply_inner`、`apply_meta`、`overview_poll_requests`、`enter_workspace_requests`、`auto_refresh_key`/`health_key`）
- Modify: `desktop/src/model/overview.rs`（`FrpCardView`/`frp_card_view`/`mcp_browser_status`/stale 时间辅助 + 单测）

- [ ] 新增 `OverviewState` 字段：`doctor_checked_unix: Option<i64>`、`status_last_success_unix: Option<i64>`、`mcp_stale: bool`、`frp_last_success_unix: Option<i64>`、`frp_refresh_failed: bool`。
- [ ] `apply_status_poll`：Running+Ok 更新 `status_last_success_unix` 并清 `mcp_stale`；Running+Err 且已有 status 时置 `mcp_stale=true`；Stopped 清 `mcp_stale`。
- [ ] `apply_inner`：Doctor 成功写 `doctor_checked_unix`；所有 Frp* 成功写 `frp_last_success_unix` 并清 `frp_refresh_failed`；FrpGet/FrpRefresh 后台失败（非 stale_state）置 `frp_refresh_failed=true`。
- [ ] 概览进入/轮询：`enter_workspace_requests(Overview)` 返回 `overview_refresh_requests` + 背景 `frp.get`、`sessions.list`、`approvals.list`；`overview_poll_requests(Overview)` 在每次状态轮询后的每 4 次（约 6s）刷新这些信息 + 今日/昨日统计 + 最近活动，每 40 次（约 60s）附带背景 `doctor`。`auto_refresh_key` 补齐新请求类型合并；workspace 切换清空失败状态。
- [ ] `overview.rs`：`frp_card_view(model, offset)` 计算状态胶囊（未启用/启动中/运行中/已停止/启动失败/数据已过期/未知）、说明主副文案、动作类型（打开设置/查看详情）、三项指标 `Option`（fresh running 才为 Some；stale 保留旧值并 `dimmed=true`；未启用/停服为 None）、stale 时间（`snapshot_at` 解析优先，否则上次成功时间）。`browser_check_view(model, offset)` 计算「浏览器 · HH:mm 检测通过／需检查／未检测」。
- [ ] 单测：轮询/进入请求、stale 标志与恢复、FRP running 空闲/暂无客户端/未启用/停服/stale 视图数值、浏览器时间格式。
- [ ] `cargo test --manifest-path desktop/Cargo.toml model::` 通过。

### Task 2: 视图层 — 双服务卡片与页头清理

**Files:**
- Modify: `desktop/src/views/shell.rs`（Overview 页头 only：移除 `hdr-copy-url`/`hdr-refresh`/停止胶囊，不显示常规刷新文案/专用图标，保留铃铛）
- Modify: `desktop/src/views/overview.rs`（重写顶部英雄区与 4 卡片为双服务卡片 + 底部指标区；保留下方会话/最近活动/审批/接入端）

- [ ] 页头 Overview 分支不再渲染 `hdr-copy-url`/`hdr-refresh`/`ov-refresh`；保留 `notifications-bell`。移除 `app.rs` 中不再使用的 `refresh_overview`/`refresh_all`（或确认无引用后删除）。
- [ ] `overview.rs`：`narrow_cards = window_width < 1000.0`；两卡并排用 `.flex().flex_row().items_stretch().gap(15)`，堆叠用 `.flex().flex_col().gap(15)`；卡片 wrapper `flex_1 min_w(0)`，卡片 `flex_col`、状态区 `.p(16).flex_1().min_w(0)`、指标区固定高度 `h(76)` + `border_t_1` 且记录 `overview-service-mcp-divider`/`overview-service-frp-divider`、卡片 `overview-service-card-*`。
- [ ] MCP 卡片：标题+状态胶囊（运行中/已暂停/已停止/数据已过期/启动中）、`egomcp · v… · PID … · 活跃子进程 …`、图标按钮 `ov-doctor`/`ov-pause`/`ov-restart`（无 `ov-refresh`）、`overview-url`+`ov-copy-url`、浏览器诊断行与同一行右侧的按风险等级着色短标签（如「低风险｜本地回环」）；指标区 4 列保留控制 id `overview-metric-{sessions,approvals,calls,avg}` 及 `-value/-helper`。
- [ ] FRP 卡片：标题+状态胶囊、说明主副文案（运行空闲/暂无客户端/未启用/启动中/已停止/启动失败/数据过期）、动作链接 `overview-frp-settings-link`（打开内网穿透配置页）或 `overview-frp-details-link`（切到内网穿透）、指标区 3 列 `overview-frp-metric-{online,registered,connections}` + `-value`（`—` 占位、stale 淡化）。
- [ ] 下方主区域沿用现有布局与 id，窄窗 `window_width < 925` 堆叠保持。
- [ ] `cargo check --manifest-path desktop/Cargo.toml --all-targets` 通过。

### Task 3: 夹具、验收与文档

**Files:**
- Modify: `desktop/testdata/ui_fixture.json`、`desktop/testdata/ui_fixture_stress.json`（加入运行中 FRP 状态：1 在线客户端/2 已注册代理/conns=0，snapshot_at 固定）
- Modify: `desktop/src/model/fixture.rs`（种子状态时间戳）
- Modify: `scripts/ui-theme-acceptance.py`（更新 shell chrome/icon actions/responsive 断言；新增 `run_overview_service_cards` 覆盖并排等高、说明换行、FRP 未启用、数据过期、窄窗堆叠）
- Modify: `docs/desktop-management.md`（PPY-54 段落）

- [ ] 验收覆盖：1280/1100 并排时 `overview-service-mcp-divider.y0 == overview-service-frp-divider.y0`（±0.5），卡片等高；长文案/风险说明换行用例；FRP 未启用（`status=disabled`）指标显示 `—` 且分割线仍对齐；stale（`stale=true` + `snapshot_at`）保留旧值且分割线对齐、显示「数据已过期」；720/800/900/999 两卡上下堆叠且无越界；下方面板可见。
- [ ] 更新既有 `hdr-copy-url`/`hdr-refresh`/`ov-refresh` 断言为不存在，并验证自动刷新/无刷新按钮。
- [ ] `cargo build --manifest-path desktop/Cargo.toml --bin acceptance --features acceptance --offline` 并运行 `python3 scripts/ui-theme-acceptance.py --driver desktop/target/debug/acceptance --out build/ui-theme-acceptance` 通过（无 driver 环境限制时说明）。
- [ ] `cargo test --manifest-path desktop/Cargo.toml` 全通过；提交、推送并创建 PR，回帖汇报。