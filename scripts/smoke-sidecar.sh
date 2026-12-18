#!/usr/bin/env bash
# Verify an installed EgoLite MCP package or staging directory:
#  - copies the package to an isolated install directory (relocatability),
#  - verifies the desktop binary resolves the embedded egomcp and local
#    ego-browser (`EgoLiteMCP --print-resolution`),
#  - runs the dependency-free egosmoke (sidecar start, IPC key create,
#    Streamable HTTP /mcp tools/list + tools/call, revoke, clean shutdown).
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
MODE=""
APP=""
DIR=""
EGO="${EGOMCP_EGO_BROWSER:-}"
SIDECAR_ONLY=0
KEEP=0

while [ $# -gt 0 ]; do
  case "$1" in
    --app) APP="$2"; MODE="app"; shift 2 ;;
    --dir) DIR="$2"; MODE="dir"; shift 2 ;;
    --ego-browser) EGO="$2"; shift 2 ;;
    --sidecar-only) SIDECAR_ONLY=1; shift ;;
    --keep) KEEP=1; shift ;;
    -h|--help)
      echo "usage: scripts/smoke-sidecar.sh [--app <EgoLiteMCP.app> | --dir <package-dir>] [--ego-browser <path>] [--sidecar-only] [--keep]"
      exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [ -z "$MODE" ]; then
  if [ -x "$ROOT/bin/egomcp" ] && [ -x "$ROOT/bin/egosmoke" ]; then
    MODE="dir"; DIR="$ROOT/bin"
  else
    echo "smoke-sidecar: build bin/egomcp and bin/egosmoke first, or pass --app/--dir" >&2
    exit 2
  fi
fi

TMP=$(mktemp -d "${TMPDIR:-/tmp}/egomcp-smoke-install.XXXXXX")
cleanup() {
  if [ "$KEEP" -eq 1 ]; then
    echo "kept install copy: $TMP"
  else
    rm -rf "$TMP"
  fi
}
trap cleanup EXIT

if [ "$MODE" = "app" ]; then
  if [ ! -d "$APP" ]; then
    echo "FAIL: app bundle not found: $APP" >&2; exit 1
  fi
  cp -R "$APP" "$TMP/EgoLiteMCP.app"
  APP="$TMP/EgoLiteMCP.app"
  GUI="$APP/Contents/MacOS/EgoLiteMCP"
  SIDECAR="$APP/Contents/Resources/egomcp"
  SMOKE="$APP/Contents/Resources/egosmoke"
  if [ "$SIDECAR_ONLY" -eq 0 ] && [ ! -x "$GUI" ]; then
    echo "FAIL: desktop executable missing/not executable: $GUI" >&2; exit 1
  fi
  if [ ! -f "$APP/Contents/Info.plist" ] || [ ! -f "$APP/Contents/Resources/README.txt" ]; then
    echo "FAIL: app bundle missing Info.plist or README.txt" >&2; exit 1
  fi
  EXPECT_GUI_SIDECAR="$APP/Contents/Resources/egomcp"
  EXPECT_RELATIVE="$APP/Contents/Resources"
else
  if [ ! -d "$DIR" ]; then
    echo "FAIL: package directory not found: $DIR" >&2; exit 1
  fi
  cp -R "$DIR" "$TMP/pkg"
  DIR="$TMP/pkg"
  find_exe() {
    for name in "$@"; do
      if [ -f "$DIR/$name" ]; then echo "$DIR/$name"; return 0; fi
    done
    return 1
  }
  GUI="$(find_exe EgoLiteMCP EgoLiteMCP.exe || true)"
  SIDECAR="$(find_exe egomcp egomcp.exe || true)"
  SMOKE="$(find_exe egosmoke egosmoke.exe || true)"
  if [ -z "$SIDECAR" ] || [ -z "$SMOKE" ]; then
    echo "FAIL: package missing egomcp/egosmoke in $DIR" >&2; exit 1
  fi
  EXPECT_GUI_SIDECAR="$SIDECAR"
  EXPECT_RELATIVE="$DIR"
fi

if [ ! -x "$SIDECAR" ]; then
  chmod +x "$SIDECAR" 2>/dev/null || true
fi
if [ ! -x "$SMOKE" ]; then
  chmod +x "$SMOKE" 2>/dev/null || true
fi

# Resolve ego-browser fixture: explicit flag/env -> PATH -> repo fakeego test double.
if [ -z "$EGO" ] && [ -n "${EGOMCP_EGO_BROWSER_PATH:-}" ]; then
  EGO="$EGOMCP_EGO_BROWSER_PATH"
fi
if [ -z "$EGO" ]; then
  if EGO=$(command -v ego-browser 2>/dev/null); then :; else EGO=""; fi
fi
if [ -z "$EGO" ]; then
  if [ -x "$ROOT/bin/fakeego" ]; then
    EGO="$ROOT/bin/fakeego"
    echo "note: local ego-browser not found; using test double $EGO for smoke"
  else
    echo "FAIL: ego-browser not found; pass --ego-browser PATH (or set EGOMCP_EGO_BROWSER_PATH)" >&2
    exit 1
  fi
fi
if [ ! -e "$EGO" ]; then
  echo "FAIL: ego-browser path does not exist: $EGO" >&2; exit 1
fi

echo "== install copy: $TMP =="
echo "sidecar: $SIDECAR"
echo "smoke:   $SMOKE"
echo "ego:     $EGO"

# Verify desktop binary resolution from the relocated install directory.
if [ "$SIDECAR_ONLY" -eq 0 ] && [ -n "${GUI:-}" ] && [ -f "$GUI" ]; then
  if [ -x "$GUI" ]; then
    mkdir -p "$TMP/bin"
    ln -sf "$EGO" "$TMP/bin/ego-browser"
    RES=$(env -u EGOMCP_BIN -u EGOMCP_EGO_BROWSER_PATH PATH="$TMP/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
      "$GUI" --print-resolution)
    echo "$RES" | sed 's/^/  [resolve] /'
    echo "$RES" | grep -q '^sidecar_found=true$' || { echo "FAIL: desktop did not locate embedded egomcp" >&2; exit 1; }
    echo "$RES" | grep -q "^sidecar=${EXPECT_GUI_SIDECAR}\$" || { echo "FAIL: desktop sidecar path mismatch (expected $EXPECT_GUI_SIDECAR)" >&2; exit 1; }
    echo "$RES" | grep -q '^ego_browser_found=true$' || { echo "FAIL: desktop did not locate local ego-browser from PATH" >&2; exit 1; }
    echo "$RES" | grep -q '^ego_browser_source=path$' || { echo "FAIL: desktop ego-browser not resolved via PATH (expected automatic local lookup)" >&2; exit 1; }
    echo "PASS  desktop.resolution embedded egomcp + local ego-browser"
  else
    echo "note: GUI executable is a foreign-platform binary; skipping --print-resolution on this host"
  fi
fi

# Run smoke without -egomcp so the embedded/sibling sidecar location is exercised.
"$SMOKE" -ego-browser "$EGO"
