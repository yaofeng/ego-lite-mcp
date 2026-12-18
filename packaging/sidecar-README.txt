EgoLite MCP Go sidecar 内部测试暂存包（0.1.0-internal.2，未签名）
================================================================

本目录/压缩包由 Linux/CI 交叉构建，仅包含 Go sidecar 与冒烟工具：
  egomcp (or egomcp.exe)     Streamable HTTP MCP + 本地 IPC 服务
  egosmoke (or egosmoke.exe) 无外部依赖冒烟工具
  README.txt

完整桌面包（EgoLiteMCP.app / EgoLiteMCP.exe + GPUI 桌面端）需在对应原生平台构建：
  macOS:   scripts/package-internal.sh --all-arches      # 生成 .app/.zip/.dmg 并校验
  Windows: powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1

冒烟：
  macOS/Linux:  ./egosmoke -ego-browser /path/to/ego-browser
  Windows:      .\egosmoke.exe -ego-browser C:\path\to\ego-browser.exe
  测试替身:     构建 ./testdata/fakeego 后传给 -ego-browser（仅内部验证）

此包为未签名内部测试构建，不对外分发。
