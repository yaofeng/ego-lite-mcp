EgoLite MCP 内部测试包（macOS，0.1.0-internal.2，未签名）
==========================================================

包内容：
  EgoLiteMCP.app/Contents/MacOS/EgoLiteMCP        GPUI 桌面管理端
  EgoLiteMCP.app/Contents/Resources/egomcp       内嵌 Go sidecar
  EgoLiteMCP.app/Contents/Resources/egosmoke     自检冒烟工具
  EgoLiteMCP.app/Contents/Info.plist             应用元数据（LSMinimumSystemVersion 13.0）
  EgoLiteMCP.app/Contents/Resources/README.txt   本文件

安装与启动（从安装目录启动）：
  1. 解压后将 EgoLiteMCP.app 拖入 /Applications（或任意目录）。
  2. 确保本机已启动/登录 ego-lite 浏览器，且 ego-browser 位于：
       - 环境变量 EGOMCP_EGO_BROWSER_PATH 指向的路径；或
       - PATH（终端启动时）；或常见安装位置（/Applications 下的 ego-browser/Ego Lite/EgoLite 等 .app 的
         Contents/MacOS/ego-browser、/usr/local/bin、/opt/homebrew/bin、~/.local/bin、~/.nvm/versions/node/*/bin）。
     Finder 启动时 PATH 不包含 shell 配置，若自动定位失败（概览/Doctor 提示未配置/未找到），可执行：
       launchctl setenv EGOMCP_EGO_BROWSER_PATH "/path/to/ego-browser"
     然后重新打开应用（或使用 scripts/smoke-sidecar.sh 验证解析结果）。
  3. 桌面端自动从 Contents/Resources/egomcp 启动内嵌 Go sidecar；可在终端运行
       /Applications/EgoLiteMCP.app/Contents/MacOS/EgoLiteMCP --print-resolution
     查看 sidecar_program / ego_browser 自动定位结果（不打开窗口）。

未签名说明（仅限内部测试）：
  本包未使用 Developer ID 签名，也未公证。首次启动若被 Gatekeeper 拦截，可右键“打开”，或仅对内部测试机执行：
       xattr -dr com.apple.quarantine /Applications/EgoLiteMCP.app
  不要将未签名包对外分发或标记为正式版。

冒烟自检：
  /Applications/EgoLiteMCP.app/Contents/Resources/egosmoke -ego-browser "/path/to/ego-browser"
  # 或（验证复制到独立安装目录后的解析与 sidecar 启动）：
  scripts/smoke-sidecar.sh --app /Applications/EgoLiteMCP.app --ego-browser "/path/to/ego-browser"

最低系统策略：Info.plist 声明 macOS 13.0；当前仅在 macOS 26.3.1（Intel x86_64）验证，
旧系统版本由 Task 21 实测后更新文档。
