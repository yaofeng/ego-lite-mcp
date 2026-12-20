# EgoLite MCP App Icon Assets

The confirmed **方案 2 — Remote Window / 远程之窗** icon combines Ego-Lite's official triple-lens mark with a remote endpoint ring inside a full-bleed browser window tile.

## Source of truth

| File | Use |
| --- | --- |
| `design/app-icon.svg` | 1024×1024 master with transparent outer padding (tile `x/y=76..948`, radius `204`) — used for the macOS `.icns`. |
| `design/app-icon-fullbleed.svg` | Same artwork cropped to `viewBox="76 76 872 872"` — used for Windows `.ico`, the sidebar PNG and the tray PNG. |
| `design/icon-proposals/` | The five review proposals and board kept for history (02 was selected and revised). |

## Generated assets checked into the repository

| File | Contents |
| --- | --- |
| `packaging/icons/EgoLiteMCP.icns` | macOS icon container (`icns`) with PNG chunks: `icp4` 16, `icp5` 32, `icp6` 64, `ic07` 128, `ic08` 256, `ic09` 512, `ic10` 1024, `ic11` 32, `ic12` 64, `ic13` 256, `ic14` 512. Rendered from the padded master. |
| `packaging/icons/EgoLiteMCP.ico` | Windows icon container with 9 PNG-compressed frames: 16, 20, 24, 32, 40, 48, 64, 128, 256. Rendered from the full-bleed crop. |
| `packaging/icons/EgoLiteMCP-1024.png` | 1024×1024 full-bleed preview/export. |
| `desktop/assets/app-icon-128.png` | 128×128 full-bleed PNG embedded via `include_bytes!` for the sidebar brand mark (shown at 32 px logical, crisp at 2x+). |
| `desktop/assets/tray-icon-32.png` | 32×32 full-bleed PNG embedded for the native tray icon. |

## Wiring

- **macOS app bundle**: `packaging/macos/Info.plist` declares `CFBundleIconFile = EgoLiteMCP`; `scripts/build-macos.sh` copies `packaging/icons/EgoLiteMCP.icns` to `Contents/Resources/EgoLiteMCP.icns`. `scripts/package-internal.sh` also stages the icon in its Linux `.app` layout check, and `scripts/smoke-sidecar.sh` / `scripts/verify-platform.sh` statically require the plist key and valid `icns` magic.
- **Windows executable**: `desktop/build.rs` compiles `packaging/icons/EgoLiteMCP.ico` into a resource script and links it into `EgoLiteMCP.exe` via `embed-resource` when building for a Windows target (native Windows `rc.exe`, or `llvm-rc` when cross-checking on Linux).
- **Sidebar top-left brand mark**: `desktop/src/views/shell.rs` renders `brand::sidebar_icon_image()` at 32 px, replacing the old gradient `E` tile. The image is decoded once from the embedded PNG (`desktop/src/brand.rs`), so it works in light/dark themes and in the offscreen acceptance driver without an asset source.
- **Tray icon**: `desktop/src/app.rs::build_tray_icon` decodes `brand::tray_icon_rgba()` (32×32 PNG) and passes the RGBA buffer to `tray_icon::Icon::from_rgba`, replacing the previous hand-painted blue circle `E`.

## Verification

- `cargo test --manifest-path desktop/Cargo.toml` — includes `brand::tests` checking embedded PNG dimensions and the `icns`/`ico` magic/header plus source presence.
- `scripts/test-package-scripts.sh` — includes a regression that an `.app` missing `EgoLiteMCP.icns` fails smoke static validation.
- `cargo check --manifest-path desktop/Cargo.toml --target x86_64-pc-windows-msvc` — compiles the resource step (real `llvm-rc` produces `MSVC .res` linked via `cargo:rustc-link-arg-bins`).
