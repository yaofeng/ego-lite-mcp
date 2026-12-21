# 内嵌 frps 服务端与 frpc 接入（PPY-49）

本文件说明桌面端「内网穿透」工作区、内嵌官方 frps（`github.com/fatedier/frp v0.72.1`）、桌面 IPC 以及 MCP 工具 `frp_access_info` 的配置/安全契约。

## 1. 能力概览

- sidecar 内嵌单一本机 frps 实例（默认关闭），直接以 Go 库方式运行官方 `frps`（`internal/frp`），不依赖外部 frps 可执行文件；frps 日志写入数据目录 `logs/frps.log`，经过日志清理，不记录 Token。
- 独立管理两件不同的事：
  1. **frps 本机监听配置**（`listen_host` / `listen_port`、`proxy_bind_host`、`token`、`tls_force`、`allowed_ports`、`http_port` / `https_port`）；
  2. **frpc 对外接入地址**（`external_addresses[]`，可添加多条，人工填写主机名/IP 与端口、可选名称与启用开关）。
- 配置分为**草稿（draft）**与**已生效（applied）**：保存草稿不会重启正在运行的 frps；`校验并应用` 先做本机地址/端口范围/端口占用/地址冲突校验，失败时保留草稿与上次可用配置，界面字段级定位错误；运行中的 frps 应用新配置会重启（需确认）。
- 服务状态（`未启用/启动中/运行中/已停止/启动失败`）、客户端（`已连接/已断开/未知`）与代理（`已注册/已下线/注册失败/未知`）由 loopback admin API 快照 + 事件缓存得出；只展示**本次运行**观察到的客户端与离线代理记录，重启后离线记录清空。未配置 `clientID` 的 frpc 以 frps 分配的 `runID` 作为缓存身份（不回退主机名），同一主机上多个此类客户端互不覆盖，断开一个后保留其离线记录和代理归属。代理业务可达性统一标为「未检测」，不把注册状态误报为业务可用。
- Token 与 MCP API Key 完全独立：桌面端生成后只在一次性面板显示一次（写入草稿，可复制并清除显示）；状态/事件/日志/活动历史不出现明文。

## 2. 桌面端「内网穿透」工作区

位置：侧栏「监听与权限」与「活动历史与会话」之间。页头不再提供手动刷新或配置入口：进入页面时后台读取 `frp.get`，停留时每 4 次状态轮询（约 6s）静默刷新服务与客户端，通过页面内「服务端配置」标签进入配置，刷新期间保留正在编辑的草稿、标签与焦点；后台刷新成功不弹通知，连续失败 2 次在页内显示状态提示，切换页面后停止轮询。

- **状态卡**：frps 状态胶囊、版本、draft 脏标记/表单未保存标记、已生效配置摘要、本次启动时间、在线客户端/已注册服务/已下线代理（本次运行）计数、首次启用引导、启动/停止/重启/恢复上次可用配置并启动等操作（停止/重启/应用均二次确认）。
- **接入服务** tab：列为 服务名 / 协议 / 访问入口（含「业务可达性：未检测」）/ 所属客户端 / 客户端连接 / 代理状态；下方展示已脱敏的最近运行记录。空态在未启动时提示启动服务，运行中提示使用桌面配置或 `frp_access_info` 配置客户端。
- **客户端** tab：列为 客户端 / 连接状态 / 来源地址 / 上线·断开时间 / 已注册/全部 / 关联服务；frps 停止后列表清空，运行期间包括已断开客户端。
- **服务端配置** tab：
  - 本机监听：接入监听地址（必须是本机明确 IP，拒绝 `0.0.0.0`/`::` 等通配）、接入监听端口（默认 `127.0.0.1:7000`）、代理监听地址、允许映射端口范围（应用必填，如 `6000-6100` 或逗号分隔列表）、HTTP/HTTPS 入口端口（可选，0 为关闭）。
  - 仅允许 TLS 客户端连接（`tls_force`，默认开启；frpc 侧恒生成 `transport.tls.enable = true`）。
  - 接入令牌：生成/重新生成 Token（仅显示一次）；状态只显示 `token_configured`/`token_masked`。
  - frpc 对外接入地址：可添加/移除多行，每行含启用勾选、可选名称、主机名/IP、端口；行级与字段级错误内联显示；草稿同步已生效配置，编辑后标 dirty。
  - 操作：保存草稿 / 还原草稿 / 校验并应用（未运行时可选「应用后立即启动 frps」；运行时应用会确认重启）；启动失败时提供「恢复上次可用配置并启动」确认。失败横幅不显示内部 IPC 错误码前缀，保留字段级定位与底层原因；操作错误与 `last_error`（frps 最近错误）相同原因合并为单条提示，额外原因以「最近错误」补充。运行中应用新配置时若接入监听端口已被占用，`frp.apply` 返回 `field: "listen_port"`，桌面端在「接入监听端口」字段下内联显示原因，同时保留旧生效配置与新草稿供恢复。

### 桌面端 IPC 方法（`frp.*`）

均返回 `{"state": StateView}`（`frp.generate_token` 额外返回一次性 `token`）；业务错误通过 IPC 错误对象返回，包含 `field`（如 `listen_host`、`listen_port`、`allowed_ports`、`external_addresses[0].host`、`token`）供界面定位。

| 方法 | 参数 | 说明 |
| --- | --- | --- |
| `frp.get` | `{}` | 读取当前状态（不触发刷新快照） |
| `frp.refresh` | `{}` | 刷新状态/admin 快照并返回 |
| `frp.save_draft` | 草稿字段（`listen_host`、`listen_port`、`proxy_bind_host`、`tls_force`、`allowed_ports`、`http_port`、`https_port`、`external_addresses`） | 校验并保存草稿；不重启 frps |
| `frp.discard_draft` | `{}` | 草稿恢复为已生效配置 |
| `frp.generate_token` | `{}` | 生成 `egofrp_…` 接入 Token，写入草稿并持久化；仅本次响应返回明文 |
| `frp.apply` | 草稿字段（或 `{"draft": ...}` / `{}` 使用当前草稿）+ `start: bool` | 校验并应用草稿；运行中则重启，`start` 控制未运行时应用后是否启动 |
| `frp.start` / `frp.stop` / `frp.restart` | `{}` | 启动/停止/重启内嵌 frps |
| `frp.restore_and_start` | `{}` | 回滚到上次可用配置并启动 |

`state` 关键字段：`status`、`running`、`dirty`、`applied`、`draft`（均为不含 token 的 `PublicConfig`，带 `token_configured` 与启用的 `external_addresses`）、`token_configured`、`token_masked`、`version`、`started_at`、`last_error`、`snapshot_at`、`stale`、`snapshot_error`、`proxies[]`、`clients[]`、`metrics`、`events[]`。事件 `frp.updated` 仅携带安全摘要/计数。

## 3. MCP 工具 `frp_access_info`

- 核心工具，Scope `read`（默认 Key 可见），无参数（`{}`）；基于**已生效配置**返回，不含草稿。
- 返回示例（有 `frp_credentials` 时）：

```json
{
  "ok": true,
  "frps_status": "running",
  "frps_running": true,
  "frps_version": "0.72.1",
  "address_count": 2,
  "listen_host": "127.0.0.1",
  "listen_port": 7000,
  "access_addresses": [
    {"id": "addr-...", "label": "主入口", "host": "frp.example.com", "port": 7000, "address": "frp.example.com:7000"}
  ],
  "auth": {"method": "token", "token": "egofrp_..."},
  "tls": {"enabled": true, "force": true},
  "proxy_bind_host": "127.0.0.1",
  "allowed_ports": "6000-6100",
  "http_port": 0,
  "https_port": 0,
  "credential_access": true,
  "token_restricted": false,
  "token_configured": true,
  "frpc": {
    "auth_method": "token",
    "auth_token": "egofrp_...",
    "tls_enable": true,
    "configs": [
      {
        "address_id": "addr-...",
        "label": "主入口",
        "server_addr": "frp.example.com",
        "server_port": 7000,
        "auth_method": "token",
        "auth_token": "egofrp_...",
        "tls_enable": true,
        "config_toml": "serverAddr = \"frp.example.com\"\nserverPort = 7000\nauth.method = \"token\"\nauth.token = \"egofrp_...\"\ntransport.tls.enable = true\n"
      }
    ]
  }
}
```

- **凭据隔离**：Key 未授予 `frp_credentials` 时，`auth.token`/`frpc.auth_token`/`configs[].auth_token` 为 `null`，`config_toml` 中 `auth.token = "<restricted>"`，`credential_access=false`、`token_restricted=true`；其余公开参数（所有启用接入地址与端口、监听/代理/端口范围/HTTP(S) 入口、认证方式、TLS 是否强制等）仍完整返回。handler 每次调用重新读取最新 Key 权限，撤销 `frp_credentials` 或 Key 后立即生效。
- 未应用配置：`ok=false`、`code=frp_not_configured`；已应用但没有启用接入地址/未强制 TLS/未配置 Token 时通过 `warnings[]` 提示。
- 审计：参数与结果摘要仅保存安全标量（不保存地址列表、Token 或生成配置）；`egofrp_…` 模式在参数、错误、事件、日志中统一脱敏为 `egofrp_<redacted>`。

## 4. 配置校验与安全约束

- `listen_host`/`proxy_bind_host` 必须为本机可绑定的明确 IP（通配地址拒绝）；端口 1..65535；`http_port`/`https_port` 可为 0（关闭），非 0 时参与端口冲突检查；`allowed_ports` 规范化后合法且不为空才能应用。
- 外部接入地址：主机不能为空、必须是合法主机名/IP（不含协议与路径）、端口 1..65535、名称不超过 80 字符；应用时检查启用地址不与 frps 监听端口冲突并检查端口占用。
- frps admin API 仅绑定回环临时端口，不对外暴露；Token 仅存于 sidecar 数据库配置，桌面 IPC `PublicConfig` 与事件仅暴露配置状态/脱敏值；frpc 配置始终生成 `transport.tls.enable = true`，frps 默认 `tls_force=true`。

## 5. 验证

- Go 单测/集成：`internal/frp`（配置校验、多外部地址、Token 生成/脱敏、真实内嵌 frps + frpc TCP 代理、同主机未配置 clientID 双 frpc 断开后的客户端/代理归属回归 `TestEmbeddedFrpsSameHostClientsWithoutClientID`、运行中应用占用监听端口返回 `field=listen_port` 与旧配置恢复/错误原因去重回归 `TestRestoreAndStartAfterFailedApply`、离线代理记录与重启清理、恢复上次可用配置、admin 快照）、`internal/app`（IPC `frp.*` 全链路与字段错误、状态无明文 Token、`frp.updated` 事件脱敏）、`internal/audit`（`egofrp_` 参数/错误/结果摘要脱敏与白名单）、`internal/tools` 与 `internal/mcpapi`/`internal/policy`（19 核心/23 总工具、`frp_credentials` 授权/撤销、默认 Key 返回 `null`/`<restricted>`、授权 Key 返回完整配置）。
- Rust：`desktop/src/model/frp.rs` 单测（状态解析与标签、表单/外部地址校验字段定位、Token 仅保留一次不持久化、多地址编辑与错误匹配）；`desktop/src/model/app.rs` 请求构造/应用/后台刷新/一次性 Token 迟到响应与页面自动刷新/失败提示/去重回归；`desktop/tests/real_sidecar_workspaces.rs` 启动真实 `bin/egomcp` 跑通 `frp.get/save_draft/generate_token/apply(start)/stop`、状态无明文 Token、本地与服务端字段级端口冲突，并覆盖运行中应用占用接入监听端口返回 `field=listen_port`、单条去重错误提示及 `frp.restore_and_start` 恢复旧配置；`scripts/ui-theme-acceptance.py` 的 `run_notification_layout_regression` 与 `run_auto_refresh_and_screenshot` 验证浮动通知、窄窗/多条通知下 Token 提示、错误横幅与指标可读，以及隧穿页进入读取、定时静默刷新、草稿保留、按钮移除、离页停轮询与失败提示；`cargo check --all-targets`、`cargo check --features acceptance --all-targets` 与 `cargo test`。
- 手动验收见 `docs/desktop-management.md` 的「内网穿透」清单。