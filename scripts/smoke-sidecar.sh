#!/usr/bin/env bash
# Verify an installed EgoLite MCP package or staging directory.
#
# - Copies the package to an isolated install directory (relocatability).
# - Static validation: every executable must be a real binary whose format and
#   architecture match the package's expected arch (from --expected-arch /
#   build-info.txt) and each other; Info.plist/README presence for .app.
# - Runnability is decided by host OS + host arch + binary format/arch:
#     * host-runnable package: runs desktop `--print-resolution` (when GUI is
#       present) and `egosmoke` (without -egomcp, exercising embedded sidecar
#       self-location); any runtime failure is a hard error (non-zero exit).
#     * foreign-arch package (e.g. arm64 app on Intel, or Mach-O/PE on Linux):
#       performs static validation only, prints "STATIC PASS" and
#       "PENDING real run on <arch> host", emits RESULT runtime=pending, and
#       exits 0 unless --require-run is passed.
# - Emits one machine-readable line:
#     RESULT runtime=tested|pending arch=<arch> format=<fmt> host=<os>/<arch> status=pass|fail
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source=scripts/lib/arch.sh
. "$ROOT/scripts/lib/arch.sh"

MODE=""
APP=""
DIR=""
EGO="${EGOMCP_EGO_BROWSER:-}"
SIDECAR_ONLY=0
KEEP=0
EXPECTED_ARG=""
REQUIRE_RUN=0

while [ $# -gt 0 ]; do
  case "$1" in
    --app) APP="$2"; MODE="app"; shift 2 ;;
    --dir) DIR="$2"; MODE="dir"; shift 2 ;;
    --ego-browser) EGO="$2"; shift 2 ;;
    --expected-arch) EXPECTED_ARG="$2"; shift 2 ;;
    --require-run) REQUIRE_RUN=1; shift ;;
    --sidecar-only) SIDECAR_ONLY=1; shift ;;
    --keep) KEEP=1; shift ;;
    -h|--help)
      echo "usage: scripts/smoke-sidecar.sh [--app <EgoLiteMCP.app> | --dir <package-dir>] [--ego-browser <path>] [--expected-arch x86_64|arm64|universal] [--require-run] [--sidecar-only] [--keep]"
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

GUI=""
BUILD_INFO=""
if [ "$MODE" = "app" ]; then
  if [ ! -d "$APP" ]; then
    echo "FAIL: app bundle not found: $APP" >&2; exit 1
  fi
  cp -R "$APP" "$TMP/EgoLiteMCP.app"
  APP="$TMP/EgoLiteMCP.app"
  GUI="$APP/Contents/MacOS/EgoLiteMCP"
  SIDECAR="$APP/Contents/Resources/egomcp"
  SMOKE="$APP/Contents/Resources/egosmoke"
  BUILD_INFO="$APP/Contents/Resources/build-info.txt"
  EXPECT_GUI_SIDECAR="$APP/Contents/Resources/egomcp"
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
  BUILD_INFO="$DIR/build-info.txt"
  if [ -z "$SIDECAR" ] || [ -z "$SMOKE" ]; then
    echo "FAIL: package missing egomcp/egosmoke in $DIR" >&2; exit 1
  fi
  EXPECT_GUI_SIDECAR="$SIDECAR"
fi
for b in "$SIDECAR" "$SMOKE"; do
  if [ -f "$b" ] && [ ! -x "$b" ]; then chmod +x "$b" 2>/dev/null || true; fi
done
if [ -n "$GUI" ] && [ -f "$GUI" ] && [ ! -x "$GUI" ]; then chmod +x "$GUI" 2>/dev/null || true; fi

HOST_OS=$(host_os)
HOST_ARCH=$(host_arch)
if [ "$HOST_ARCH" = "unknown" ]; then
  echo "FAIL: unsupported host architecture: $(uname -m)" >&2; exit 1
fi

# Expected architecture: CLI override -> build-info.txt -> infer from binaries.
EXPECTED=""
BUILD_VERSION=""
if [ -n "$EXPECTED_ARG" ]; then
  EXPECTED=$(normalize_expected_arch "$EXPECTED_ARG")
fi
if [ -f "$BUILD_INFO" ]; then
  bi_arch=$(sed -n 's/^arch=//p' "$BUILD_INFO" | head -1 | tr -d '\r')
  bi_arch=$(normalize_expected_arch "$bi_arch")
  BUILD_VERSION=$(sed -n 's/^version=//p' "$BUILD_INFO" | head -1 | tr -d '\r')
  if [ "$bi_arch" = "unknown" ] || [ -z "$bi_arch" ]; then
    echo "STATIC FAIL: build-info.txt has invalid arch=${bi_arch:-empty}"
    echo "RESULT runtime=none arch=unknown format=unknown host=$HOST_OS/$HOST_ARCH status=fail reason=invalid_build_info"
    exit 1
  fi
  if [ -n "$EXPECTED" ] && [ "$EXPECTED" != "unknown" ] && [ "$EXPECTED" != "$bi_arch" ]; then
    echo "STATIC FAIL: --expected-arch=$EXPECTED disagrees with build-info arch=$bi_arch"
    echo "RESULT runtime=none arch=$EXPECTED format=unknown host=$HOST_OS/$HOST_ARCH status=fail reason=arch_mismatch"
    exit 1
  fi
  [ -z "$EXPECTED" ] && EXPECTED="$bi_arch"
fi
if [ -z "$EXPECTED" ] || [ "$EXPECTED" = "unknown" ]; then
  probe="$SIDECAR"
  if [ "$MODE" = "app" ] && [ -f "$GUI" ]; then probe="$GUI"; fi
  probe_archs=$(binary_archs "$probe")
  if printf ' %s ' "$probe_archs" | grep -q ' x86_64 ' && printf ' %s ' "$probe_archs" | grep -q ' arm64 '; then
    EXPECTED="universal"
  else
    set -- $probe_archs
    EXPECTED=$(normalize_arch "${1:-}")
  fi
fi
if [ "$EXPECTED" = "unknown" ] || [ -z "$EXPECTED" ]; then
  echo "STATIC FAIL: cannot determine package architecture (use --expected-arch)"
  echo "RESULT runtime=none arch=unknown format=unknown host=$HOST_OS/$HOST_ARCH status=fail reason=unknown_arch"
  exit 1
fi

STATIC_FAIL=0
RUNNABLE=1
PKG_FORMAT=""

validate_binary() {
  local role="$1" path="$2" fmt archs can
  if [ ! -f "$path" ]; then
    echo "STATIC FAIL role=$role path=$path missing"
    STATIC_FAIL=1
    return 0
  fi
  if [ ! -x "$path" ]; then
    echo "STATIC FAIL role=$role path=$path not executable"
    STATIC_FAIL=1
  fi
  IFS='|' read -r fmt archs <<< "$(binary_info "$path")"
  case "$fmt" in
    macho|elf|pe) ;;
    *)
      echo "STATIC FAIL role=$role format=$fmt (expected Mach-O/ELF/PE executable, got archs=$archs)"
      STATIC_FAIL=1
      return 0 ;;
  esac
  if ! expected_arch_allows "$EXPECTED" "$archs"; then
    echo "STATIC FAIL role=$role arch=$archs does not match expected=$EXPECTED"
    STATIC_FAIL=1
  fi
  if [ -n "$PKG_FORMAT" ] && [ "$PKG_FORMAT" != "$fmt" ]; then
    echo "STATIC FAIL role=$role format=$fmt inconsistent with other binaries ($PKG_FORMAT)"
    STATIC_FAIL=1
  fi
  PKG_FORMAT="${PKG_FORMAT:-$fmt}"
  can="false"
  if host_can_run "$HOST_OS" "$HOST_ARCH" "$fmt" "$archs"; then
    can="true"
  else
    RUNNABLE=0
  fi
  echo "STATIC PASS role=$role format=$fmt arch=$archs expected=$EXPECTED runnable_on_host=$can"
}

if [ "$MODE" = "app" ]; then
  if [ ! -f "$APP/Contents/Info.plist" ] || [ ! -f "$APP/Contents/Resources/README.txt" ]; then
    echo "STATIC FAIL app bundle missing Info.plist or README.txt"
    STATIC_FAIL=1
  else
    if grep -q 'CFBundleExecutable' "$APP/Contents/Info.plist" && grep -q '<string>EgoLiteMCP</string>' "$APP/Contents/Info.plist" \
       && grep -q 'LSMinimumSystemVersion' "$APP/Contents/Info.plist" && grep -q 'CFBundleIdentifier' "$APP/Contents/Info.plist"; then
      echo "STATIC PASS role=info.plist bundle=EgoLiteMCP min_macos=declared"
    else
      echo "STATIC FAIL Info.plist missing required keys/executable name"
      STATIC_FAIL=1
    fi
    ICNS="$APP/Contents/Resources/EgoLiteMCP.icns"
    if grep -q 'CFBundleIconFile' "$APP/Contents/Info.plist" && [ -s "$ICNS" ] \
       && [ "$(head -c 4 "$ICNS" 2>/dev/null || true)" = "icns" ]; then
      echo "STATIC PASS role=app_icon format=icns"
    else
      echo "STATIC FAIL app bundle missing CFBundleIconFile or Contents/Resources/EgoLiteMCP.icns"
      STATIC_FAIL=1
    fi
    if [ -n "$BUILD_VERSION" ] && ! grep -q "<string>${BUILD_VERSION}</string>" "$APP/Contents/Info.plist"; then
      echo "STATIC FAIL Info.plist version does not match build-info.txt version=$BUILD_VERSION"
      STATIC_FAIL=1
    fi
    if [ ! -s "$APP/Contents/Resources/README.txt" ]; then
      echo "STATIC FAIL README.txt is empty"
      STATIC_FAIL=1
    fi
  fi
  if [ "$SIDECAR_ONLY" -eq 0 ]; then
    if [ -z "$GUI" ] || [ ! -f "$GUI" ]; then
      echo "STATIC FAIL desktop executable missing: $GUI"
      STATIC_FAIL=1
    else
      validate_binary desktop "$GUI"
    fi
  fi
else
  if [ "$SIDECAR_ONLY" -eq 0 ] && [ -n "$GUI" ] && [ -f "$GUI" ]; then
    validate_binary desktop "$GUI"
  fi
fi
validate_binary sidecar "$SIDECAR"
validate_binary egosmoke "$SMOKE"

if [ "$STATIC_FAIL" -ne 0 ]; then
  echo "STATIC FAIL (arch=$EXPECTED format=${PKG_FORMAT:-unknown} host=$HOST_OS/$HOST_ARCH)"
  echo "RESULT runtime=none arch=$EXPECTED format=${PKG_FORMAT:-unknown} host=$HOST_OS/$HOST_ARCH status=fail reason=static"
  exit 1
fi

echo "STATIC PASS package arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH"

# Foreign architecture: static validation only, clearly marked pending.
if [ "$RUNNABLE" -eq 0 ]; then
  if [ "$REQUIRE_RUN" -eq 1 ]; then
    echo "FAIL: package arch=$EXPECTED format=$PKG_FORMAT cannot run on host $HOST_OS/$HOST_ARCH (--require-run)"
    echo "RESULT runtime=pending arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=foreign_arch"
    exit 1
  fi
  echo "PENDING real run: package arch=$EXPECTED format=$PKG_FORMAT is foreign to host $HOST_OS/$HOST_ARCH; static validation passed, runtime requires $EXPECTED host"
  echo "RESULT runtime=pending arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=pass"
  echo "STATIC PASS (runtime pending on $EXPECTED host)"
  exit 0
fi

echo "== host-runnable package: runtime verification on $HOST_OS/$HOST_ARCH =="
echo "sidecar: $SIDECAR"
echo "smoke:   $SMOKE"
[ -n "$GUI" ] && [ -f "$GUI" ] && echo "desktop: $GUI"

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
  elif [ -x "$ROOT/build/fakeego-linux" ]; then
    EGO="$ROOT/build/fakeego-linux"
    echo "note: local ego-browser not found; using test double $EGO for smoke"
  else
    echo "FAIL: ego-browser not found; pass --ego-browser PATH (or set EGOMCP_EGO_BROWSER_PATH)"
    echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=ego_browser_missing"
    exit 1
  fi
fi
if [ ! -e "$EGO" ]; then
  echo "FAIL: ego-browser path does not exist: $EGO"
  echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=ego_browser_missing"
  exit 1
fi
echo "ego:     $EGO"

# Verify desktop binary resolution from the relocated install directory.
if [ "$SIDECAR_ONLY" -eq 0 ] && [ -n "$GUI" ] && [ -f "$GUI" ]; then
  mkdir -p "$TMP/bin"
  ln -sf "$EGO" "$TMP/bin/ego-browser"
  if RES=$(env -u EGOMCP_BIN -u EGOMCP_EGO_BROWSER_PATH PATH="$TMP/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
      "$GUI" --print-resolution 2>&1); then
    gui_rc=0
  else
    gui_rc=$?
  fi
  echo "$RES" | sed 's/^/  [resolve] /'
  if [ "$gui_rc" -ne 0 ]; then
    echo "FAIL: desktop --print-resolution exited $gui_rc"
    echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=desktop_resolution_failed"
    exit 1
  fi
  if ! printf '%s\n' "$RES" | grep -q '^sidecar_found=true$' \
     || ! printf '%s\n' "$RES" | grep -q "^sidecar=${EXPECT_GUI_SIDECAR}\$" \
     || ! printf '%s\n' "$RES" | grep -q '^ego_browser_found=true$' \
     || ! printf '%s\n' "$RES" | grep -q '^ego_browser_source=path$'; then
    echo "FAIL: desktop resolution mismatch (expected sidecar=$EXPECT_GUI_SIDECAR and PATH-resolved ego_browser)"
    echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=desktop_resolution_mismatch"
    exit 1
  fi
  echo "PASS  desktop.resolution embedded egomcp + local ego-browser"
  if [ -n "$BUILD_VERSION" ]; then
    if DESKTOP_VER_OUT=$(env -u EGOMCP_BIN -u EGOMCP_EGO_BROWSER_PATH PATH="$TMP/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
        "$GUI" --version 2>&1); then
      desktop_ver_rc=0
    else
      desktop_ver_rc=$?
    fi
    echo "$DESKTOP_VER_OUT" | sed 's/^/  [version] /'
    if [ "$desktop_ver_rc" -ne 0 ]; then
      echo "FAIL: desktop --version exited $desktop_ver_rc"
      echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=desktop_version_failed"
      exit 1
    fi
    if ! printf '%s\n' "$DESKTOP_VER_OUT" | grep -qF "EgoLiteMCP ${BUILD_VERSION} "; then
      echo "FAIL: desktop --version does not match build-info.txt version=$BUILD_VERSION (got: $DESKTOP_VER_OUT)"
      echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=desktop_version_mismatch"
      exit 1
    fi
    echo "PASS  desktop.version matches build-info version=$BUILD_VERSION"
  fi
fi

# Run smoke without -egomcp so the embedded/sibling sidecar location is exercised.
if SMOKE_OUT=$("$SMOKE" -ego-browser "$EGO" 2>&1); then
  smoke_rc=0
else
  smoke_rc=$?
fi
printf '%s\n' "$SMOKE_OUT"
if [ "$smoke_rc" -ne 0 ] || ! printf '%s\n' "$SMOKE_OUT" | grep -q 'ALL PASS (egosmoke)'; then
  echo "FAIL: egosmoke failed (exit $smoke_rc) on host $HOST_OS/$HOST_ARCH"
  echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=fail reason=smoke_failed"
  exit 1
fi
echo "RESULT runtime=tested arch=$EXPECTED format=$PKG_FORMAT host=$HOST_OS/$HOST_ARCH status=pass"
echo "PASS  smoke complete (runtime tested on $HOST_OS/$HOST_ARCH)"
