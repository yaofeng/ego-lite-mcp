# EgoLite MCP — App Icon Proposals (SVG)

5 icon concepts combining the **Ego-Lite browser mark** with **Remote** access, prepared for review before wiring the chosen one into the desktop app and sidebar.

> **Selected & implemented**: **方案 2 — Remote Window / 远程之窗（调整版）**. The user approved the revised version (window enlarged to the whole icon, remote ring inside the window's bottom-right corner) on 2026-12-20. Final sources live at `design/app-icon.svg` (macOS padded) and `design/app-icon-fullbleed.svg` (UI/Windows crop); packaged assets and wiring are described in `packaging/icons/README.md`. This folder keeps all five proposals and the board for history.

## Reference used

- Ego-Lite's official web mark (`https://www.egolite.ai/favicon.svg`, same mark as `ego.app/icon.svg`): a large circular lens, a middle crescent lens and a thin vertical lens with crisp gaps between them.
- Ego-Lite brand blue: `#204493` (light mode) / `#cfe2ff` (dark mode), with the blue-to-teal accent pair already used by the desktop theme (`#2563eb` → `#0f766e`).
- All five proposals reuse the official lens path geometry so the family link stays unmistakable at 24–32 px.

## Canvas & construction

- Canvas: `1024 × 1024`, transparent outside the rounded tile.
- Tile: `x=76..948`, `y=76..948`, corner radius `204` (macOS-style icon grid).
- Pure SVG 1.1-compatible shapes and gradients (no external images, no fonts); preview PNGs were rendered with `@resvg/resvg-js`.

## The 5 proposals

| # | Name | File | Remote cue |
|---|------|------|------------|
| 01 | **Signal Lens / 信号之镜** | `proposal-1-signal-lens.svg` | The right lens of the Ego-Lite mark emits three broadcast arcs. Deep blue tile with white mark; strongest at tiny sizes. |
| 02 | **Remote Window / 远程之窗** | `proposal-2-remote-window.svg` | Full-bleed browser window tile (the rounded icon outline is the window), white Ego-Lite mark inside, remote endpoint ring placed inside the window's bottom-right corner. |
| 03 | **Twin Bridge / 双端桥接** | `proposal-3-twin-bridge.svg` | Ego-Lite mark on the local side, a terminal node on the remote side, bidirectional arrows between them. Blue→teal gradient echoes the dark UI accent. |
| 04 | **Orbit Reach / 轨道接入** | `proposal-4-orbit-reach.svg` | Ego-Lite mark encircled by a satellite orbit with a glowing remote node; conveys "reachable from anywhere". |
| 05 | **Glass Prism / 玻璃透镜·流式光束** | `proposal-5-glass-prism.svg` | Iridescent dark glass lenses in the spirit of Ego-Lite's glass logo; an incoming stream refracts into three remote streams (Streamable HTTP). |

Preview: `icon-proposals-board.png` shows all five at 320 / 64 / 32 / 24 px. Per-proposal 1024 px PNGs are in `previews/`.

## Implementation status (done)

1. Exported the chosen SVG to macOS `EgoLiteMCP.icns` and Windows `EgoLiteMCP.ico`, wired into `packaging/macos/Info.plist`, `scripts/build-macos.sh` and `desktop/build.rs`.
2. Replaced the sidebar brand tile in `desktop/src/views/shell.rs` with the embedded 32 px full-color icon (`desktop/src/brand.rs`).
3. Replaced the generated tray icon in `desktop/src/app.rs` with the same confirmed mark via `brand::tray_icon_rgba()`.
4. Added asset/packaging checks in `brand::tests`, `scripts/smoke-sidecar.sh`, `scripts/test-package-scripts.sh` and `scripts/verify-platform.sh`.

See `packaging/icons/README.md` for the asset table, wiring and verification commands.
