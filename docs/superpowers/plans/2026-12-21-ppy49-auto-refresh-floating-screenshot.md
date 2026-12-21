# PPY-49 通知浮动样式、页面自动刷新与截图预览修复 Implementation Plan

**Goal:** 恢复右上角浮动通知，为内网穿透与活动历史页加入页面内自动刷新并移除手动刷新入口，同时修复截图预览缺失时的重复报错并保留已加载预览。

**Architecture:** 复用 `AppModel` 的事件后台刷新与请求构造器；由 1.5s 状态循环按当前工作区生成页面轮询，进入页面时触发一次后台读取，离开页面即停止；通过模型级 pending 标记合并重复后台刷新。后台连续失败计数转为页面状态提示，成功/切换页面后清零。截图错误改为 `AuditState` 的按记录内联错误，不再触发全局通知或页面横幅。

**Tech Stack:** Go sidecar + Rust GPUI desktop + Python offscreen acceptance.

**Spec:** PPY-49 Athena comment `01a298e5-ebf4-713a-bc45-b28f7faf53bf` + peer screenshot follow-up (2026-12-21).

## Global Constraints
- Token never appears in logs/activity/events/status; existing redaction unchanged.
- Background refreshes never pop success notifications or overwrite user feedback.
- Keep bell button, unread badge and message center drawer unchanged.
- Remove only header/record manual refresh controls listed in the issue; keep in-page FRP 「服务端配置」 tab.
- Page polls stop after leaving the page; no duplicate requests with event refresh.
- Missing screenshots show inline in the matching record and keep other row actions; opened preview survives auto refresh.

## Tasks
1. **Floating notifications** (`desktop/src/app.rs`, `desktop/src/views/notifications.rs`): move toasts back to root after content/filter overlay, restore absolute top 74/right 18/width 340 and card padding; keep controls recorded for acceptance; rewrite F-02 acceptance tests for floating layout + drawer interaction.
2. **Model auto refresh** (`desktop/src/model/app.rs`, `desktop/src/model/audit.rs`):
   - workspace enter requests + workspace-scoped poll in `overview_poll_requests` (Tunnel: background `frp.get`; History: background `AuditRefresh`+`AuditStats`+`SessionsList`+`ApprovalsList` every 4th tick ~6s).
   - `issue_auto_refresh_request`/pending map dedupe event+poll+enter paths.
   - `AutoRefreshState` consecutive failure counters/hints (threshold 2) updated only for background page refreshes; render `frp-auto-refresh-hint` and `history-auto-refresh-hint`; reset on workspace change/success.
   - Tests: enter requests, poll cadence, leave stops, event/poll dedupe, draft preservation, selection/expanded preservation, failure hint, preview preservation.
3. **Views/actions** (`desktop/src/views/shell.rs`, `history.rs`, `frp.rs`, `app.rs`): remove `frp-refresh`, `frp-header-config`, `sessions-refresh`, `audit-refresh`, `audit-stats-refresh`; render hints; wire enter requests in `select_workspace`/`open_session`/`view_history_audit`; status loop uses auto-refresh dispatch.
4. **Screenshot preview fix** (`desktop/src/model/audit.rs`, `desktop/src/model/app.rs`, `desktop/src/views/history.rs`, `desktop/src/views/session_detail.rs`): `ScreenshotError {id,message}`, `AuditState.screenshot_error`; `screenshots.get` errors set inline error with friendly `screenshot_not_found` copy and no notification/banner; render in matching row only; retry/other actions kept; preview match by exact screenshot_id and persists across refresh.
5. **Acceptance + integration** (`desktop/src/acceptance.rs`, `scripts/ui-theme-acceptance.py`, `desktop/tests/real_sidecar_workspaces.rs`): add fixture `poll` command + error `respond`; update removed-button assertions; add auto-refresh/poll-stop/dedupe/failure-hint/floating-drawer/screenshot available-missing-preview-retained tests; real sidecar persistent screenshot available refresh missing-original regression.
6. **Docs/verification/delivery**: update `docs/desktop-management.md`; run Go tests, cargo tests/check, acceptance; commit/push, open PR linked PPY-49, reply.