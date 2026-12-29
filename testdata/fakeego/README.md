# fakeego — `ego-browser` 测试替身

`fakeego` 模拟官方 `ego-browser nodejs` 的进程行为：从 stdin 读脚本，解析三行
`const __EGOMCP_OP` / `const __EGOMCP_ARGS` / `const __EGOMCP_MARKER`，默认所有输出写
**stderr**（stdout 保持为空，模拟 ego-browser 0.6.5），第一行输出 `[fakeego] pid=<pid>`，并带一行
`[ego-browser:notice]`。结构化结果行格式为 `<marker>{json}`。`stdout_result` / `pause_stdout`
场景模拟 ego-browser 0.6.6：脚本输出写到 **stdout**，CLI 自身 notice 仍在 stderr。

## 环境变量

| 变量 | 作用 |
| --- | --- |
| `FAKEEGO_SCENARIO` | `ok`（默认）、`exit1`、`result_error`、`stdout_result`、`pause`、`pause_stdout`、`hang`、`delayed_write`、`lingering_child`、`node_reuse`、`ownership_user` |
| `FAKEEGO_EXIT_CODE` | 覆盖进程退出码 |
| `FAKEEGO_LOG` | 每次调用追加一行 JSON（ts、pid、op、args、scenario、script_bytes） |
| `FAKEEGO_HANG_MS` | `hang` 持续时间（默认 60000） |
| `FAKEEGO_GRANDCHILD_PIDFILE` | `hang` 时写入孙进程 PID（同进程组，用于验证进程树清理） |
| `FAKEEGO_READY_FILE` | `hang` 时在派生孙进程、写完 pid 文件后写入 `<self-pid> <grandchild-pid>`，作为冷启动完成信号（测试据此把冷启动等待与被测超时/取消计时分开） |
| `FAKEEGO_LINGER_MS` | `lingering_child` 子进程存活时长（默认 3000） |
| `FAKEEGO_LINGER_PIDFILE` | `lingering_child` 时写入子进程 PID |
| `FAKEEGO_LINGER_WRITE_PATH` / `FAKEEGO_LINGER_CONTENT` | `lingering_child` 子进程存活结束后写入的文件路径与内容（默认 `lingering-child-done`） |
| `FAKEEGO_STARTUP_DELAY_MS` | 在任何输出前额外等待指定毫秒，用于模拟慢冷启动（验证测试不把冷启动算进被测超时） |
| `FAKEEGO_PROFILES` / `FAKEEGO_PROFILES_JSON` | `profiles` op 返回的运行时 Profile 列表（逗号分隔时 id=name，或直接 JSON 覆盖；默认 `[{"id":"Default","name":"Default","isDefault":true}]`，与真机 `{id,name,isDefault}` 形状一致） |
| `FAKEGO_DOWNLOAD_CONTENT` / `FAKEGO_DOWNLOAD_NAME` | `ok` 场景 `download` op 写入 `args.save_to` 的暂存内容与建议文件名（用于高级下载端到端） |
| `FAKEEGO_STATE_FILE` | `node_reuse` 跨调用状态文件（call_index、上次调用的 node_id 归属） |

## 基础场景

- `ok`：stderr 输出 notice + `<marker>{"ok":true,"op":...,"args":...}`，exit 0；`screenshot` 返回内置有效 PNG；`download` 按 `args.save_to` 写入 `FAKEGO_DOWNLOAD_CONTENT`（模拟运行时落盘暂存文件）。
- `stdout_result`：exit 0，`<marker>{"ok":true,...}` 写到 stdout，stderr 保留 `[fakeego]` 与 `[ego-browser:notice]` 噪声（模拟 ego-browser 0.6.6 的流布局）；支持 `__fake_data`。
- `pause_stdout`：exit 0，官方暂停原文写到 stdout，无 marker（模拟 0.6.6 下暂停文本出现在脚本输出通道）。
- `exit1`：stderr 输出 `Error: ...`，exit 1，无 marker。
- `result_error`：exit 0，marker 中 `{"ok":false,"error":{"code":"fake_error",...}}`。
- `pause`：exit 0，stderr 输出官方暂停原文（`Control of this task space is with the user...`），**无 marker**（模拟退出码为 0 但被接管阻断）。
- `ownership_user`：marker 结果附带 `"ownership":"agentDelegatedToUser"`，用于模拟外部接管后的控制权状态。
- `ok` 场景若 `__EGOMCP_ARGS` 含 `__fake_data` 字段，则 marker 结果带 `data` = 该字段值（测试用结构化运行时数据）。
- CLI 参数：`--version` 输出 `ego-browser <FAKEEGO_VERSION|0.6.5.30>`；`skill` 输出 `<FAKEEGO_SKILL_VERSION|v2.3.1> (macos)`（供 doctor 测试）。
- `hang`：派生一个同进程组的孙进程（默认 `sleep 600`）并挂起 `FAKEEGO_HANG_MS`，用于超时/取消/KillAll 后进程树清理测试。
- `lingering_child`：派生一个子进程（自身 re-exec，`FAKEEGO_INTERNAL_LINGER=1`），它继承 CLI 的 stdout/stderr 且**不脱离** CLI 的进程组/Windows Job；CLI 立刻输出成功结果并退出，子进程在 `FAKEEGO_LINGER_MS` 后可选写入 `FAKEEGO_LINGER_WRITE_PATH`。用于验证：正常完成后子进程仍存活，且子进程持有输出管道不会把成功调用误报为 `ErrWaitDelay` / `upstream_unavailable`。

## `delayed_write`：CLI 退出后延迟写入

用于验证下载的“每请求独立暂存目录 + 成功且仍获授权才原子交付”规则：

- fakeego 启动一个脱离 CLI 控制台/进程组的 writer 子进程（自身 re-exec，`FAKEEGO_INTERNAL_WRITER=1`），随即输出成功结果并退出。Unix 用 `Setsid` 把 writer 放到 CLI 进程组之外；Windows 用 `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`——注意这两个标志**不会**脱离 Windows Job Object（未设置 `JOB_OBJECT_LIMIT_BREAKAWAY_OK`，也未传 `CREATE_BREAKAWAY_FROM_JOB`），writer 仍在 CLI 的 Job 内。
- writer 在 `FAKEEGO_DELAY_MS`（默认 1500）后把 `FAKEEGO_DELAYED_CONTENT`（默认 `late-download-payload\n`）写入 `FAKEEGO_DELAYED_WRITE_PATH`，并向 `FAKEEGO_DELAYED_LOG` 追加一行 JSON（`writer_pid`、`path`、`bytes`、`ok`）。
- `FAKEEGO_DELAYED_PIDFILE` 在 CLI 退出前写入 writer PID。
- 由于 runner 在正常完成时不再终止子孙进程（仅超时、取消、KillAll/关停会杀整棵树），writer 会在 CLI 退出（或 `FAKEEGO_EXIT_CODE` 非零）之后才落盘；Windows 上 writer 仍在 Job 内，若调用被超时/取消/KillAll 强制终止则会被一并杀掉，而 `delayed_write` 场景 CLI 会立即退出、不触发这些清理路径。测试用它验证：取消/失败后迟到写入仍会发生，但暂存目录里的文件不得被交付，且清理逻辑能够处理这种迟到写入。

## `node_reuse`：跨调用节点编号复用

用于验证 CDP 节点查询规则（对外保持九项白名单；节点查询改用选择器；同一次调用内按需启用 DOM/CSS/Performance，重新解析后查询）：

`FAKEEGO_ARGS` 形状：

```json
{"steps": [
  {"method": "DOM.enable"},
  {"method": "DOM.getDocument"},
  {"method": "DOM.describeNode", "selector": "#first"}
]}
```

也支持单步顶层字段 `{"method": "...", "selector": "...", "node_id": N, "enable": "DOM", "domains": ["CSS"]}`，以及 `{"method": "DOM.enable"}` / `{"enable": "DOM"}` / `{"domains": ["DOM","CSS"]}` 启用域。

语义：

- 每次 CLI 调用都是新的 node 编号空间，**node_id 从 1 重新分配**；同一调用内多个不同 selector 依次得 1、2、…，同一 selector 重复解析得同一编号。因此下一次调用中 `#second` 会复用上次 `#first` 的 `node_id: 1`（结果里 `reused_across_calls: true`）。
- 传 `selector` 时在**当前调用内**解析并返回 `node_id`、`resolved_selector`、`call_index`。
- 只传 `node_id`（无 selector）：若该编号未在本次调用中解析过，返回错误 `stale_node_id`（绝不能复用上一次调用的节点编号）。
- 同时传 `selector` 与 `node_id`：若编号与本次调用解析结果不一致，返回 `node_id_mismatch`，并在 `resolved_selector` 给出该编号当前指向的 selector（用于发现“用旧编号查到别的节点”）。
- 域启用要求（都在**同一次调用**内检查）：
  - `DOM.*` 需要先 `DOM.enable`；
  - `CSS.*` 需要先 `DOM.enable` + `CSS.enable`（直接 `CSS.enable` 而本调用尚未启用 DOM 会报 `domain_not_enabled`，与实机 `DOM agent needs to be enabled first` 一致）；
  - `Performance.*` 需要先 `Performance.enable`（可独立启用，不依赖 DOM）；
  - 否则该步返回 `domain_not_enabled`（消息注明缺少的域）。
- 结果行：`{"ok":true,"op":"cdp","call_index":N,"steps":[{...}]}`；任一步失败时整体 `ok:false`，顶层 `error` 为首个错误，`steps` 仍保留逐步结果。进程退出码为 0（结构化结果错误）。

## 测试

```bash
go test ./testdata/fakeego ./internal/ego
```

- `testdata/fakeego/main_test.go`：输出通道/退出码/暂停/延迟写入/跨调用编号复用。
- `internal/ego/runner_test.go`（Unix）与 `runner_windows_test.go`（Windows）：超时/取消/KillAll 清理进程树；正常完成后 `delayed_write` / `lingering_child` 子进程仍存活；`lingering_child` 继承输出管道时成功调用不被误报为 `upstream_unavailable`。
