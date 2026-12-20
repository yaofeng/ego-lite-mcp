#!/usr/bin/env bash
# Task 21 platform acceptance script — macOS (Apple Silicon arm64 & oldest macOS).
#
# Verifies an unsigned internal EgoLiteMCP.app package on macOS:
#   STATIC:  bundle files, Info.plist (version/min OS/bundle id), build-info.txt,
#            Mach-O format + architecture consistency (lipo/file via lib/arch.sh),
#            host macOS version vs LSMinimumSystemVersion.
#   RUNTIME: scripts/smoke-sidecar.sh on a relocated install copy (--print-resolution
#            + egosmoke), scripts/lib/platform_checks.py (doctor, 18 tools, core
#            chain, handoff/approval, 4 concurrent sessions, timeout/cancel process
#            tree cleanup, allowlist redirect block, Space count before/after), and
#            native single-instance/process lifecycle checks for the installed app.
#            Window/tray visual steps are printed as a MANUAL checklist (not passed
#            automatically).
#
# Foreign architecture / non-Darwin host: static validation only, runtime marked
# PENDING (exit 0 unless --require-run).
#
# Usage:
#   scripts/verify-platform.sh --app dist/EgoLiteMCP.app --ego-browser "$(command -v ego-browser)"
#   scripts/verify-platform.sh --zip dist/ego-lite-mcp-0.1.0-internal.2-macos-arm64.zip \
#       --ego-browser "$(command -v ego-browser)" --expect-version 0.1.0-internal.2 --expect-commit 75b0a04
#   scripts/verify-platform.sh --zip ... --static-only       # static checks only (works on Linux too)
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
# shellcheck source=scripts/lib/arch.sh
. "$ROOT/scripts/lib/arch.sh"

MODE=""
PKG=""
ARCH_ARG=""
EGO="${EGOMCP_EGO_BROWSER_PATH:-}"
PROFILE="${VERIFY_PROFILE:-Default}"
OUT="${VERIFY_OUT:-$ROOT/build/verify-platform}"
EXPECT_VERSION="${EXPECT_VERSION:-}"
EXPECT_COMMIT="${EXPECT_COMMIT:-}"
STATIC_ONLY=0
REQUIRE_RUN=0
ALLOW_FAKE=0
SKIP_CORE=0
SKIP_GUI=0
KEEP=0

while [ $# -gt 0 ]; do
  case "$1" in
    --app) MODE="app"; PKG="$2"; shift 2 ;;
    --zip) MODE="zip"; PKG="$2"; shift 2 ;;
    --dir) MODE="dir"; PKG="$2"; shift 2 ;;
    --arch) ARCH_ARG="$2"; shift 2 ;;
    --ego-browser) EGO="$2"; shift 2 ;;
    --profile) PROFILE="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --expect-version) EXPECT_VERSION="$2"; shift 2 ;;
    --expect-commit) EXPECT_COMMIT="$2"; shift 2 ;;
    --static-only) STATIC_ONLY=1; shift ;;
    --require-run) REQUIRE_RUN=1; shift ;;
    --allow-fake-ego) ALLOW_FAKE=1; shift ;;
    --skip-core) SKIP_CORE=1; shift ;;
    --skip-gui) SKIP_GUI=1; shift ;;
    --keep) KEEP=1; shift ;;
    -h|--help)
      echo "usage: scripts/verify-platform.sh --app <EgoLiteMCP.app> | --zip <macos-zip> | --dir <install-dir> [--arch x86_64|arm64] [--ego-browser PATH] [--profile NAME] [--expect-version V] [--expect-commit SHA] [--out DIR] [--static-only] [--require-run] [--allow-fake-ego] [--skip-core] [--skip-gui] [--keep]"
      exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [ -z "$MODE" ]; then
  if [ -f "$ROOT/dist/ego-lite-mcp-0.1.0-internal.2-macos-$(host_arch).zip" ]; then
    MODE="zip"; PKG="$ROOT/dist/ego-lite-mcp-0.1.0-internal.2-macos-$(host_arch).zip"
  else
    echo "FAIL: pass --app <EgoLiteMCP.app>, --zip <macos zip> or --dir <install dir>" >&2
    exit 2
  fi
fi

HOST_OS=$(host_os)
HOST_ARCH=$(host_arch)
mkdir -p "$OUT" "$OUT/tmp"
OUT_ABS=$(cd "$OUT" && pwd)
REPORT="$OUT_ABS/report.txt"
TMP="$OUT_ABS/tmp/verify-$$"
mkdir -p "$TMP"
cleanup() {
  if [ -n "${GUI_PID:-}" ] && kill -0 "$GUI_PID" 2>/dev/null; then kill -9 "$GUI_PID" 2>/dev/null || true; fi
  if [ -n "${SIDE_PID:-}" ] && kill -0 "$SIDE_PID" 2>/dev/null; then kill -9 "$SIDE_PID" 2>/dev/null || true; fi
  if [ "$KEEP" -eq 1 ]; then echo "kept work dir: $TMP"; else rm -rf "$TMP"; fi
}
trap cleanup EXIT

FAIL=0
PASSN=0
PACCN=0
FAILD=0
SKIPN=0
MANUALN=0
: > "$REPORT"
log() { printf '%s\n' "$*" | tee -a "$REPORT"; }
pass() { PASSN=$((PASSN + 1)); log "PASS  $*"; }
fail() { FAIL=1; FAILD=$((FAILD + 1)); log "FAIL  $*"; }
skip() { SKIPN=$((SKIPN + 1)); log "SKIP  $*"; }
manual() { MANUALN=$((MANUALN + 1)); log "MANUAL $*"; }

plist_get() {
  local plist="$1" key="$2"
  if [ -x /usr/libexec/PlistBuddy ]; then
    /usr/libexec/PlistBuddy -c "Print :$key" "$plist" 2>/dev/null && return 0
  fi
  if command -v plutil >/dev/null 2>&1; then
    plutil -extract "$key" raw -o - "$plist" 2>/dev/null && return 0
  fi
  if command -v python3 >/dev/null 2>&1; then
    python3 - "$plist" "$key" <<'PY' 2>/dev/null
import plistlib, sys
with open(sys.argv[1], "rb") as f:
    data = plistlib.load(f)
cur = data
for part in sys.argv[2].split("."):
    cur = cur[part]
print(cur)
PY
    return 0
  fi
  return 1
}

version_ge() {
  # version_ge A B -> true if A >= B (dot-separated numeric)
  local a="$1" b="$2" i max
  local -a aa bb
  local IFS=.
  read -r -a aa <<EOF
$a
EOF
  read -r -a bb <<EOF
$b
EOF
  unset IFS
  max=${#aa[@]}
  [ "${#bb[@]}" -gt "$max" ] && max=${#bb[@]}
  i=0
  while [ "$i" -lt "$max" ]; do
    local av="${aa[$i]:-0}" bv="${bb[$i]:-0}"
    av=${av%%[^0-9]*}; bv=${bv%%[^0-9]*}
    [ -z "$av" ] && av=0
    [ -z "$bv" ] && bv=0
    if [ "$av" -gt "$bv" ]; then return 0; fi
    if [ "$av" -lt "$bv" ]; then return 1; fi
    i=$((i + 1))
  done
  return 0
}

free_port() {
  python3 - <<'PY'
import socket
s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()
PY
}

log "EgoLite MCP Task 21 platform verification (macOS)"
log "host=$HOST_OS/$HOST_ARCH package_mode=$MODE"
if command -v sw_vers >/dev/null 2>&1; then
  HOST_MACOS=$(sw_vers -productVersion)
  HOST_BUILD=$(sw_vers -buildVersion)
  log "macos=$HOST_MACOS build=$HOST_BUILD"
  log "chip=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)"
else
  HOST_MACOS=""
  HOST_BUILD=""
  log "macos=unavailable (non-Darwin host: $HOST_OS)"
fi
log "started_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
log ""

# ---- Resolve package into an isolated install dir -------------------------
APP=""
ZIP_SHA=""
case "$MODE" in
  app)
    if [ ! -d "$PKG" ]; then log "FAIL: app bundle not found: $PKG"; exit 2; fi
    APP="$PKG"
    ;;
  dir)
    if [ ! -d "$PKG" ]; then log "FAIL: package dir not found: $PKG"; exit 2; fi
    if [ -d "$PKG/EgoLiteMCP.app" ]; then APP="$PKG/EgoLiteMCP.app"
    elif [ -f "$PKG/Contents/MacOS/EgoLiteMCP" ]; then APP="$PKG"
    else log "FAIL: no EgoLiteMCP.app or .app layout in $PKG"; exit 2; fi
    ;;
  zip)
    if [ ! -f "$PKG" ]; then log "FAIL: zip not found: $PKG"; exit 2; fi
    ZIP_SHA=$(sha256_file "$PKG")
    log "zip_sha256=$ZIP_SHA bytes=$(wc -c < "$PKG" | tr -d ' ')"
    if [ -f "$(dirname "$PKG")/SHA256SUMS.txt" ]; then
      base=$(basename "$PKG")
      if grep -q " $base\$" "$(dirname "$PKG")/SHA256SUMS.txt" 2>/dev/null; then
        want=$(grep " $base\$" "$(dirname "$PKG")/SHA256SUMS.txt" | awk '{print $1}' | head -1)
        if [ "$want" = "$ZIP_SHA" ]; then pass "static.zip_checksum_matches_manifest"; else fail "static.zip_checksum_matches_manifest want=$want got=$ZIP_SHA"; fi
      fi
    fi
    mkdir -p "$TMP/unzip"
    if ! unzip -q "$PKG" -d "$TMP/unzip"; then log "FAIL: unzip failed: $PKG"; exit 2; fi
    if [ -d "$TMP/unzip/EgoLiteMCP.app" ]; then APP="$TMP/unzip/EgoLiteMCP.app"
    else
      APP=$(find "$TMP/unzip" -maxdepth 3 -type d -name "EgoLiteMCP.app" | head -1 || true)
    fi
    if [ -z "$APP" ] || [ ! -d "$APP" ]; then log "FAIL: EgoLiteMCP.app not found inside zip"; exit 2; fi
    ;;
esac
APP=$(cd "$(dirname "$APP")" && pwd)/$(basename "$APP")

# Copy to an isolated install directory so runtime checks use a relocated copy.
INSTALLED_APP="$TMP/install/EgoLiteMCP.app"
mkdir -p "$TMP/install"
cp -R "$APP" "$INSTALLED_APP"
APP="$INSTALLED_APP"
log "installed_app=$APP"
log ""

# ---- Static checks --------------------------------------------------------
log "== static bundle checks =="
GUI="$APP/Contents/MacOS/EgoLiteMCP"
SIDECAR="$APP/Contents/Resources/egomcp"
SMOKE="$APP/Contents/Resources/egosmoke"
BUILD_INFO="$APP/Contents/Resources/build-info.txt"
PLIST="$APP/Contents/Info.plist"
README="$APP/Contents/Resources/README.txt"
APP_ICON="$APP/Contents/Resources/EgoLiteMCP.icns"

for pair in "desktop:$GUI" "sidecar:$SIDECAR" "egosmoke:$SMOKE" "build-info:$BUILD_INFO" "Info.plist:$PLIST"; do
  role=${pair%%:*}; path=${pair#*:}
  if [ -f "$path" ]; then pass "static.file_$role"; else fail "static.file_$role missing=$path"; fi
done
[ -f "$README" ] && pass "static.file_readme" || fail "static.file_readme missing=$README"

BI_VERSION=""; BI_ARCH=""; BI_PLATFORM=""; BI_COMMIT=""
if [ -f "$BUILD_INFO" ]; then
  while IFS='=' read -r k v; do
    case "$k" in
      version) BI_VERSION="$v" ;;
      arch) BI_ARCH="$v" ;;
      platform) BI_PLATFORM="$v" ;;
      commit) BI_COMMIT="$v" ;;
    esac
  done < "$BUILD_INFO"
  log "build_info version=$BI_VERSION arch=$BI_ARCH platform=$BI_PLATFORM commit=$BI_COMMIT"
fi
EXPECTED=$(normalize_arch "${ARCH_ARG:-${BI_ARCH:-$HOST_ARCH}}")
if [ "$EXPECTED" = "unknown" ] && [ -n "$ARCH_ARG" ]; then fail "static.expected_arch_invalid=$ARCH_ARG"; fi
if [ -n "$BI_ARCH" ] && [ "$(normalize_arch "$BI_ARCH")" != "$EXPECTED" ] && [ -n "$ARCH_ARG" ]; then
  fail "static.build_info_arch_matches_expected build_info=$BI_ARCH expected=$EXPECTED"
elif [ -n "$BI_ARCH" ]; then
  pass "static.build_info_arch=$BI_ARCH"
fi
if [ "$BI_PLATFORM" = "macos" ]; then pass "static.build_info_platform=macos"; else fail "static.build_info_platform=${BI_PLATFORM:-missing}"; fi

ARCHS_SET=""
BIN_FMT_OK=1
for pair in "desktop:$GUI" "sidecar:$SIDECAR" "egosmoke:$SMOKE"; do
  role=${pair%%:*}; path=${pair#*:}
  [ -f "$path" ] || continue
  fmt=$(binary_format "$path")
  archs=$(binary_archs "$path")
  log "binary role=$role format=$fmt archs=$archs"
  if [ "$fmt" != "macho" ]; then
    fail "static.binary_format_$role format=$fmt"
    BIN_FMT_OK=0
    continue
  fi
  if ! expected_arch_allows "$EXPECTED" "$archs"; then
    fail "static.binary_arch_$role archs=$archs expected=$EXPECTED"
    BIN_FMT_OK=0
  else
    pass "static.binary_arch_$role=$archs"
  fi
  ARCHS_SET="$archs"
done

PLIST_VERSION=""; PLIST_BUILD=""; PLIST_MIN_OS=""; PLIST_EXEC=""; PLIST_BUNDLE=""; PLIST_ICON=""
if [ -f "$PLIST" ]; then
  PLIST_VERSION=$(plist_get "$PLIST" CFBundleShortVersionString || true)
  PLIST_BUILD=$(plist_get "$PLIST" CFBundleVersion || true)
  PLIST_MIN_OS=$(plist_get "$PLIST" LSMinimumSystemVersion || true)
  PLIST_EXEC=$(plist_get "$PLIST" CFBundleExecutable || true)
  PLIST_BUNDLE=$(plist_get "$PLIST" CFBundleIdentifier || true)
  PLIST_ICON=$(plist_get "$PLIST" CFBundleIconFile || true)
  log "info_plist short_version=$PLIST_VERSION build=$PLIST_BUILD min_os=$PLIST_MIN_OS exec=$PLIST_EXEC bundle=$PLIST_BUNDLE icon=$PLIST_ICON"
  if [ -n "$BI_VERSION" ] && [ "$PLIST_VERSION" = "$BI_VERSION" ]; then pass "static.version_matches_build_info=$PLIST_VERSION"; else fail "static.version_matches_build_info plist=$PLIST_VERSION build_info=$BI_VERSION"; fi
  if [ "$PLIST_EXEC" = "EgoLiteMCP" ]; then pass "static.plist_executable=EgoLiteMCP"; else fail "static.plist_executable=${PLIST_EXEC:-missing}"; fi
  if [ -n "$PLIST_BUNDLE" ]; then pass "static.plist_bundle_id=$PLIST_BUNDLE"; else fail "static.plist_bundle_id missing"; fi
  if [ -n "$PLIST_MIN_OS" ]; then pass "static.plist_min_os=$PLIST_MIN_OS"; else fail "static.plist_min_os missing"; fi
  if [ "$PLIST_ICON" = "EgoLiteMCP" ]; then pass "static.plist_icon_file=$PLIST_ICON"; else fail "static.plist_icon_file=${PLIST_ICON:-missing}"; fi
fi
if [ -s "$APP_ICON" ] && [ "$(head -c 4 "$APP_ICON" 2>/dev/null || true)" = "icns" ]; then
  pass "static.app_icon=EgoLiteMCP.icns"
else
  fail "static.app_icon missing_or_invalid=$APP_ICON"
fi
if [ -n "$EXPECT_VERSION" ]; then
  if [ "$BI_VERSION" = "$EXPECT_VERSION" ]; then pass "static.expected_version=$EXPECT_VERSION"; else fail "static.expected_version want=$EXPECT_VERSION got=$BI_VERSION"; fi
fi
if [ -n "$EXPECT_COMMIT" ]; then
  case "$BI_COMMIT" in
    "$EXPECT_COMMIT"*) pass "static.expected_commit=$EXPECT_COMMIT" ;;
    *) fail "static.expected_commit want=$EXPECT_COMMIT got=$BI_COMMIT" ;;
  esac
fi

RUNTIME_OK=0
case "$HOST_OS" in
  Darwin)
    if host_can_run "$HOST_OS" "$HOST_ARCH" "macho" "${ARCHS_SET:-$EXPECTED}" && [ "$EXPECTED" = "$HOST_ARCH" -o "$EXPECTED" = "universal" ]; then
      RUNTIME_OK=1
    fi
    ;;
esac
if [ "$RUNTIME_OK" -eq 1 ] && [ -x "$SIDECAR" ]; then
  VER_OUT=$("$SIDECAR" --version 2>&1 | tail -1 || true)
  log "sidecar_version=$VER_OUT"
  case "$VER_OUT" in
    *"$BI_VERSION"*) pass "static.sidecar_version_output" ;;
    *) fail "static.sidecar_version_output output=$VER_OUT expected_version=$BI_VERSION" ;;
  esac
  if [ -n "$BI_COMMIT" ]; then
    case "$VER_OUT" in
      *"$BI_COMMIT"*) pass "static.sidecar_version_commit" ;;
      *) fail "static.sidecar_version_commit output=$VER_OUT expected_commit=$BI_COMMIT" ;;
    esac
  fi
fi

if [ "$HOST_OS" = "Darwin" ] && [ -n "$HOST_MACOS" ] && [ -n "$PLIST_MIN_OS" ]; then
  if version_ge "$HOST_MACOS" "$PLIST_MIN_OS"; then
    pass "static.host_macos_ge_min host=$HOST_MACOS min=$PLIST_MIN_OS"
  else
    fail "static.host_macos_ge_min host=$HOST_MACOS min=$PLIST_MIN_OS (host older than declared minimum; update LSMinimumSystemVersion or test on a supported host)"
  fi
else
  skip "static.host_macos_ge_min non-Darwin host; declared_min=${PLIST_MIN_OS:-unknown}"
fi

# ---- Decide runnability ---------------------------------------------------
if [ "$STATIC_ONLY" -eq 1 ]; then
  log ""
  log "RESULT platform=macos host=$HOST_OS/$HOST_ARCH arch=$EXPECTED runtime=static status=$([ "$FAIL" -eq 0 ] && echo pass || echo fail)"
  log "SUMMARY passed=$PASSN failed=$FAILD skipped=$SKIPN manual=$MANUALN"
  exit "$FAIL"
fi
if [ "$RUNTIME_OK" -ne 1 ]; then
  msg="PENDING real run: package arch=$EXPECTED format=macho host=$HOST_OS/$HOST_ARCH; static validation $([ "$FAIL" -eq 0 ] && echo PASS || echo FAIL), runtime requires Darwin/$EXPECTED"
  log "$msg"
  if [ "$REQUIRE_RUN" -eq 1 ]; then
    fail "runtime.pending_but_require_run"
    log "RESULT platform=macos host=$HOST_OS/$HOST_ARCH arch=$EXPECTED runtime=pending status=fail"
    exit 1
  fi
  log "RESULT platform=macos host=$HOST_OS/$HOST_ARCH arch=$EXPECTED runtime=pending status=$([ "$FAIL" -eq 0 ] && echo pass || echo fail)"
  log "SUMMARY passed=$PASSN failed=$FAILD skipped=$SKIPN manual=$MANUALN"
  exit "$FAIL"
fi

# ---- Resolve ego-browser --------------------------------------------------
if [ -z "$EGO" ]; then
  if command -v ego-browser >/dev/null 2>&1; then
    EGO=$(command -v ego-browser)
  elif [ "$ALLOW_FAKE" -eq 1 ] && [ -x "$ROOT/bin/fakeego" ]; then
    EGO="$ROOT/bin/fakeego"
  elif [ -x "$HOME/.local/bin/ego-browser" ]; then
    EGO="$HOME/.local/bin/ego-browser"
  fi
fi
IS_FAKE=0
if [ -n "$EGO" ] && [ -x "$EGO" ]; then
  case "$(basename "$EGO" | tr '[:upper:]' '[:lower:]')" in
    *fakeego*) IS_FAKE=1 ;;
  esac
  log "ego_browser=$EGO version=$("$EGO" --version 2>&1 | tail -1 || true)"
  if [ "$IS_FAKE" -eq 1 ] && [ "$ALLOW_FAKE" -ne 1 ]; then
    fail "runtime.real_ego_browser_required (got fakeego; pass --ego-browser PATH or --allow-fake-ego for script self-test)"
    EGO=""
  fi
else
  fail "runtime.ego_browser_found (pass --ego-browser PATH or set EGOMCP_EGO_BROWSER_PATH)"
  EGO=""
fi

# ---- Runtime: relocated smoke + core checks -------------------------------
if [ -n "$EGO" ]; then
  log ""
  log "== smoke-sidecar.sh (relocated install copy: --print-resolution + egosmoke) =="
  set +e
  SMOKE_OUT=$(scripts/smoke-sidecar.sh --app "$APP" --ego-browser "$EGO" --expected-arch "$EXPECTED" --require-run 2>&1)
  SMOKE_RC=$?
  set -e
  printf '%s\n' "$SMOKE_OUT" | tee -a "$REPORT"
  printf '%s\n' "$SMOKE_OUT" > "$TMP/smoke-sidecar.out"
  if [ "$SMOKE_RC" -eq 0 ] && grep -q '^RESULT runtime=tested' "$TMP/smoke-sidecar.out"; then
    pass "runtime.smoke_sidecar"
  else
    fail "runtime.smoke_sidecar rc=$SMOKE_RC"
  fi
  if [ "$SKIP_CORE" -eq 0 ]; then
    log ""
    log "== platform_checks.py (doctor / 18 tools / core chain / 4 concurrency / cancel / domain / spaces) =="
    PC_ARGS=(--egomcp "$SIDECAR" --ego-browser "$EGO" --profile "$PROFILE" --out "$OUT_ABS/platform-checks.json")
    [ "$ALLOW_FAKE" -eq 1 ] && PC_ARGS+=(--allow-fake-ego)
    [ -n "$EXPECT_VERSION" ] && PC_ARGS+=(--expect-version "$EXPECT_VERSION")
    [ -n "$EXPECT_COMMIT" ] && PC_ARGS+=(--expect-commit "$EXPECT_COMMIT")
    set +e
    python3 "$ROOT/scripts/lib/platform_checks.py" "${PC_ARGS[@]}" 2>&1 | tee -a "$REPORT"
    PC_RC=${PIPESTATUS[0]}
    set -e
    if [ "$PC_RC" -eq 0 ]; then pass "runtime.platform_checks"; else fail "runtime.platform_checks rc=$PC_RC"; fi
  else
    skip "runtime.platform_checks requested_skip"
  fi
fi

# ---- Runtime: single instance / process lifecycle -------------------------
log ""
log "== GUI process lifecycle / single instance =="
if [ "$SKIP_GUI" -eq 1 ] || [ -z "$EGO" ]; then
  skip "gui.lifecycle skipped=$([ "$SKIP_GUI" -eq 1 ] && echo requested || echo no_ego_browser)"
elif [ ! -x "$GUI" ]; then
  fail "gui.lifecycle binary_not_executable"
else
  GUI_HOME="$TMP/gui"
  mkdir -p "$GUI_HOME/data" "$GUI_HOME/tmp"
  LOCK="$GUI_HOME/desktop.lock"
  PORT=$(free_port)
  GUI_LOG="$GUI_HOME/first.log"
  env HOME="$HOME" EGOMCP_DATA_DIR="$GUI_HOME/data" EGOMCP_DESKTOP_LOCK="$LOCK" \
      EGOMCP_LISTEN_ADDR="127.0.0.1:$PORT" EGOMCP_EGO_BROWSER_PATH="$EGO" \
      TMPDIR="$GUI_HOME/tmp" "$GUI" >"$GUI_LOG" 2>&1 &
  GUI_PID=$!
  READY=0
  i=0
  while [ "$i" -lt 100 ]; do
    if ! kill -0 "$GUI_PID" 2>/dev/null; then break; fi
    if [ -f "$LOCK" ]; then
      SIDE_PID=$(pgrep -P "$GUI_PID" | head -1 || true)
      if [ -n "$SIDE_PID" ]; then READY=1; break; fi
    fi
    sleep 0.1
    i=$((i + 1))
  done
  if [ "$READY" -eq 1 ]; then
    pass "gui.first_instance_started gui_pid=$GUI_PID sidecar_pid=$SIDE_PID"
  else
    fail "gui.first_instance_started (lock/sidecar not observed in 10s; log tail: $(tail -3 "$GUI_LOG" 2>/dev/null | tr '\n' ' '))"
  fi
  if [ "$READY" -eq 1 ]; then
    SECOND_LOG="$GUI_HOME/second.log"
    set +e
    env HOME="$HOME" EGOMCP_DATA_DIR="$GUI_HOME/data" EGOMCP_DESKTOP_LOCK="$LOCK" \
        EGOMCP_LISTEN_ADDR="127.0.0.1:$PORT" EGOMCP_EGO_BROWSER_PATH="$EGO" \
        TMPDIR="$GUI_HOME/tmp" "$GUI" >"$SECOND_LOG" 2>&1 &
    SECOND_PID=$!
    j=0
    SECOND_EXITED=0
    while [ "$j" -lt 80 ]; do
      if ! kill -0 "$SECOND_PID" 2>/dev/null; then SECOND_EXITED=1; break; fi
      sleep 0.1
      j=$((j + 1))
    done
    if [ "$SECOND_EXITED" -ne 1 ]; then
      kill -9 "$SECOND_PID" 2>/dev/null || true
    fi
    wait "$SECOND_PID" 2>/dev/null; SECOND_RC=$?
    set -e
    if [ "$SECOND_EXITED" -eq 1 ] && grep -qi "already running\|another" "$SECOND_LOG" 2>/dev/null; then
      pass "gui.single_instance_rejects_second rc=$SECOND_RC"
    else
      fail "gui.single_instance_rejects_second exited=$SECOND_EXITED rc=$SECOND_RC log=$(tail -2 "$SECOND_LOG" 2>/dev/null | tr '\n' ' ')"
    fi
    if kill -0 "$GUI_PID" 2>/dev/null && [ "$(pgrep -P "$GUI_PID" | wc -l | tr -d ' ')" = "1" ]; then
      pass "gui.first_instance_still_running_single_sidecar"
    else
      fail "gui.first_instance_still_running_single_sidecar"
    fi
    kill -TERM "$GUI_PID" 2>/dev/null || true
    k=0
    while [ "$k" -lt 30 ] && kill -0 "$GUI_PID" 2>/dev/null; do sleep 0.1; k=$((k + 1)); done
    if kill -0 "$GUI_PID" 2>/dev/null; then kill -9 "$GUI_PID" 2>/dev/null || true; sleep 0.2; fi
    if [ -n "${SIDE_PID:-}" ]; then
      l=0
      while [ "$l" -lt 40 ] && kill -0 "$SIDE_PID" 2>/dev/null; do sleep 0.05; l=$((l + 1)); done
      if kill -0 "$SIDE_PID" 2>/dev/null; then
        fail "gui.sidecar_exits_with_gui_termination sidecar_pid=$SIDE_PID still alive"
        kill -9 "$SIDE_PID" 2>/dev/null || true
      else
        pass "gui.sidecar_exits_with_gui_termination"
      fi
    fi
    GUI_PID=""
    SIDE_PID=""
  fi
fi

log ""
log "== MANUAL checklist (real window / tray, unlock the session and verify visually) =="
manual "window.starts: 启动 EgoLiteMCP.app 后窗口显示 sidecar: 运行中、版本/pid、事件计数"
manual "window.close_resides_in_tray: 关闭窗口后进程与 sidecar 保持运行，托盘图标存在"
manual "tray.show_window: 托盘菜单“显示窗口”恢复窗口并显示实时状态"
manual "tray.quit_clean: 托盘菜单“退出”后 GUI 与 sidecar 退出且无残留进程"
manual "approval.dialog: History 页等待授权高亮 -> 打开显式确认框 -> “授权恢复/拒绝” -> 状态与提示更新（可对照 scripts/client-smoke/）"
manual "settings.risk_and_restart: 监听地址/模式风险提示、保存后服务重启与 URL 更新"
manual "macos.min_version: 在可用的最低 macOS（13/14/15）记录实际通过版本并回填 Info.plist/兼容矩阵"

log ""
log "RESULT platform=macos host=$HOST_OS/$HOST_ARCH arch=$EXPECTED runtime=tested status=$([ "$FAIL" -eq 0 ] && echo pass || echo fail)"
log "SUMMARY passed=$PASSN failed=$FAILD skipped=$SKIPN manual=$MANUALN"
log "report=$REPORT"
exit "$FAIL"