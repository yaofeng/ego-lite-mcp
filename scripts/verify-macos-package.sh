#!/usr/bin/env bash
# Verify and stage one macOS package produced by build-macos.sh.
#
# - Checks build-info.txt and Info.plist version metadata against --version.
# - Runs `egomcp --version` / `EgoLiteMCP --version` when the package can
#   execute on this host (native arch, or x86_64 through Rosetta 2 on arm64).
# - Otherwise validates the Mach-O format/architecture statically and records
#   `verify_runtime=static ... reason=rosetta_unavailable` (or
#   foreign_arch_unavailable) in the log and VERIFICATION; runtime is never
#   claimed to have been tested in that case.
# - Copies the zip, dmg, verification, build-info and version evidence files
#   into --out for artifact upload.
#
# Usage:
#   scripts/verify-macos-package.sh --arch x86_64|arm64 --version X \
#     [--app dist/EgoLiteMCP.app] [--out release-out/macos-<arch>] \
#     [--verification dist/VERIFICATION.txt]
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
# shellcheck source=scripts/lib/arch.sh
. "$ROOT/scripts/lib/arch.sh"

ARCH=""
VERSION=""
APP="dist/EgoLiteMCP.app"
OUT=""
VERIFICATION="dist/VERIFICATION.txt"

while [ $# -gt 0 ]; do
  case "$1" in
    --arch) ARCH="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --app) APP="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --verification) VERIFICATION="$2"; shift 2 ;;
    -h|--help)
      echo "usage: scripts/verify-macos-package.sh --arch x86_64|arm64 --version X [--app PATH] [--out DIR] [--verification FILE]"
      exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

case "$ARCH" in
  x86_64|arm64) ;;
  *) echo "unsupported --arch: '${ARCH}' (use x86_64 or arm64)" >&2; exit 2 ;;
esac
if [ -z "$VERSION" ]; then
  echo "missing --version" >&2
  exit 2
fi
[ -n "$OUT" ] || OUT="release-out/macos-${ARCH}"

APP_BUILD_INFO="$APP/Contents/Resources/build-info.txt"
if [ ! -f "$APP_BUILD_INFO" ]; then
  echo "FAIL: missing $APP_BUILD_INFO" >&2
  exit 1
fi
if ! grep -qx "version=${VERSION}" "$APP_BUILD_INFO"; then
  echo "FAIL: build-info.txt does not contain version=${VERSION}" >&2
  cat "$APP_BUILD_INFO" >&2
  exit 1
fi
if [ ! -f "$APP/Contents/Info.plist" ]; then
  echo "FAIL: missing $APP/Contents/Info.plist" >&2
  exit 1
fi
plist_version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")"
if [ "$plist_version" != "$VERSION" ]; then
  echo "FAIL: Info.plist CFBundleShortVersionString=$plist_version expected=$VERSION" >&2
  exit 1
fi
echo "metadata version=$VERSION build_info=ok info_plist=ok"

mkdir -p "$OUT"
host_arch="$(uname -m)"
runtime_mode="static"
if [ "$host_arch" = "$ARCH" ]; then
  runtime_mode="tested"
elif [ "$ARCH" = "x86_64" ] && /usr/bin/arch -x86_64 /usr/bin/true >/dev/null 2>&1; then
  runtime_mode="rosetta"
fi
echo "verify arch=$ARCH runtime_mode=$runtime_mode host_arch=$host_arch"

if [ "$runtime_mode" = "static" ]; then
  for f in "$APP/Contents/MacOS/EgoLiteMCP" "$APP/Contents/Resources/egomcp" "$APP/Contents/Resources/egosmoke"; do
    fmt="$(binary_format "$f")"
    archs="$(binary_archs "$f")"
    if [ "$fmt" != "macho" ] || ! expected_arch_allows "$ARCH" "$archs"; then
      echo "STATIC FAIL: $f format=$fmt archs=$archs expected=$ARCH" >&2
      exit 1
    fi
    echo "STATIC PASS: $f format=$fmt archs=$archs expected=$ARCH"
  done
  if [ "$ARCH" = "x86_64" ]; then
    reason="rosetta_unavailable"
    why="no Rosetta 2 on $host_arch"
  else
    reason="foreign_arch_unavailable"
    why="$ARCH binary cannot run on $host_arch"
  fi
  sidecar_out="egomcp $VERSION (static metadata only; skipped runtime --version: $why)"
  echo "$sidecar_out"
  printf '%s\n' "$sidecar_out" > "$OUT/sidecar-version-macos-${ARCH}.txt"
  desktop_out="EgoLiteMCP $VERSION (static metadata only; skipped runtime --version: $why)"
  echo "$desktop_out"
  printf '%s\n' "$desktop_out" > "$OUT/desktop-version-macos-${ARCH}.txt"
  echo "verify_runtime=static arch=${ARCH} host_arch=${host_arch} format=macho metadata=ok reason=${reason}" >> "$VERIFICATION"
else
  sidecar_out="$("$APP/Contents/Resources/egomcp" --version)"
  echo "$sidecar_out"
  if [ "${sidecar_out#egomcp $VERSION }" = "$sidecar_out" ]; then
    echo "FAIL: sidecar --version mismatch (expected prefix 'egomcp $VERSION ')" >&2
    exit 1
  fi
  printf '%s\n' "$sidecar_out" > "$OUT/sidecar-version-macos-${ARCH}.txt"
  desktop_out="$("$APP/Contents/MacOS/EgoLiteMCP" --version)"
  echo "$desktop_out"
  if [ "${desktop_out#EgoLiteMCP $VERSION }" = "$desktop_out" ]; then
    echo "FAIL: desktop --version mismatch (expected prefix 'EgoLiteMCP $VERSION ')" >&2
    exit 1
  fi
  printf '%s\n' "$desktop_out" > "$OUT/desktop-version-macos-${ARCH}.txt"
  echo "verify_runtime=${runtime_mode} arch=${ARCH} host_arch=${host_arch} format=macho metadata=ok" >> "$VERIFICATION"
fi

cp "dist/ego-lite-mcp-${VERSION}-macos-${ARCH}.zip" "$OUT/"
cp "dist/ego-lite-mcp-${VERSION}-macos-${ARCH}.dmg" "$OUT/"
cp "$VERIFICATION" "$OUT/VERIFICATION-macos-${ARCH}.txt"
cp "$APP_BUILD_INFO" "$OUT/build-info-macos-${ARCH}.txt"
ls -l "$OUT"
