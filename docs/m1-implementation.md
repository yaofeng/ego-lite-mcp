# M1 Go 控制面实现与 G1 验收

对应计划 Task 2–15，以及 Athena 审定的鉴权/错误分层、CDP 白名单（移除
`Network.getCookies`）、协议兼容（官方 SDK + 客户端实测）与 S2 实测规则。

## 1. 包结构与职责

| 包 | 职责 |
| --- | --- |
| `internal/config` | `Settings`、默认值、R-NET 监听模式校验、数据目录解析 |
| `internal/store` | SQLite `state.db`（modernc.org/sqlite，CGO 关闭）：迁移、`FinalizeRequest` 单次终态、`MarkInterrupted`、审计分页/统计、截图元数据 |
| `internal/auth` | `egomcp_<12位id>_<43位secret>` 令牌、SHA-256 摘要、恒定时比较、Bearer 中间件（忽略 URL query token，401/403 映射） |
| `internal/policy` | 23 工具目录与严格 JSON Schema（`additionalProperties:false`）、scopes/advanced 过滤（5 项高级能力，含 `frp_credentials`）、域名匹配（IDNA/通配）、13 项 CDP 白名单（选择器参数 + UA/Client Hints、触摸、设备视口/屏幕/方向模拟）、上传/下载路径纯规则 |
| `internal/audit` | 参数/结果脱敏（fill 长度、page_evaluate hash+长度、URL query/fragment 计数、CDP 键、文件 basename、token 清除、8 KiB 上限）、保留期清理、截图三模式（session_cache 内存 32 MiB/单张 10 MiB、persistent、none） |
| `internal/ego` | `ExecRunner`（进程组/Job Object、超时/取消/KillAll）、`RenderScript`（JSON 字面量转义 + 唯一 marker）、`ParseResult`、`Adapter`、`Doctor` |
| `internal/session` | 会话状态机、按会话串行锁（可取消）、队列中调用重新鉴权、`handoff`/`requestResume`/`DecideApproval`、`Recover`、域名阻断、撤销/暂停取消在途与排队调用 |
| `internal/files` | 上传每请求暂存（0600）、下载暂存/原子交付/冲突命名/延迟清理 |
| `internal/tools` | 23 工具 handler（核心 19，含 `frp_access_info`；batch；4 项高级工具默认关闭；`frp_credentials` 控制 `frp_access_info` 凭据字段）；批量逐步重新校验权限；截图会话缓存随会话关闭清理 |
| `internal/frp` | 内嵌官方 frps（`fatedier/frp v0.72.1`）管理器：草稿/已生效配置、多 frpc 外部接入地址、Token 生成/脱敏、本机监听与端口范围校验、loopback admin 快照、客户端/代理/离线记录、`frp_access_info` 访问信息生成与 `frpc` TOML |
| `internal/mcpapi` | `/mcp` Streamable HTTP：2026-07-28 stateless + 2025-03-26/06-18/11-25 stateful；Host/Origin/鉴权/暂停/体积/批请求校验；每 HTTP 请求恰一条审计；`tools/list` 按当前 Key 权限动态过滤（JSON 与 SSE 均支持）；跨 Key 传输会话隔离与过期 404 |
| `internal/ipc` | NDJSON 控制协议 v1 服务端（请求并发处理、事件序号、stdin EOF/shutdown 清理） |
| `internal/app` | 单实例文件锁、配置持久化与监听原子切换、全部 IPC 方法、暂停/撤销取消、关停清理（停止监听、取消调用、杀子进程树、会话置 `interrupted`） |
| `cmd/egomcp` | sidecar 入口（保留 S1 诊断 IPC：`system.probe_child`/`cancel_children`/`echo`） |

## 2. S2 / 追加规则落地

- **CDP**：对外 13 个方法（9 个查询方法 + `Emulation.setDeviceMetricsOverride`/`Emulation.clearDeviceMetricsOverride` + `Network.setUserAgentOverride`/`Emulation.setTouchEmulationEnabled`，`Network.getCookies` 已移除；PPY-69 方案 B 沿用 `cdp` 授权）；节点查询参数改为 `selector`（`nodeId` 被拒），在同一次 CLI 调用内按需启用 `DOM`/`CSS`/`Performance`（`CSS.enable` 前先 `DOM.enable`），并按选择器重新解析节点；不跨调用缓存 nodeId。UA/Client Hints、触摸和视口/屏幕三组模拟按运行时实际 target id 分别保存并仅作用于该 target（默认标签与显式选中同一物理标签共享 target id）；真实 ego-browser 每轮结束会重置 CDP/Network override，服务端按会话/target 保存已校验参数并在后续页面操作前按 UA → 触摸 → 视口顺序重放（切换其他标签不重放/不清除，切回后恢复），各组件可独立清除；`handoff` 时仅当当前实际 target 由本会话设置过才对该 target 的已设置组件逐项 best-effort 清除（某项失败仍继续其余组件），清除失败不阻断交接并丢弃该 target 记录。`Runtime.evaluate`、`Network.setExtraHTTPHeaders`、`Emulation.setEmitTouchEventsForMouse`、`Input.*` 等其他方法在到达运行时前被拒绝。
- **文件上传**：先做绝对路径/UNC/设备路径/符号链接/普通文件/大小/根目录校验，再复制到 `<data_dir>/tmp/<request_id>/`（0600），把暂存路径交给运行时，调用结束删除暂存。
- **文件下载**：运行时只写入每请求独立暂存目录；仅当调用成功、请求未取消且 Key 仍具 `file_download` 权限时，才原子重命名交付到 `<download_root>/<session_id>/<净化名>`；取消/超时/撤权不交付；迟到写入由定时清理移除；结果未知/撤权在结构化结果与审计摘要中如实标明（`request_canceled`、`underlying_transfer`、`delivered`）。
- **批量与排队**：`batch_steps` 每一步执行前重新加载 Key 权限并校验 state/域名，撤权后当前步骤起立即被拒（`permission_denied`/`advanced_disabled`），后续步骤记 `skipped`；等待会话锁的调用在获得锁后重新鉴权，撤销/禁用会取消排队与在途调用。
- **接管**：`handoff` 后所有浏览器工具返回 `session_handed_off`；运行时暂停文本（即使 exit 0）或 `agentDelegatedToUser` ownership 会触发 `waiting_user`；`resume_request` 不改变控制权；仅 IPC `approvals.decide(approve)` 调 `TakeOverTaskSpace`（静态测试确认唯一调用点），确认 ownership=agent 后才恢复，且必须重新 `snapshot`。

## 3. 端到端复测步骤

### 3.1 一键脚本（推荐）

```bash
CGO_ENABLED=0 go build -trimpath -o bin/egomcp ./cmd/egomcp
CGO_ENABLED=0 go build -trimpath -o bin/testpage ./cmd/testpage
CGO_ENABLED=0 go build -trimpath -o bin/fakeego ./testdata/fakeego
python3 scripts/e2e_m1.py
# 真机（Intel Mac，已安装 ego-browser）可改为：
# python3 scripts/e2e_m1.py --ego-browser "$(command -v ego-browser)"
```

脚本在隔离临时目录、随机回环端口启动 sidecar 与 testpage，依次验证：
IPC `keys.create` → 2026-07-28 stateless `tools/list`（18 核心/0 高级）→
`session_create` → `navigate` → `snapshot` → `click`（含旧 snapshot 报
`stale_snapshot_ref`）→ `fill` → `screenshot` → `handoff` → 工具被
`session_handed_off` 阻断 → `resume_request` → IPC `approvals.decide(approve)`
→ `snapshot_required` → 新 `snapshot` → `click` → `screenshots.get`（关会话后
`not_found`）→ `session_close` → `audit.query/stats` → 旧版 stateful
`initialize(2025-06-18)`/通知/`tools/list`/`DELETE`。本机（Linux，fakeego）实测
`ALL PASS (10 steps)`。

### 3.2 手工 IPC + HTTP 示例

```bash
EGOMCP_DATA_DIR=/tmp/egomcp-demo EGOMCP_LISTEN_ADDR=127.0.0.1:38471 \
  EGOMCP_EGO_BROWSER_PATH="$PWD/bin/fakeego" ./bin/egomcp
# stdin 输入：
{"v":1,"id":1,"method":"keys.create","params":{"name":"demo","profile":"Default"}}
# → 响应中的 token 仅出现一次；随后可用：
{"v":1,"id":2,"method":"system.status"}
{"v":1,"id":3,"method":"settings.get"}
{"v":1,"id":4,"method":"sessions.list"}
{"v":1,"id":5,"method":"approvals.list"}
{"v":1,"id":6,"method":"audit.query","params":{"limit":20}}
{"v":1,"id":7,"method":"system.pause","params":{"paused":true}}
{"v":1,"id":8,"method":"system.shutdown"}
```

```bash
# 2026-07-28 stateless tools/list（需 Mcp-Method 标准头与 _meta）
curl -sS http://127.0.0.1:38471/mcp \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" \
  -H "MCP-Protocol-Version: 2026-07-28" \
  -H "Mcp-Method: tools/list" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}'
```

## 4. G1 测试结果（Linux x86_64，Go 1.26.0）

| 范围 | 结果 |
| --- | --- |
| `go test -count=1 ./...` + `go test -count=1 ./testdata/fakeego` | 全绿（包：config/store/auth/policy/audit/ego/mcpapi/session/tools/ipc/app/egomcp/testpage/buildinfo/fakeego） |
| 连续 5 轮并行主包 + fakeego | 见验收评论（全部 PASS，0 失败） |
| `go vet ./...`、`gofmt -l` | 通过 |
| Go 交叉编译 `darwin/amd64`、`darwin/arm64`、`windows/amd64`（`CGO_ENABLED=0`） | 通过 |
| `python3 scripts/e2e_m1.py`（fakeego） | ALL PASS (10 steps) |

### 覆盖的验收测试（计划命名对应）

- **Task 2–8**：`TestSettingsDefaults`、`TestSettingsValidateNetworkMode`；`TestMigrationsIdempotent`、`TestAuditFinalizeOnce`、`TestMarkInterruptedOnOpen`、`TestApprovalsSinglePendingPerSession`；Token/Auth 五组；`TestDefaultKeySurfaceIs18Core0Advanced`、`TestScopeMatrix`、`TestAdvancedMatrix`、`TestCheckToolErrors`、`TestValidatePermission`、`TestValidateToolArgs`；`TestDomainMatcher`、`TestValidateURL`、`TestCDPWhitelist`、`TestResolveUploadPath`、`TestSanitizeDownloadName`；`TestRedactParamsByTool`、`TestBatchStepRecords`、`TestQueryPaginationStable`、`TestRetentionPurgeWithClock`、`TestScreenshotSessionCacheMemoryOnly`、`TestNoSecretsInDBOrLogs`；`TestRenderScriptEscapesInjection`、`TestParseResult`、`TestAdapterRunOp`、`TestDoctor`、Runner 超时/取消/KillAll 用例。
- **Task 9**：`TestStateless20260728`（含 SDK 客户端、JSON/SSE 两种响应、必需头、无 session 头、GET/DELETE 405、版本错误）、`TestStatefulOldVersions`（三种 2025 版本、协商、通知 202、DELETE 后 404、缺会话 400、版本不一致 400）、`TestStatefulSessionIsolationAndExpiry`、`TestToolsListFiltered`（含 stateful 会话内撤权即时生效）、`TestAuthHostOriginLimitsPauseAudit`、`TestExactlyOneRecordPerHTTPRequest`、`TestToolCallDeniedDefaultAndAuditRedaction`。
- **Task 10–11**：`TestSessionLifecycleAndIsolation`、`TestSameSessionSerializedAndParallelSessions`、`TestQueuedCallBlockedAfterRevocationOrPermissionChange`、`TestResumeRequestNeverTakesOver`、`TestApproveResumeFlow`、`TestDenyExpirySingleUseAndTakeoverFailure`、`TestRecoverDoesNotTakeOver`、`TestOnlyDecideApprovalCallsTakeOver`；tools 包 `TestAdvancedGatingAndRuntimeIsolation`、`TestBatchLimitsAndStepPermissions`、`TestQueuedBatchBlockedAfterRevocation`、`TestSnapshotRefRulesAndExtractPagination`、`TestDomainEnforcement`、`TestHandoffBlocksAllToolsAndResumeFlow`、`TestScreenshotToolModes`。
- **Task 12–14**：`TestAdvancedEvaluation`、`TestAdvancedCDP`、`TestCDPWithFakeEgoNodeReuse`（fakeego 实测跨调用 node_id 复用与按需 enable）、`TestAdvancedFiles`（上传校验/暂存清理、下载净化/冲突/迟到写入清理/取消不交付/撤权不交付/配额/域名）、`TestFileDownloadDelayedWriteNotDeliveredWithFakeEgo`。
- **Task 15**：`TestIPCKeysSecretOnlyOnce`、`TestIPCSettingsRebindAtomic`、`TestIPCPauseAndRevokeCancel`、`TestIPCApprovalOnlyPath`、`TestIPCAuditQueryStatsScreenshots`、`TestIPCShutdownCleanupAndStdinEOF`、`TestSingleSidecarLock`。
- **交付后补强**：`TestIPCProfilesListAndProfileBinding`、`TestIPCSettingsLiveFileAndScreenshotPolicy`、`TestQueuedUploadAfterRootRemoved`、`TestDownloadDeliveryRecheck`、`TestSettingsAndKeyConfigFailureRollback`。

## 5. 已知缺口与说明

- 本环境为 Linux，真实 ego-lite 浏览器调用仅为 fakeego/契约级验证；真机行为需按 Task 19 在 Intel Mac 上用 D1 包复测（`scripts/e2e_m1.py --ego-browser ego-browser`）。
- Windows 仅完成 `GOOS=windows` 交叉编译，未在 Windows 11 运行（Task 21）。
- 真实 `RenderScript` 模板对官方 TaskSpace/Page API 的调用为按 S2 指南编写的最佳努力实现，需 Task 19 真机校准（`profiles` op 调用官方 `profiles()`）。

## 6. 交付后补强（2026-12-18）

- **运行时 Profile 读取与绑定核实**：
  - `scripts` 模板新增 `profiles` op（调用官方 `profiles()`）；`session.ParseProfileNames` 兼容 `{"profiles":[{"name":...}]}`、`{"profiles":["..."]}`、数组等形态。
  - IPC `profiles.list` 每次实时读取运行时 Profile（不缓存、不再从 Key 推导）；运行时不可用返回 `upstream_unavailable`，不伪造列表。
  - `keys.create`/`keys.update` 校验 profile 存在于运行时；`Manager.Create`（所有 `session_create` 入口）在创建任何 Space/会话记录之前再次核实 Key 绑定 Profile；绑定失效/被移除时明确返回 `profile_not_found`，且不调用运行时 `session_create`、不产生会话行；运行时不可用返回 `upstream_unavailable`。
  - fakeego 支持 `profiles` op 与 `FAKEEGO_PROFILES`/`FAKEEGO_PROFILES_JSON` 覆盖，便于回归与真机前联调。
- **文件根目录与截图策略实时生效**：`tools.Registry` 通过 `Settings` provider 在每次 `file_upload`/`file_download` 调用读取当前 `upload_roots`、`download_root`、`max_upload_bytes`、`max_download_file_bytes`、`max_download_session_bytes`；`ScreenshotStore.SetMode` 在 `settings.update` 持久化成功后切换截图策略（离开 `session_cache` 清理内存缓存）。下一次调用即按新配置生效，无需重启 sidecar。
- **下载交付前复核**：运行时完成写入后，在原子交付前再次检查请求上下文与最新 Key 权限（`file_download` 仍启用、Key 未撤销/禁用），并执行每文件上限与每会话配额；任一不满足即删除暂存、不交付，并在结构化结果/审计摘要中如实给出 `request_canceled`、`underlying_transfer`、`delivered` 字段。
- **配置失败回滚**：`settings.update` 先绑定新地址（不启动）→ 持久化 → 再切换监听并关闭旧监听；绑定或持久化失败时保持旧设置、旧监听、旧持久化内容与旧截图/文件策略不变且不发送更新事件。Key 创建/更新在 scope、域名、profile 绑定、`advanced_ack` 等校验失败时不修改数据库、不写权限审计。
- **新增回归测试**：`TestIPCProfilesListAndProfileBinding`、`TestIPCSettingsLiveFileAndScreenshotPolicy`、`TestQueuedUploadAfterRootRemoved`（设置移除根与目录被删除两种排队场景）、`TestDownloadDeliveryRecheck`（权限撤销/Key 撤销/请求取消三种交付前复核）、`TestSettingsAndKeyConfigFailureRollback`。

## 7. G1 复测整改（第二轮，2026-12-18）

针对 Intel Mac 真机报告（`e6dcf97`）的适配与测试问题：

- **Profile 模型与 `createTaskSpace`**：
  - 运行时 `profiles()` 的 `{id, name, isDefault}` 被分别解析；`profiles.list` 返回 `id`、`name`、`is_default`（默认 Profile 正确标记）。Key 绑定与 `session_create` 使用运行时 **Profile ID**（如 `Default`），适配模板向 `createTaskSpace(name, { profileId })` 传参（不再传旧 `profile` 选项）。
  - 旧绑定的显示名仅在唯一匹配一个运行时 Profile 时迁移为 ID（写 `key.profile_migrated` 审计）；多个 Profile 共用同一显示名时返回 `profile_ambiguous`、不迁移；找不到返回 `profile_not_found`。
  - Profile 读取超时放宽到 15s，避免冷启动被误判为失败。
- **脚本适配（`internal/ego/script.go`）**：
  - `await task.pages()`、`await page.url()`；`page.fill(target, value)` 不再传 `submit` 选项（`submit=true` 改走 `page.press`/Enter）；`click` 仅在 `timeout_ms>0` 时传 `{timeout}`；`page.evaluate(string)` 只传一个参数。
  - `tab_select` 使用 `tab.activate()/select()/focus()` 等回退，不再依赖不存在的 `page.bringToFront`；`tab_new` 优先 `task.newPage/newTab`。
  - `cdp` 步骤支持 `{enable}`/`{domains}` 启用；节点查询在同一次调用内 `DOM.getDocument` 后遍历节点树解析 selector（不调用白名单外的 `DOM.querySelector`，不复用跨调用 nodeId）。
  - `screenshot` 返回运行时 PNG 路径（`{path}` 或字符串）；Go 侧读取真实文件字节或 base64，**移除生产路径 tinyPNG 占位回退**；缺失/不可读/非法负载明确返回 `screenshot_read_failed`，超限返回 `screenshot_too_large`；`none` 模式在调用运行时前即返回 `screenshot_storage_disabled`。
  - 快照 ref `[ref=N, loc=...]` 在 ref 点击时按行提取 `loc` 解析（支持 `@N` 输入），定位支持嵌套方括号。
- **macOS 路径断言与冷启动超时**：`TestResolveUploadPath/allowed_inside_root` 使用 `filepath.EvalSymlinks` 后的真实路径比较（修复 macOS `/var` → `/private/var`）；适配器测试运行超时 30s、Doctor 探针 15s/版本命令 10s、Profile 读取 15s。
- **脱敏真机样本回归（实际执行生成的脚本）**：新增 `testdata/egoruntime/harness.js`（按报告复刻官方运行时 API 形状与严格参数校验：`profiles()`、`createTaskSpace({profileId})`、异步 `task.pages()/page.url()`、`fill` 两参数、`click` 正 timeout、`evaluate` 单参数、无 `bringToFront`、DOM/CSS/Performance 启用顺序、无 `DOM.querySelector` 的节点树遍历、`screenshot()` 返回真实 PNG 路径、`waitForEvent('download')+saveAs`、`handOff/takeOverTaskSpace/finish`）与 `testdata/egoruntime/sample.png`。Go 测试 `TestGeneratedScriptsAgainstSanitizedRuntimeSamples` 通过真实适配器执行生成的脚本，校验调用参数与返回值：`createTaskSpace` 收到 `{profileId:"Default"}`、page_info 返回真实 URL/title、ref 解析、click/fill/页面评估参数形状、CDP 启用顺序与 nodeId 解析、截图字节等于样本 PNG、上传/下载暂存与交付、handoff→resume→approval→takeover→fresh snapshot→finish。
- **新增/补充测试**：`TestParseProfilesAndResolve`、`TestProfileResolutionAndMigration`、`TestIPCProfilesLiveIDsAndLegacyMigration`、`TestScreenshotReadsRuntimePathAndFailsExplicitly`、`TestGeneratedScriptsAgainstSanitizedRuntimeSamples`。fakeego `profiles` 返回 `{id,name,isDefault}`，`ok` 场景为 `screenshot` 返回有效 PNG、`download` 写入 `save_to` 暂存文件。
- **真实 MCP 验收脚本**：`scripts/e2e_m1.py` 更新为 13 步：`profiles.list` + 默认 Key 19 工具；`session_create`/navigate/snapshot/selector click/fill/真实截图（经 `screenshots.get` 校验 PNG 签名、IHDR 尺寸；真机要求 ≥1000B 且 ≥100×100，拒绝占位图）；启用四项高级权限（23 工具）并调用 `page_evaluate`、`cdp_command(Browser.getVersion)`、视口模拟 set/clear 与非法参数拒绝（真机校验 `window.innerWidth/innerHeight/devicePixelRatio` 变化与恢复）、`file_upload(#file-input)`、`file_download(#download-link)`（真机校验内容与 testpage/sample.txt 一致）；handoff 前再次设置模拟并在交接后验证自动清除（真机校验）；handoff 阻断（含高级工具）→ `resume_request` → IPC 批准接管 → `snapshot_required` → 新快照点击 → `session_close`；旧版 stateful；审计一致性与脱敏核对（非 IPC 行数 = `/mcp` HTTP 请求数、每工具行、stale 拒绝行、fill/评估/CDP（含 Emulation 参数不落审计值）/文件脱敏、无 token/明文泄漏、stats 对账）。fakeego 运行 `ALL PASS (13 steps)`；测试页新增 `#file-input`、`#download-link` 与 `sample.txt`。


## 8. G1 复测整改（第三轮，2026-12-18）

针对 Intel Mac 独立复测（`f8d537d`）的失败项：

- **审计结果摘要按工具白名单**：`audit.RedactResultSummary` 不再复制任意结构化结果，而是按 23 个工具列出允许保存的元数据（session/snapshot/evaluate/extract/tabs/batch 等仅存 ID、长度、计数、哈希、下载交付状态等；`frp_access_info` 仅存 ok/code/状态/计数/凭据标志等安全标量）。快照仅 `snapshot_id`+`snapshot_len`；`page_evaluate` 仅 `result_sha256`+`result_bytes`；`extract` 仅 `item_count`+`next_cursor`；`batch_steps` 仅计数与 `error_code`（不存 `steps`/`message`）；click/cdp/navigate/page_info 等不存 `result`/页面标题/正文；错误路径只保留白名单标量（`error_code` 及下载的 `request_canceled/underlying_transfer/delivered`），绝不保存 `message` 或页面正文；未知工具输出 `{}`。`batch_steps` 请求参数改为按每步工具分别脱敏（fill 值、page_evaluate 表达式 hash 等），不再复制嵌套原始参数。新增单元测试 `TestRedactResultSummaryPerToolAllowlistNoPageContent`、`TestRedactParamsBatchStepsRedactsNestedToolArgs` 与 MCP 集成测试 `TestAuditResultSummariesNeverStorePageContent`（使用唯一哨兵值覆盖 snapshot/page_evaluate/extract/batch_steps/click 错误路径及 batch 步骤审计）。
- **多标签按实测接口**：
  - 运行时多标签模型：`tabs_list` 返回 `{active,label,openedBy,page,targetId,title,url}`；选择/读写目标通过 `task.page(label)` 获取对应页面，不再依赖 `task.pages()[0]`。
  - `tab_new(url)` 调用无参 `task.newPage()`，再对返回页面 `goto(url)`；按新建前后 `tabs()` 差集识别新标签并保存为会话选中目标。
  - `tab_select(tab_id)` 支持 `targetId`/`id`/`tabId`/`label` 匹配，使用 `task.page(label)`，成功后将会话选中目标写入 `sessions.selected_tab`（SQLite migration v2），后续每次调用由 `Lease.RunOp` 注入 `selected_tab` 给适配脚本，页面类操作均作用于选中标签；切换/新建/关闭标签后快照失效。
  - `tab_close(tab_id)` 定向关闭指定标签（无 id 时关闭选中/活动标签）；关闭非选中标签保留选中目标，关闭选中标签清空目标并跟随剩余活动标签。未知/已关闭/失效目标返回明确错误 `tab_target_invalid`，且不执行任何页面操作。
- **回归测试（Node 完整执行生成脚本）**：`testdata/egoruntime/harness.js` 升级为真实多标签模型（`task.pages()` 固定按创建顺序返回，首项不再代表选中标签；`task.newPage()` 无参校验；`task.page(label)`；每标签独立 URL/标题/点击/填写状态；`page.close()` 仅移除目标标签）。新增 `TestGeneratedScriptsMultiTabSwitchReadWriteAndTargetClose` 覆盖：`tab_new`（校验 `task.newPage` 0 参数、新标签选中并跨调用持久化）→ 双标签各自 fill/click 读写与 `page_info`/`snapshot`/`page_evaluate` 内容隔离 → `tab_select` 跨调用切换 → 定向关闭非选中标签后另一页内容/状态完好且已关闭目标返回 `tab_target_invalid` → 关闭选中标签后剩余标签状态完好并成为操作目标 → 会话目标失效时 `page_info/snapshot/fill/click` 明确返回 `tab_target_invalid` 且无任何页面动作、显式 `tab_select` 可恢复且原状态保留。
- **Node 环境故障处理与跳过项**：`TestGeneratedScripts...` 先执行 `node --version` 探测（5s 超时），Node 缺失或存在但不可运行（如 dyld 库权限错误）时以 `t.Skip` 标记环境跳过并在 `-v` 输出明确原因，支持 `EGOMCP_NODE` 指定可运行 Node；不再让宿主 Node 环境问题导致默认测试失败。本机（Linux，Node 可运行）全量 `go test -v ./...` 无跳过项；用 `EGOMCP_NODE=/bin/false` 验证跳过路径输出 `SKIP` 且 `PASS`。
