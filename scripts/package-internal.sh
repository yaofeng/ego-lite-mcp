#!/usr/bin/env bash
# Reproducible internal (unsigned) package builder for EgoLite MCP 0.1.0-internal.2.
#
# macOS host:
#   scripts/package-internal.sh [--arch x86_64|arm64|universal]... [--all-arches] [--no-dmg]
#   - Builds each requested arch (or both with --all-arches).
#   - Runs smoke-sidecar.sh on the relocated .app:
#       host-runnable arch  -> full runtime smoke (must pass, otherwise exit 1)
#       foreign arch        -> static validation only, marked "PENDING real run"
#   - Always writes a complete dist/SHA256SUMS.txt (all built artifacts for all
#     requested arches, even if one arch's smoke/build failed) and
#     dist/VERIFICATION.txt (per-arch runtime=tested|pending|none + status).
#
# Windows host: use scripts/build-windows.ps1 (PowerShell).
#
# Linux/CI host (no native macOS/Windows GUI linker):
#   Cross-builds Go sidecar+egosmoke for darwin/amd64, darwin/arm64,
#   windows/amd64, linux/amd64 with build-info.txt, creates clearly-labelled
#   sidecar-only staging zips, statically validates foreign Mach-O/PE packages
#   and dynamically smokes the host Linux sidecar + relocated .app layout.
#   Always writes dist/SHA256SUMS.txt and dist/VERIFICATION.txt. Full GUI
#   packages must be built natively on macOS/Windows.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
# shellcheck source=scripts/lib/arch.sh
. "$ROOT/scripts/lib/arch.sh"

VERSION="${VERSION:-0.1.0-internal.2}"
ALL_ARCHES=0
NO_DMG=0
ARCHES=""
EGO="${EGOMCP_EGO_BROWSER:-}"

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --arch) ARCHES="${ARCHES}${ARCHES:+ }$2"; shift 2 ;;
    --all-arches) ALL_ARCHES=1; shift ;;
    --no-dmg) NO_DMG=1; shift ;;
    --ego-browser) EGO="$2"; shift 2 ;;
    -h|--help)
      echo "usage: scripts/package-internal.sh [--version X] [--arch x86_64|arm64|universal]... [--all-arches] [--no-dmg] [--ego-browser PATH]"
      exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

GO=${GO:-go}
COMMIT=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
BUILD_TIME=$(date -u +%Y-%m-%dT%H:%M:%SZ)
HOST_OS=$(host_os)
HOST_ARCH=$(host_arch)
mkdir -p dist build

HOST=$(uname -s)

if [ "$HOST" = "Darwin" ]; then
  if [ "$ALL_ARCHES" -eq 1 ]; then
    ARCHES="x86_64 arm64"
  fi
  if [ -z "$ARCHES" ]; then
    case "$HOST_ARCH" in
      arm64) ARCHES="arm64" ;;
      *) ARCHES="x86_64" ;;
    esac
  fi
  if [ -z "$EGO" ]; then
    if command -v ego-browser >/dev/null 2>&1; then
      EGO=$(command -v ego-browser)
    elif [ -x "$ROOT/bin/fakeego" ]; then
      EGO="$ROOT/bin/fakeego"
    else
      echo "note: real ego-browser not found; building host-arch fakeego test double for smoke only"
      fake_goarch=amd64
      [ "$HOST_ARCH" = "arm64" ] && fake_goarch=arm64
      GOOS=darwin GOARCH="$fake_goarch" CGO_ENABLED=0 "$GO" build -trimpath -o "$ROOT/build/fakeego-smoke" ./testdata/fakeego
      EGO="$ROOT/build/fakeego-smoke"
    fi
  fi
  echo "== macOS native packaging version=$VERSION arches=$ARCHES host=$HOST_OS/$HOST_ARCH =="
  FAIL=0
  REPORT="$ROOT/build/package-report.txt"
  : > "$REPORT"
  BUILT_LIST=""
  for arch in $ARCHES; do
    echo "== building arch=$arch =="
    build_ok=1
    if [ "$NO_DMG" -eq 1 ]; then
      if ! scripts/build-macos.sh --arch "$arch" --version "$VERSION" --no-dmg; then build_ok=0; fi
    else
      if ! scripts/build-macos.sh --arch "$arch" --version "$VERSION"; then build_ok=0; fi
    fi
    if [ "$build_ok" -ne 1 ]; then
      echo "arch=$arch build=failed smoke=skipped runtime=none status=fail" >> "$REPORT"
      FAIL=1
      continue
    fi
    ZIP="dist/ego-lite-mcp-$VERSION-macos-$arch.zip"
    DMG="dist/ego-lite-mcp-$VERSION-macos-$arch.dmg"
    [ -f "$ZIP" ] && BUILT_LIST="${BUILT_LIST}${ZIP}"$'\n'
    [ "$NO_DMG" -eq 0 ] && [ -f "$DMG" ] && BUILT_LIST="${BUILT_LIST}${DMG}"$'\n'
    if SHOT=$(scripts/smoke-sidecar.sh --app dist/EgoLiteMCP.app --ego-browser "$EGO" --expected-arch "$arch" 2>&1); then
      smoke_rc=0
    else
      smoke_rc=$?
    fi
    printf '%s\n' "$SHOT"
    RESULT_LINE=$(printf '%s\n' "$SHOT" | grep '^RESULT ' | tail -1 || true)
    if [ "$smoke_rc" -ne 0 ]; then
      echo "arch=$arch build=ok ${RESULT_LINE:-runtime=none status=fail} smoke=failed" >> "$REPORT"
      FAIL=1
    else
      echo "arch=$arch build=ok ${RESULT_LINE:-runtime=unknown status=pass}" >> "$REPORT"
    fi
  done

  # Complete checksum manifest for every built artifact (generated even on failure).
  write_sha256_manifest_list dist/SHA256SUMS.txt "$BUILT_LIST" >/dev/null
  {
    echo "EgoLite MCP internal package verification"
    echo "version=$VERSION commit=$COMMIT"
    echo "host=$HOST_OS/$HOST_ARCH build_time=$BUILD_TIME"
    echo "manifest=dist/SHA256SUMS.txt"
    cat "$REPORT"
  } > dist/VERIFICATION.txt
  echo "== checksums (dist/SHA256SUMS.txt) =="
  cat dist/SHA256SUMS.txt
  echo "== verification (dist/VERIFICATION.txt) =="
  cat dist/VERIFICATION.txt
  if [ "$FAIL" -ne 0 ]; then
    echo "FAIL: one or more requested arch builds or runtime smoke checks failed (manifest/verification still generated)" >&2
    exit 1
  fi
  echo "ALL REQUESTED ARCHES OK (runtime tested where host-runnable; foreign arch marked PENDING real run)"
  exit 0
fi

if [ "$HOST" = "Linux" ]; then
  echo "== Linux/CI packaging version=$VERSION host=$HOST_OS/$HOST_ARCH (Go sidecar staging; native GUI packages require macOS/Windows host) =="
  LDFLAGS="-s -w -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Version=${VERSION} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Commit=${COMMIT} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.BuildTime=${BUILD_TIME}"
  BUILT_LIST=""
  REPORT="$ROOT/build/package-report.txt"
  : > "$REPORT"
  FAIL=0

  build_target() {
    local suffix="$1" goos="$2" goarch="$3" ext="$4" platform="$5" arch_norm="$6"
    local stagedir="$ROOT/build/sidecar-$suffix"
    rm -rf "$stagedir"; mkdir -p "$stagedir"
    GOOS="$goos" GOARCH="$goarch" CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o "$stagedir/egomcp$ext" ./cmd/egomcp
    GOOS="$goos" GOARCH="$goarch" CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o "$stagedir/egosmoke$ext" ./cmd/egosmoke
    cat > "$stagedir/build-info.txt" <<INFO
version=${VERSION}
arch=${arch_norm}
platform=${platform}
commit=${COMMIT}
build_time=${BUILD_TIME}
INFO
    sed "s/0\.1\.0-internal\.2/${VERSION}/g" packaging/sidecar-README.txt > "$stagedir/README.txt"
    local zipname="ego-lite-mcp-$VERSION-sidecar-$suffix.zip"
    rm -f "dist/$zipname"
    (cd "$stagedir" && zip -q -r "$ROOT/dist/$zipname" .)
    BUILT_LIST="${BUILT_LIST}${ROOT}/dist/${zipname}"$'\n'
    echo "built dist/$zipname"
  }
  build_target macos-amd64 darwin amd64 "" macos x86_64
  build_target macos-arm64 darwin arm64 "" macos arm64
  build_target windows-amd64 windows amd64 ".exe" windows x86_64
  build_target linux-amd64 linux amd64 "" linux x86_64

  GOOS=linux GOARCH=amd64 CGO_ENABLED=0 "$GO" build -trimpath -o "$ROOT/build/fakeego-linux" ./testdata/fakeego

  # Static validation for foreign sidecar packages; dynamic smoke for host ELF.
  smoke_one() {
    local label="$1" arch="$2" ego_arg="$3"
    shift 3
    if SHOT=$(scripts/smoke-sidecar.sh "$@" --expected-arch "$arch" ${ego_arg:+--ego-browser "$ego_arg"} 2>&1); then rc=0; else rc=$?; fi
    printf '%s\n' "$SHOT"
    local RESULT_LINE
    RESULT_LINE=$(printf '%s\n' "$SHOT" | grep '^RESULT ' | tail -1 || true)
    if [ "$rc" -ne 0 ]; then
      echo "target=$label build=ok ${RESULT_LINE:-runtime=none status=fail} smoke=failed" >> "$REPORT"
      FAIL=1
    else
      echo "target=$label build=ok ${RESULT_LINE:-runtime=unknown status=pass}" >> "$REPORT"
    fi
  }
  smoke_one macos-amd64 x86_64 "" --dir "$ROOT/build/sidecar-macos-amd64"
  smoke_one macos-arm64 arm64 "" --dir "$ROOT/build/sidecar-macos-arm64"
  smoke_one windows-amd64 x86_64 "" --dir "$ROOT/build/sidecar-windows-amd64"
  smoke_one linux-amd64 x86_64 "$ROOT/build/fakeego-linux" --dir "$ROOT/build/sidecar-linux-amd64"

  # Host-runnable install-layout smoke: .app-style layout with the Linux desktop
  # self-check binary (--print-resolution) + Linux sidecar/egosmoke + build-info.
  if command -v cargo >/dev/null 2>&1; then
    EGOMCP_VERSION="$VERSION" EGOMCP_COMMIT="$COMMIT" EGOMCP_BUILD_TIME="$BUILD_TIME" \
      cargo build --manifest-path desktop/Cargo.toml >/dev/null
  fi
  if [ -x "$ROOT/desktop/target/debug/ego-lite-mcp-desktop" ]; then
    CHK="$ROOT/build/install-check/EgoLiteMCP.app"
    rm -rf "$CHK"
    mkdir -p "$CHK/Contents/MacOS" "$CHK/Contents/Resources"
    cp "$ROOT/desktop/target/debug/ego-lite-mcp-desktop" "$CHK/Contents/MacOS/EgoLiteMCP"
    cp "$ROOT/build/sidecar-linux-amd64/egomcp" "$CHK/Contents/Resources/egomcp"
    cp "$ROOT/build/sidecar-linux-amd64/egosmoke" "$CHK/Contents/Resources/egosmoke"
    cp "$ROOT/build/sidecar-linux-amd64/build-info.txt" "$CHK/Contents/Resources/build-info.txt"
    sed "s/0\.1\.0-internal\.2/${VERSION}/g" packaging/macos/Info.plist > "$CHK/Contents/Info.plist"
    cp packaging/icons/EgoLiteMCP.icns "$CHK/Contents/Resources/EgoLiteMCP.icns"
    sed "s/0\.1\.0-internal\.2/${VERSION}/g" packaging/macos/README.txt > "$CHK/Contents/Resources/README.txt"
    chmod +x "$CHK/Contents/MacOS/EgoLiteMCP" "$CHK/Contents/Resources/egomcp" "$CHK/Contents/Resources/egosmoke"
    smoke_one linux-install-layout x86_64 "$ROOT/build/fakeego-linux" --app "$CHK"
  else
    echo "note: cargo/desktop self-check binary unavailable; skipping relocated .app layout check"
  fi

  write_sha256_manifest_list dist/SHA256SUMS.txt "$BUILT_LIST" >/dev/null
  {
    echo "EgoLite MCP internal package verification (Linux/CI Go sidecar staging + install-layout smoke)"
    echo "version=$VERSION commit=$COMMIT"
    echo "host=$HOST_OS/$HOST_ARCH build_time=$BUILD_TIME"
    echo "note=foreign Mach-O/PE sidecar packages were statically validated only; native GUI packages must be built on macOS/Windows and marked pending real run there"
    echo "manifest=dist/SHA256SUMS.txt"
    cat "$REPORT"
  } > dist/VERIFICATION.txt
  echo "== checksums (dist/SHA256SUMS.txt) =="
  cat dist/SHA256SUMS.txt
  echo "== verification (dist/VERIFICATION.txt) =="
  cat dist/VERIFICATION.txt
  if [ "$FAIL" -ne 0 ]; then
    echo "FAIL: one or more sidecar builds or smoke checks failed (manifest/verification still generated)" >&2
    exit 1
  fi
  echo "LINUX/CI STAGING OK (host-runnable targets tested; foreign targets static-validated and pending real run)"
  exit 0
fi

echo "package-internal.sh: on $HOST use scripts/build-windows.ps1 (PowerShell) or run on macOS" >&2
exit 2
