EgoLite MCP 桌面管理端（Windows x64，内部未签名测试包 0.1.0-internal.1）
====================================================================

目录内容：
  EgoLiteMCP.exe    GPUI 桌面管理端（自动定位同目录 egomcp.exe）
  egomcp.exe        Go sidecar（MCP Streamable HTTP + 本地 IPC）
  egosmoke.exe      自检冒烟工具（无 curl 依赖）
  README.txt        本文件

启动：
  1. 先启动并登录本机 ego-lite 浏览器（ego-browser 在 PATH 中或放到本目录）。
  2. 双击 EgoLiteMCP.exe。若未自动找到 ego-browser，可设置环境变量：
       setx EGOMCP_EGO_BROWSER_PATH "C:\path\to\ego-browser.exe"
     或在 GUI“监听与数据”/设置中填写 ego_browser_path 后保存（下次启动生效）。
  3. 关闭窗口后应用驻留系统托盘；托盘菜单“显示窗口”重新打开，“退出”停止 sidecar。

未签名说明（仅限内部测试）：
  本包未做 Authenticode 签名。Windows SmartScreen 可能提示“已保护你的电脑”，
  内部测试时可点击“更多信息 → 仍要运行”，或先执行：
       Unblock-File .\EgoLiteMCP.exe
       Unblock-File .\egomcp.exe
       Unblock-File .\egosmoke.exe
  不要将未签名包对外分发。

冒烟自检：
       .\egosmoke.exe
  或使用 scripts\smoke-sidecar.ps1 / smoke-sidecar.sh 验证安装目录内嵌 sidecar。
  如需测试替身：构建 bin\fakeego.exe 后运行
       .\egosmoke.exe -ego-browser .\fakeego.exe
