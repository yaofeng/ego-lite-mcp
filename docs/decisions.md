# Decisions and ledger rulings

## Approved scope (Athena, 2026-12-18, comment `01a288bb`)

M0 启动，按开发计划执行，并确认以下裁决：

- **鉴权与工具错误分层**：Key 级拒绝用 HTTP 401/403；工具级策略拒绝保持 MCP `tools/call` 结果 `isError: true` + `structuredContent.error_code`（HTTP 200），不破坏传输层。
- **CDP 白名单**：在计划 R-ADV-3 的 10 个方法基础上**移除 `Network.getCookies`**，其余 9 个方法保留：`Browser.getVersion`、`Page.getLayoutMetrics`、`Page.getNavigationHistory`、`DOM.getDocument`、`DOM.describeNode`、`DOM.getBoxModel`、`CSS.getComputedStyleForNode`、`Performance.getMetrics`、`Runtime.getHeapUsage`。Task 6/13 的白名单、测试表和文档不得再包含 `Network.getCookies` 及其 cookie 脱敏分支（`cookie_values_redacted` 字段保留为恒 `false` 或按实现需要省略，不得放宽白名单）。
- **协议兼容**：以官方 SDK（`github.com/modelcontextprotocol/go-sdk v1.9.1`）和 Codex / Claude Code 客户端实测为准；Task 9/20 记录协商结果，不额外自造版本。

## PPY-49 内网穿透实现裁决（软件开发智能体, 2026-12-21）

- **内嵌方式**：直接以 Go 库内嵌官方 `github.com/fatedier/frp v0.72.1`（`frpserver.NewService`），不引入外部 frps 二进制；frps 日志初始化到数据目录 `logs/frps.log` 并脱敏；admin API 仅绑定回环临时端口，由 `internal/frp.Manager` 拉取快照并缓存客户端/代理记录。
- **配置模型**：持久化 `{draft, applied}` 两份 `Config`；草稿仅影响下一次应用，已生效配置驱动运行中的 frps 与 `frp_access_info`。`external_addresses[]` 为人工配置的多条 frpc 对外接入地址（host/port/label/enabled），与 `listen_host`/`listen_port`（frps 本机接入监听，必须为明确本机 IP）分开校验；`frpc` 生成配置恒启用 `transport.tls.enable=true`，frps 默认 `tls_force=true`。
- **凭据隔离**：frps 接入 Token 使用独立前缀 `egofrp_`，与 MCP API Key（`egomcp_`）分离；`GenerateToken` 仅响应返回一次明文并写入草稿；桌面 IPC 状态/事件仅暴露 `token_configured`/`token_masked`。`frp_access_info` 核心 `read` 工具基于已生效配置返回全部启用接入地址、监听/端口范围/TLS/认证方式与每个地址的 `frpc.configs[]`；仅当 Key 具备 `frp_credentials` 高级能力时返回明文 `auth.token`/`auth_token` 与完整 `config_toml`，否则为 `null` 与 `<restricted>`；每次调用重新读取权限，撤销立即生效。
- **脱敏**：`audit` 的参数/错误/结果摘要统一清洗 `egomcp_`/`egofrp_` 模式；`frp_access_info` 结果摘要仅保留安全标量白名单；`frp.updated` 事件与日志不携带 Token。

## M0 / S1 rulings (软件开发智能体, 2026-12-18)

1. **仓库状态**：GitHub 仓库 `yaofeng/ego-lite-mcp` 存在但为空（`gh repo view` 返回 `isEmpty: true`，`git ls-remote` 无任何引用）。`multica repo checkout` 因 bare 缓存无可用引用失败（`cannot resolve default branch ... no usable refs`）。处理：在工作目录内以独立目录 `ego-lite-mcp/` 初始化仓库并按计划提交，推送 `main`，同时在验收评论附源码包。若后续需要改为主干分支保护流程，可从当前 `main` 切分支。
2. **Go 版本**：计划写 Go 1.25，但 2026-12 当前依赖（`golang.org/x/net v0.65.0`、`golang.org/x/sys v0.51.0`、`modernc.org/sqlite v1.64.0`）的 `go.mod` 均要求 `go 1.26.0`，而本机工具链为 `go1.26.0`。`go.mod` 采用 `go 1.26.0`；`github.com/modelcontextprotocol/go-sdk v1.9.1` 自身要求 `go 1.25.0`，已确认可解析。代价：构建机需 Go ≥ 1.26。
3. **GPUI 与托盘 crate**：锁定 `gpui = "=0.3.0"`、`gpui_platform = "=0.3.0"`、`tray-icon = "=0.28.0"`（其菜单依赖 `muda 0.22.3`），写入 `desktop/Cargo.lock`。未采用 `gpui-tray 0.3.0`：它依赖 `gpui ^0.2.2`，而 `gpui 0.2.2` 会拉入 `gpui_media`（build.rs 需 macOS SDK + bindgen），既与 0.3.0 不兼容也无法在当前 Linux 环境构建。代价：托盘菜单事件需通过 `MenuEvent::set_event_handler` + `async-channel` 自行桥接到 GPUI 主线程，已在 S1 原型实现并需 Intel Mac 真机确认。
4. **macOS 着色器特性**：`gpui_platform` 启用 `runtime_shaders`，避免构建期依赖 Xcode 的 `xcrun metal`/`metallib`。代价：启动时用 Metal 运行时编译着色器；若真机运行失败，回退为关闭该特性并安装完整 Xcode 命令行工具，或在 S1 报告中上报 Athena。
5. **关窗驻留托盘的语义**：采用 `QuitMode::Explicit`，关闭窗口即销毁窗口对象但进程与 sidecar 继续运行；托盘“显示窗口”重新创建窗口并恢复状态显示。未使用平台级 hide（GPUI 公开 API 仅提供整应用 hide，且在无窗口时切换 activation policy 受限）。代价：窗口尺寸/滚动位置等瞬时 UI 状态不保留（S1 状态都来自 IPC，可重新查询）。
6. **S1 诊断接口**：`system.probe_child` / `system.cancel_children` / `system.echo` 与 `cmd/egomcp` 里的最小脚本渲染仅为 M0/S1 原型，用于真机复测进程树清理与生命周期；Task 8 会用正式的 `RenderScript`/`ParseResult`/`Doctor` 替换，`internal/ego` 的 `Runner`/`RunOptions`/`RunResult` 保持与 §5 契约兼容并做了 S1 所需扩展（`PID`、`Stderr`、`TimedOut`、`Canceled`、`Label`、`Env`）。

## 后续验收要求（Athena，2026-12-18 追加）

Athena 要求在当前 M0 测试夹具中加入两类场景，并据此约束 Task 13/14 的验收：

- **夹具场景**（已加入 `testdata/fakeego`，语义见 `testdata/fakeego/README.md`）：
  - `delayed_write`：CLI 退出后由独立 session/进程组的 writer 延迟写入（可配合 `FAKEEGO_EXIT_CODE` 模拟 CLI 失败），且 writer 能存活于 runner 的进程组清理之外。
  - `node_reuse`：跨 CLI 调用复用 node_id（每次调用从 1 重新分配），要求同调用内按需启用 `DOM`/`CSS`/`Performance`、按 selector 重新解析节点；旧编号返回 `stale_node_id`，与 selector 不一致返回 `node_id_mismatch`。
- **下载（Task 14）**：先写入每请求独立的暂存目录；只有 CLI 成功**且** Key/会话授权仍然有效时才原子交付到 `download_root`；取消后即使迟到写入发生也不得交付；底层结果未知时在审计中如实记录（如 `interrupted_unknown`）并安排清理（失败/取消/超时清理暂存目录与半成品，迟到写入由清理/授权检查兜底拦截）。
- **节点查询（Task 13）**：对外保持九项白名单（`Network.getCookies` 已移除），节点类查询改用选择器；在同一次 CLI 调用内按需启用 `DOM`/`CSS`/`Performance`，用当前调用重新解析节点后再查询，禁止跨调用缓存 node_id。

## S2 实测后确认的适配规则（Athena `01a288c8` + 测试智能体 S2 报告 `01a288a9`/`01a288d3`）

- **CDP 路由**：适配层统一走 `page.cdp()`（`Browser.getVersion` 在 `task.cdp()` 不可用）；不开放 `Target.*`；官方运行时**不执行白名单**（`page.cdp("Runtime.evaluate")` 可直接成功），服务端必须严格拦截。对外保留九项白名单；`CSS.enable` / `Performance.enable` 仅在服务端适配层内部按需启用（不暴露给 Agent）：`CSS.enable` 前必须先 `DOM.enable`（实测全新 CLI 直接 `CSS.enable` 报 `DOM agent needs to be enabled first`），`Performance.enable` 可独立启用；启用状态不跨 CLI 调用保留，每次调用按需启用。
- **节点 ID**：前端 `nodeId` 不能跨 CLI 调用复用，旧 ID 在未重新 `DOM.getDocument` 时调用 `DOM.describeNode`/`DOM.getBoxModel` 报 `Could not find node with given id`；重新取文档后编号按会话内遍历重新分配，数值可能指向不同节点。适配层每次调用内重新解析节点（白名单无 `DOM.querySelector`，用 `DOM.getDocument` depth≤10 遍历或按实现需要重新解析），不跨调用缓存 `nodeId`；`backendNodeId` 同为保守策略（仅同文档且 CSS 查询不接受）。
- **上传**：运行时对不存在文件/目录不报错（缺失变 0 字节、目录按文件处理）、相对路径抛 TypeError，因此服务端必须先做路径边界、普通文件、大小校验并复制到每请求独立暂存目录，再把暂存路径交给运行时，调用后清理。
- **导航等待**：先 `click` 再 `waitForURL` 并核对 URL（并发 `waitForURL` + `click` 存在超时竞态）。
- **下载与取消**：`download.cancel()` 不可用；杀 CLI 不会中止浏览器侧传输，迟到写入会在 CLI 退出后继续发生（S2 实测 SIGKILL 后约 5.9s 才完成 `saveAs`）。处理规则：文件先写入每请求独立暂存目录；仅当 CLI 成功**且**请求未被取消/Key 仍获授权时才原子交付到 `download_root`；取消后迟到写入不得交付；审计分别记录“请求取消”与“底层传输结果”（completed / canceled / failed / unknown），底层结果未知时如实记录并安排清理。清理安全时机：等待传输进入终态、临时 `.crdownload` 与 waiter 自动消失/心跳停止后再删除暂存文件；不在传输中手动删除 `waiters/<helper-pid>`。
## S1 复测修复裁决（2026-12-18，对应报告 `01a2890f`）

- **窗口状态归属**：`AppView` 只持有 `SharedViewModel` 句柄；共享 model 与持久 `AppView` 实体在 `start()` 创建一次，`show_window()` 挂载该持久实体（不新建视图）。所有窗口共享同一份实时状态；事件/状态接线由 `WindowLifecycle::wire_once()` 锁定为整个进程生命周期一次，反复开关窗口不会新增订阅。代价：窗口关闭期间 model 仍持续更新（符合托盘驻留预期）。
- **Runner 超时语义**：`RunOptions.Timeout` 计时从子进程 launch（`startProcessTree`）成功后开始，不包含进程启动前开销；调用方 `context` 截止/取消语义不变。测试用 `FAKEEGO_READY_FILE` 与自定义 `readyDeadlineContext` 把冷启动等待与被测超时/取消计时分开，保留退出时限（stdin EOF/shutdown 2s、清理 1s/5s）。
- **测试夹具**：`fakeego` 新增 `FAKEEGO_READY_FILE`、`FAKEEGO_STARTUP_DELAY_MS`（仅测试用）；`scripts/verify-s1.sh` 显式运行 `go test ./testdata/fakeego`（`./...` 不遍历 `testdata`）。

## M1 实施裁决与测试修复（2026-12-18）

- **测试修复先行**：`TestFakeEgoDelayedWriteAfterExit` 在目标文件与 writer 日志之间改为各自有界等待（`waitFileContent` + `waitDelayedWriteLog`），消除目标先出现、日志尚未写完的竞态；随后 5 轮并行主包 + `./testdata/fakeego` 全绿。
- **鉴权/工具错误分层落地**：Key 级（缺失/非法 Key 401、禁用/撤销/暂停 403）由 HTTP 中间件返回；工具级策略拒绝（`advanced_disabled`/`permission_denied`/`domain_not_allowed`/`session_handed_off` 等）以 MCP `tools/call` 结果 `isError:true` + `structuredContent.error_code`（HTTP 200）返回，且审计 `decision=deny`、`result_status=denied`。
- **协议兼容**：`MCP-Protocol-Version: 2026-07-28` 走 stateless（无 session 头、GET/DELETE 405、`initialize` 400、要求 `Mcp-Method`/`Mcp-Name` 标准头与 `_meta.protocolVersion`+`clientCapabilities`）；三种 2025 版本走 stateful（initialize + `Mcp-Session-Id` + DELETE、空闲 30 分钟过期）；未带版本头的非 initialize 请求 400 `missing_protocol_version`；版本头与协商不一致 400；仅支持 4 个版本（不支持 2024-11-05 HTTP+SSE）。`tools/list` 响应在中间件按 Key 当前权限过滤（JSON 与 SSE 两种编码），`tools/call` 对隐藏工具仍由 handler 返回结构化 `advanced_disabled`/`permission_denied`。
- **批量与排队权限**：`batch_steps` 每一步执行前重新读取 Key 权限并检查状态/域名；撤销 scope 或 advanced 后下一步立即拒绝、后续记 skipped；等待会话锁的调用获得锁后重新鉴权，撤销/禁用同时取消排队与在途调用（`CancelKey`/`CancelAll`/`CancelSession`）。
- **S2 规则**：`cdp_command` 对外 9 方法（`Network.getCookies` 移除），节点查询参数改为 `selector`，同一次调用内按需启用 DOM/CSS/Performance 并按 selector 重新解析；上传先服务端校验并暂存；下载先入每请求暂存目录，成功且仍获授权才原子交付，取消/迟到写入不交付并清理，审计字段区分 `request_canceled` 与 `underlying_transfer`。
- **交付后补强（Athena 追加）**：
  - `profiles.list` 改为实时读取运行时 Profile（`profiles()`，不缓存）；`keys.create/update` 与 `Manager.Create` 均在动作前核实绑定 Profile，失效时返回 `profile_not_found` 且不创建会话/Space；运行时不可用返回 `upstream_unavailable`，不再从 Key 推导。
  - 文件根目录/大小上限由 `Settings` provider 每次调用实时读取，截图策略由 `ScreenshotStore.SetMode` 在 `settings.update` 成功后切换（离开 `session_cache` 清理内存缓存）：保存后下一次调用生效，无需重启。
  - `file_download` 在原子交付前再次复核上下文与最新权限；`file_upload` 根目录解析顺序调整为先检查根目录可用性（目录被删 → `file_root_unavailable`）、包含关系，再检查大小。
  - `settings.update` 改为“绑定→持久化→切换监听”顺序，任一失败全部回滚（旧监听/旧设置/旧持久内容/无事件）；Key 配置校验失败不改库、不写审计。
  - 已知限制：真实 ego-lite API 调用需 Task 19 真机校准（见 `docs/m1-implementation.md` §5）；Windows 仅交叉编译。


## G1 复测整改决策（2026-12-18 第二轮）

- **Profile ID 为准**：`profiles()` 的 `id` 是绑定与 `createTaskSpace({profileId})` 的唯一身份；`name` 仅作显示。旧显示名绑定只在唯一匹配一个运行时 Profile 时迁移并写 `key.profile_migrated` 审计；歧义返回 `profile_ambiguous` 且不迁移。
- **适配脚本按真机 API 校准**：`await task.pages()/page.url()`；`fill(target,value)` 不传选项；`click` 仅正数 timeout；`page.evaluate(string)` 单参数；`tab_select` 不依赖 `bringToFront`；CDP 节点查询用 `DOM.getDocument` 节点树遍历避免白名单外的 `DOM.querySelector`；截图返回路径由 Go 读取。
- **截图无占位回退**：生产路径删除 tinyPNG 回退；读取失败必须显式报错（`screenshot_read_failed`/`screenshot_too_large`）。测试替身与测试环境自行提供有效 PNG。
- **回归测试执行生成脚本**：以脱敏真机样本复刻的 Node 运行时夹具实际执行 `RenderScript` 输出并校验调用参数与返回值；`go test` 在无 node 环境自动跳过该用例。
- **验收脚本为门禁**：`scripts/e2e_m1.py` 覆盖核心流、接管恢复、四项高级能力、真实截图内容与审计一致性/脱敏核对，fakeego 与真机 `--ego-browser` 共用；真机额外校验真实截图尺寸与下载内容。


## G1 第三轮整改决策（2026-12-18）

- **审计摘要最小白名单**：按工具列出允许入库的元数据，禁止任何页面正文/结果负载/错误消息进入 `result_summary`；`snapshot` 仅长度/ID，求值仅结果哈希+字节数，提取仅条目数，批量仅计数与错误码；批量请求参数按子工具脱敏；错误路径同样走白名单（保留下载交付状态字段）。
- **选中标签跨调用持久化**：新增 `sessions.selected_tab`（migration v2），由 `Lease.RunOp` 注入脚本 `selected_tab`；所有页面操作通过 `task.tabs()`/`task.page(label)` 定位选中目标，`task.pages()[0]` 不再作为操作目标；目标失效统一返回 `tab_target_invalid`。
- **`tab_new`/`tab_close` 按实测接口**：`task.newPage()` 无参后再导航；关闭按 `tab_id` 定向执行，关闭非选中标签保持选中，关闭选中标签清空并跟随剩余活动标签。
- **Node 回归夹具跳过策略**：执行前探测 `node --version`，不可运行时记为环境跳过（可见原因、支持 `EGOMCP_NODE`），交付说明单列环境跳过项。


## M2 桌面管理端决策（Task 16–17，2026-12-18/19）

- **单实例与生命周期**：桌面端使用 PID 锁文件（`EGOMCP_DESKTOP_LOCK` 或 `<EGOMCP_DATA_DIR>/desktop.lock` / 临时目录）实现单实例；死 PID/损坏锁自动回收；sidecar 可替换槽位支持“重新启动服务”（新进程先启动、原子替换、旧进程按 `system.shutdown → 等 3s → kill` 关闭；失败保留旧实例）。
- **平台无关模型 + GPUI 视图**：所有工作区状态/请求构造/结果解析/错误展示/审批倒计时放在 `desktop/src/model`（Linux 可单测，并驱动真实 Go sidecar 集成测试）；GPUI 视图仅依赖模型与 `Entity<AppView>` 派发动作；事件流按 seq 严格递增且幂等，重启时重置。
- **审计筛选参数**：Go `store.AuditFilter` 增加 JSON tags（`key_id`/`tool`/`status`/`decision`/`session_id`/`from_ms`/`to_ms`/`limit`/`cursor`），桌面端筛选/分页使用 sidecar 返回的游标栈。
- **审批显式确认**：任何 sidecar 事件都不会自动创建/提交审批决定；必须打开确认框并显式点击授权/拒绝，过期不可提交。
- **验证边界**：Linux 上以 `cargo test`（含真实 sidecar 四工作区集成测试）、`verify-s1.sh`、`cargo check --target x86_64-apple-darwin` 验证；Windows 交叉检查已用真实 LLVM 18.1.3 `llvm-rc` 在干净目录通过 `cargo check --target x86_64-pc-windows-msvc`（见 `docs/acceptance/windows-11.md`），Windows 原生链接构建/实机运行留给 Task 21。


## G2 复测整改决策（2026-12-19）

- **反馈与状态分离**：请求区分 User/Background 并带单调 seq；Background 只静默更新状态，恢复反馈字段；User 反馈按 `last_feedback_seq` 只接受不早于已应用反馈的结果；状态按域 `domain_seq` 忽略迟到旧响应；一次性 secret 等关键用户副作用在迟到响应中仍保留。
- **事件驱动的跨入口同步**：Go 会话管理器在所有入口（MCP 工具、IPC）统一发出会话/审批事件；关闭/撤销取消待处理审批；桌面按统一事件映射进行后台刷新（含选中会话详情与审计），远程 MCP 关闭后列表/详情/待审批/确认框自动同步。
- **回归方式**：模型级乱序/后台刷新测试 + Go 事件单测 + 真实 Go sidecar/MCP 到桌面事件映射集成测试。


## G2 定向修复决策（2026-12-19）

- **终态优先的等待授权展示**：列表与详情统一调用 `SessionRecord::is_waiting_user()`（终态 `closed`/`revoked` 直接 false）及 `waiting_indicator()/waiting_detail_notice()`；Go 与桌面均保留真实 `ownership` 历史记录，不再用其把终态会话显示为等待用户。


## M3 内部打包决策（Task 18，2026-12-19）

- **安装目录定位**：桌面端新增 `locate` 模块（`EgoLiteMCP --print-resolution` 可自检）：sidecar 查找顺序 `EGOMCP_BIN` → 可执行同目录 → macOS `Contents/Resources`（`.app` 布局）→ PATH；ego-browser 查找顺序 `EGOMCP_EGO_BROWSER_PATH` → 应用目录 → PATH → 平台常见位置（/Applications 常见 ego-lite app、Homebrew/local/nvm/volta、Windows Programs/npm 等）。桌面启动时把解析到的 ego-browser 通过 `EGOMCP_EGO_BROWSER_PATH` 传给 sidecar。
- **冒烟无外部依赖**：新增 `cmd/egosmoke`（仅 Go 标准库）：启动 sidecar、等待 `service.started`、IPC `system.status`/`profiles.list`/`keys.create`/`keys.revoke`/`system.shutdown`、HTTP `/mcp` 2026-07-28 `tools/list`（18 核心工具、无高级）与 `tools/call session_list`、错误 token 401、撤销后 403，自动清理临时数据目录；`scripts/smoke-sidecar.sh/.ps1` 先复制安装包到独立临时目录再运行桌面 `--print-resolution` 与 egosmoke（不传 `-egomcp`，验证内嵌 sidecar 自定位）。
- **打包脚本**：`scripts/build-macos.sh` 原生构建 `.app`（Contents/MacOS/EgoLiteMCP + Contents/Resources/{egomcp,egosmoke,README.txt} + Info.plist）及 zip/dmg；`scripts/build-windows.ps1` 生成 EgoLiteMCP.exe/egomcp.exe/egosmoke.exe zip；`scripts/package-internal.sh` 在 macOS 全量编排+冒烟+SHA256SUMS，在 Linux/CI 生成明确标注的 Go sidecar staging zip 并用安装布局冒烟。未签名内部包均附信任绕过说明（macOS quarantine 移除/右键打开；Windows Unblock-File/仍要运行）；正式签名归档留待 Task 22。
- **文档**：新增 remote-access / clients / permissions-and-audit / tool-matrix / troubleshooting / compatibility-matrix；Task 20 客户端实测已回填（`docs/clients.md`、`docs/acceptance/clients.md`），最低 macOS 版本策略 13.0 待 Task 21 实测更新（`docs/acceptance/macos-min.md`）。


## 域名越权修复与 0.1.0-internal.2（2026-12-19）

- 暂停分发 `0.1.0-internal.1`，版本号升级为 `0.1.0-internal.2`（Go buildinfo、Cargo.toml/Cargo.lock、Info.plist `CFBundleVersion=2`、打包脚本默认版本、包 README、README/compatibility 文档同步）。
- 域名校验补强：`navigate`、`wait_for`、`page_evaluate`、`cdp_command`、`file_download` 动作/返回后复核；所有浏览器工具（含全部读取）在运行时调用前复核当前标签 URL；批量每个步骤执行前复核。越域当次调用即返回 `domain_not_allowed`、会话进入 `domain_blocked` 且不更新导航 URL；后续读取在触达运行时前被拒，不返回页面内容；`session_close` 保持可用并正常 `finish`；审计仅记 `error_code` 等白名单摘要，不泄露哨兵页面内容。
- 客户端文档按实测更新：Claude Code 2.1.347 HTTP 直连全链路通过；Codex 0.148.0-alpha.9 使用 `bearer_token_env_var`（旧 `http_headers` 模板不适用于该版本），配置/列表/传输识别通过，但未登录 OpenAI 模型账户时 `codex exec` 在模型请求阶段 401，MCP 工具全链路待已登录环境补测；回环 HTTPS 反向代理通过，跨主机/VPN 留缺口。


## 域名初始占位页与 wait_for 超时修复（2026-12-19，0.1.0-internal.2 新 SHA）

- 真实 ego-lite 新建 Space 初始标签为 `chrome://newtab/`：现有标签检查精确跳过该占位页（及既有 `about:blank`/空 URL），不跳过其余标签；显式导航到任何内部/非 http(s) 地址仍被 `ValidateURL` 拒绝且不触达运行时。
- `wait_for` 超时/错误返回路径也执行动作后域名复核：等待期间越域延迟跳转时当次以 `domain_not_allowed` 阻断并记录脱敏拒绝审计（不泄露原始错误中的页面文本）；同域超时保留原 `upstream_error`。
- 新增 `TestDomainInitialChromeNewTabAndFirstNavigation`、`TestDomainWaitForTimeoutPaths`、`TestDomainWaitForTimeoutAudit`；版本保持 `0.1.0-internal.2`，提交新 SHA 供 Intel Mac 重新构建复验。


## 应用图标与侧栏/托盘品牌标识（2026-12-20）

- **选型**：采用用户确认的「方案 2 · Remote Window（调整版）」——浏览器窗口放大到整个图标（圆角轮廓即窗口），Ego-Lite 白色三镜片标识复用官方路径几何，右下远程圆环位于窗口内部右下角；源文件 `design/app-icon.svg`（macOS 透明留白）与 `design/app-icon-fullbleed.svg`（UI/Windows 裁切）。
- **打包**：`packaging/icons/EgoLiteMCP.icns`（多尺寸 PNG chunks）经 `packaging/macos/Info.plist` 的 `CFBundleIconFile=EgoLiteMCP` 与 `scripts/build-macos.sh` 进入 `.app/Contents/Resources`；`packaging/icons/EgoLiteMCP.ico`（16–256 九帧）由 `desktop/build.rs` 通过 `embed-resource` 在 Windows 目标编译资源并链接进 `EgoLiteMCP.exe`。`scripts/smoke-sidecar.sh`、`scripts/verify-platform.sh` 与 `scripts/test-package-scripts.sh` 增加图标静态校验。
- **界面**：`desktop/src/brand.rs` 内嵌 `desktop/assets/app-icon-128.png`（侧栏 32px、全彩 `gpui::img(RenderImage)`，不依赖 AssetSource，离屏验收同样可见）与 `tray-icon-32.png`（托盘 `tray_icon::Icon::from_rgba`），替换 `shell.rs` 旧渐变大写 `E` 方块与 `app.rs` 手绘托盘圆标。


## PPY-69 视口模拟修复（2026-12-27，方案 B 已由 YaoFeng 确认）

- **授权方式**：沿用现有 `cdp` 高级能力（不新增开关/不改权限 schema）；白名单新增 `Emulation.setDeviceMetricsOverride` 与 `Emulation.clearDeviceMetricsOverride`，共 11 个方法。已有开启 `cdp` 的 Key 因此新增修改当前标签页设备视口（宽高、像素比、移动端模式）的能力；权限页 CDP 说明同步更新。
- **参数与限制**：`set` 仅接受必填 `width`/`height`（整数 1..4096）、`deviceScaleFactor`（number，(0,4]，拒绝 NaN/Inf）、`mobile`（bool），禁止额外字段；`clear` 仅接受 `{}` 或省略；非法返回 `cdp_params_invalid` 且不触达运行时。现有方法大小写/空白严格匹配、参数 ≤16 KiB、结果 ≤256 KiB 不变。
- **透传、跨轮保持与审计**：`policy.ShouldForwardCDPParams` 允许这两项方法的参数透传到适配脚本 `page.cdp(method, params)`；审计继续只记录 `method`、`param_keys`、`params_bytes`，不记录宽高/像素比等参数值。真实 `ego-browser 0.6.5.39` 实测发现 `page.cdp("Emulation.setDeviceMetricsOverride")` 仅在一个 `nodejs` 轮内生效（同轮 `page.evaluate` 读到 390×844），轮结束 CDP 会话分离后自动恢复主机视口（下一轮回到 1636×1227）。因此服务端按会话保存已校验的 `DeviceMetrics`，键为适配脚本在每一轮从 `task.tabs()` 解析出的**实际 target id**（不再使用可能为空的 `Session.SelectedTab`；默认活动标签与其后显式 `tab_select` 同一物理标签得到同一 target id）；每次页面操作（navigate/snapshot/click/fill/wait_for/extract/screenshot/page_evaluate/cdp 查询/upload/download 等）在运行参数中注入 target→metrics 映射 `emulations`，适配脚本解析实际当前 target 后仅在该 target 有记录时先于同一轮调用 `setDeviceMetricsOverride` 再执行操作，避免把默认标签的设置套到其他标签；切换其他标签不会重放或清除原标签记录，切回后继续重放。显式 set/clear 命令自身不预重放，cdp steps 结果附带内部 `target_id`（返回前剥离），clear 成功后删除该 target 的保存值停止重放。Node 运行时夹具亦按真机语义在每轮开始时重置模拟状态。
- **交接清理边界**：服务端在内存中按会话记录成功设置视口模拟的 target 与参数；`handoff` 仅在当前实际 target 属于本会话设置过的目标时先调用一次 `clearDeviceMetricsOverride`（请求参数携带 `handoff_clear` 与 `emulation_targets`，脚本在解析出的实际 target 不匹配时不执行清除），无论清除成功或失败都清除对应记录/本会话记录（避免用户批准恢复后旧模拟被自动重放），清除失败（含运行时不可用/超时）忽略且不阻断交接；清除成功只移除被清除的实际 target，其他标签记录保留；`tab_close` 移除对应 target 记录，会话关闭/撤销清理记录。非当前实际 target 或非本会话设置的模拟不在交接时清除。
- **测试与真实运行时验证**：策略白名单/参数校验单测、CDP 工具透传与重放/交接/标签页范围/清除失败继续交接单测、生成脚本在按真机语义每轮重置的 Node 运行时夹具中执行 set/clear、跨轮重放与交接清理验证；`scripts/e2e_m1.py --ego-browser ego-browser` 在真实 `ego-browser 0.6.5.39` 上通过 13 步（含模拟 390×844@2 生效、非法参数拒绝、clear 恢复基线、handoff 清除与审计脱敏）。

## PPY-69 移动设备模拟扩展（2026-12-27，YaoFeng 确认）

- **授权方式**：沿用现有 `cdp` 高级能力（无新增开关/不改权限 schema）；白名单新增 `Network.setUserAgentOverride` 与 `Emulation.setTouchEmulationEnabled`，并将 `Emulation.setDeviceMetricsOverride` 扩展支持成对 `screenWidth`/`screenHeight` 与可选 `screenOrientation`，共 13 个方法。已有开启 `cdp` 的 Key 升级后可直接使用 UA/Client Hints、触摸、屏幕尺寸与方向模拟；权限页风险说明同步更新。
- **UA 与 Client Hints**：允许只传 `userAgent` 的原调用（与 CDP 语义一致，此时 `navigator.userAgentData` 会为空）；需要一致 Client Hints 时传严格校验的 `userAgentMetadata`；`userAgent` 为空字符串时单独用于重置；`acceptLanguage` 只接受纯语言列表（拒绝 `q` 权重/控制字符）；`platform` 与 metadata 字段有长度/类型/额外字段校验。
- **触摸与视口**：`Emulation.setTouchEmulationEnabled` 的 `enabled=true` 必须带 `maxTouchPoints` 1..10；不开放实测会导致点击 15 秒超时的 `Emulation.setEmitTouchEventsForMouse`，不开放 `Input.*`。`Emulation.setDeviceMetricsOverride` 校验方向类型与角度配对及与宽高/屏幕尺寸的横竖屏一致性；不传方向时保持调用方显式语义。
- **状态、重放与清除**：服务端把每个 session 每个实际 target id 的状态升级为 `EmulationProfile{UserAgent, Touch, Metrics}`，各组件独立更新/清除。每次页面操作/导航前按 UA → 触摸 → 视口顺序重放；显式 set/clear 命令本身不预重放。`handoff` 对当前实际 target 的已设置组件逐项 best-effort 清除（脚本对每个组件 try/catch，某一项失败仍继续尝试其余组件），不阻断交接并丢弃该 target 记录；其他 target 记录保留。参数校验失败统一 `cdp_params_invalid` 并计入审计 `deny`。
- **测试与真机验证**：策略白名单/参数校验单测、工具层状态/跨 target/独立清除/交接部分失败单测、Node 夹具脚本重放顺序与失败继续清理测试；并使用隔离真机 `ego-browser 0.6.5.39` 验证 UA-only、完整 metadata 首个导航请求、按实际标签重放/清除/交接。Windows 和其他运行时版本未验证。
