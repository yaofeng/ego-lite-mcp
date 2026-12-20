# 远程接入部署指南（Streamable HTTP / MCP）

EgoLite MCP 的 Go sidecar 在本机提供 Streamable HTTP MCP 端点：`http://<listen_host>:<listen_port>/mcp`。
默认监听 `127.0.0.1:38471`，协议支持 MCP `2026-07-28`（无状态，必须携带 `Mcp-Method` 与 tools/call 的 `Mcp-Name`、`_meta` 协议版本/能力）以及旧版有状态 `2025-11-25` / `2025-06-18` / `2025-03-26`（`Mcp-Session-Id`）。管理端的“监听与数据”工作区可修改监听地址、端口、网络模式、Host/Origin 白名单与数据策略，保存后下一次请求立即生效；绑定失败（如端口被占用）返回 `listen_failed` 并保留旧监听。

## 1. 网络模式与选择

| network_mode | 允许监听地址 | 传输 | 风险等级 | 使用建议 |
| --- | --- | --- | --- | --- |
| `loopback`（默认） | 仅回环 IP（`127.0.0.1` / `::1`） | HTTP | 提示（低） | 仅本机客户端（Codex/Claude Code 同机）或配合本机 HTTPS 反向代理 |
| `reverse_proxy` | 必须回环 IP | HTTP（由代理提供 HTTPS） | 注意（中） | 推荐远程接入方式：本机 nginx/Caddy 终止 TLS，远程仅访问代理 |
| `vpn` | 非回环 IP 或回环 | 明文 HTTP | 注意（中） | 仅在可信 VPN/内网使用；用防火墙限制来源；生产优先再加 TLS 代理 |
| `dev_plaintext` | 非回环需要显式 `dev_allow_plaintext_remote=true` | 明文 HTTP | 高风险 | 仅开发测试；局域网内任何可达设备都可能访问；禁止生产使用 |

- 回环监听始终允许；`reverse_proxy` 配非回环地址会被拒（`reverse_proxy_requires_loopback`）。
- 非回环 `dev_plaintext` 未勾选 `dev_allow_plaintext_remote` 会被拒（`plaintext_remote_forbidden`）。
- 服务不内置 TLS。远程跨主机访问必须经 VPN 或 HTTPS 反向代理；不要在公网直接暴露明文 HTTP。
- Host/Origin 校验：`Host` 白名单由监听地址、`127.0.0.1`/`localhost`/`[::1]`（同端口）及 `allowed_hosts` 组成；带 `Origin` 的浏览器请求必须匹配 `allowed_origins`，否则 403。反向代理域名应加入 `allowed_hosts`（必要时配置 `allowed_origins`）。
- 请求体上限默认 1 MiB（`max_request_body_bytes`），与反向代理 `client_max_body_size` 保持一致。
- **外部接入 URL（`external_url`）**：`reverse_proxy` 模式保存时必填 HTTPS `external_url`（如 `https://mcp.example.internal/mcp`），用于向客户端展示实际可复制 URL；该字段持久化在设置中。其他模式可选填，填了优先作为客户端接入 URL；监听 `0.0.0.0` / `::` 且未填写时，接入 URL 为空（不再显示伪造的 `127.0.0.1`），界面提示「未设置可复制的外部接入 URL」。`settings.get`/`settings.update`/`system.status` 同时返回 `url`（客户端接入）与 `local_url`（sidecar 本机绑定地址）。旧版已保存的 `reverse_proxy` 配置缺少 `external_url` 时仍可启动，界面显示待补充状态，保存更新时需补全。

## 2. 本机 HTTPS 反向代理（推荐）

监听保持 `127.0.0.1:38471`，网络模式设为 `reverse_proxy`（或 `loopback`）。代理必须：

- 终止 TLS；
- 使用 HTTP/1.1 转发到回环 sidecar；
- 转发 `Authorization`、`MCP-Protocol-Version`、`Mcp-Method`、`Mcp-Name`、`Mcp-Session-Id`、`Content-Type`、`Accept`；
- 关闭 SSE/流式响应缓冲：`proxy_buffering off` / `X-Accel-Buffering: no`；
- 请求体上限 `client_max_body_size 1m`（或与 `max_request_body_bytes` 一致）；
- 读写超时 ≥120s（长工具调用/下载/等待可能接近 120s）。

### nginx 示例

```nginx
server {
    listen 443 ssl;
    http2 on;
    server_name mcp.example.internal;

    ssl_certificate     /etc/nginx/tls/mcp.crt;
    ssl_certificate_key /etc/nginx/tls/mcp.key;

    client_max_body_size 1m;

    location /mcp {
        proxy_pass http://127.0.0.1:38471;
        proxy_http_version 1.1;

        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        # 必须转发认证与 MCP 协议头（下划线/短横线名称按原样透传）
        proxy_set_header Authorization $http_authorization;
        proxy_set_header MCP-Protocol-Version $http_mcp_protocol_version;
        proxy_set_header Mcp-Method $http_mcp_method;
        proxy_set_header Mcp-Name $http_mcp_name;
        proxy_set_header Mcp-Session-Id $http_mcp_session_id;
        proxy_set_header Origin $http_origin;

        # SSE / Streamable HTTP：禁止缓冲
        proxy_buffering off;
        proxy_cache off;
        proxy_request_buffering off;
        add_header X-Accel-Buffering no;

        proxy_connect_timeout 10s;
        proxy_send_timeout 180s;
        proxy_read_timeout 180s;
    }
}
```

如 sidecar 配置了 `allowed_hosts`，请加入 `mcp.example.internal`；浏览器式客户端带 `Origin: https://mcp.example.internal` 时同时加入 `allowed_origins`。

### Caddy 示例

```caddy
mcp.example.internal {
    tls /etc/caddy/tls/mcp.crt /etc/caddy/tls/mcp.key

    reverse_proxy 127.0.0.1:38471 {
        transport http {
            versions 1.1
            read_timeout 180s
            write_timeout 180s
        }
        # 默认透传所有请求头（含 Authorization / MCP-* / Mcp-*）
        header_up Host {host}
    }
}
```

Caddy 默认不缓冲流式响应；如需显式控制可在 `reverse_proxy` 内加 `flush_interval -1`。请求体大小可在全局/站点 `request_body { max_size 1MB }` 限制。

注意：`Mcp-Method` 等头名在 nginx 变量中为 `$http_mcp_method`（nginx 将请求头名小写并把 `-` 转为 `_`）；请在实际代理上抓包/日志确认未被丢弃（本机验收可用 `curl -v` 或 MCP 客户端连接验证）。

## 3. VPN / 内网模式

- 将 `network_mode=vpn`，监听地址设为 VPN 网卡 IP（如 `10.8.0.5`）或回环 + 代理；仅在 VPN 内可达。
- 防火墙/安全组只允许受信子网访问该端口；仍建议在 VPN 上叠加 HTTPS 反向代理或 SSH 隧道。
- 明文 HTTP 会暴露 Bearer Token 与工具内容于网络路径；非受信网络禁止使用。

## 4. dev_plaintext（仅开发测试）

- 必须显式设置 `dev_allow_plaintext_remote=true`，且仅用于隔离测试网络。
- 管理端会显示“高风险：局域网明文开发模式”红色风险提示。
- 任何能访问该地址的设备都可尝试连接；请用临时 Key、用完立即撤销，不要在该模式使用真实账号/敏感页面。

## 5. 客户端连接要点

- URL：`https://<proxy-host>/mcp`（或本机 `http://127.0.0.1:38471/mcp`）。
- 认证：`Authorization: Bearer <token>`（token 仅在 `keys.create`/`keys.rotate` 返回一次）。
- MCP `2026-07-28` 无状态请求需要 `MCP-Protocol-Version: 2026-07-28`、`Mcp-Method` 请求头、`tools/call` 的 `Mcp-Name`，以及 `params._meta` 中的 `io.modelcontextprotocol/protocolVersion` 与 `io.modelcontextprotocol/clientCapabilities`。主流 MCP SDK/客户端会自动填充；手工调试请按 `cmd/egosmoke` 的方式携带。
- 健康检查/状态：管理端概览或本地 IPC `system.status` / `system.doctor`；`egomcp --version`。
- 若需要跨主机访问用户机器上的桌面端，请保持桌面端常驻托盘并确认 sidecar 监听/代理存活；退出应用或系统睡眠会中断服务。


## 6. 实测记录与远程缺口（2026-12-18，Intel Mac）

- 回环 HTTPS 反向代理实测通过：自签 CA/服务器证书（SAN 含 `localhost`、`mcp.localhost`、`127.0.0.1`）；sidecar 设置 `network_mode=reverse_proxy`、`allowed_hosts=["localhost","mcp.localhost"]`、`allowed_origins` 含对应 `https://...:<port>`；`curl --cacert` 调 `tools/list` 200（18 工具）；Python MCP over HTTPS 完成 `session_create → navigate → extract → session_close`，审计为 `stateless/2026-07-28/success`；坏 Host 403 `host_not_allowed`、坏 Origin 403 `origin_not_allowed`、允许 Origin 200。
- 真实跨主机/VPN 尚未覆盖（本机只能验证回环代理）：请按两台主机复测——主机 A 配真实域名 `allowed_hosts/allowed_origins` 并启 TLS 代理；主机 B 经 VPN/局域网访问，重跑会话链、错误 Key/坏 Host/坏 Origin/暂停负向与审计 `remote_addr`/协议字段核对。
- 域名越权：`0.1.0-internal.2` 在导航（含 302）、新标签、批量导航、延迟跳转后的每次读取前均复核标签 URL；一旦越域当次返回 `domain_not_allowed` 并进入 `domain_blocked`，后续读取在调用运行时前被拒（无页面内容返回），仅 `session_close` 可用。
