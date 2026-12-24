#!/usr/bin/env bash
# Build an unsigned internal macOS package for EgoLite MCP:
#   EgoLiteMCP.app (GPUI desktop + embedded egomcp + egosmoke + Info.plist)
#   dist/ego-lite-mcp-<version>-macos-<arch>.zip (+ .dmg when hdiutil available)
#
# Run on macOS (Intel or Apple Silicon). Usage:
#   scripts/build-macos.sh [--arch x86_64|arm64|universal] [--version 0.1.0-internal.2] [--no-dmg]
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

VERSION="${VERSION:-0.1.0-internal.2}"
ARCH="$(uname -m)"
NO_DMG=0
while [ $# -gt 0 ]; do
  case "$1" in
    --arch) ARCH="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --no-dmg) NO_DMG=1; shift ;;
    -h|--help) echo "usage: scripts/build-macos.sh [--arch x86_64|arm64|universal] [--version X] [--no-dmg]"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [ "$(uname -s)" != "Darwin" ]; then
  echo "build-macos.sh must run on macOS (native cargo/GPUI link); for Go-only staging on Linux use scripts/package-internal.sh" >&2
  exit 2
fi

GO=${GO:-go}
CARGO=${CARGO:-cargo}
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
COMMIT=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
BUILD_TIME=$(date -u +%Y-%m-%dT%H:%M:%SZ)
LDFLAGS="-s -w -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Version=${VERSION} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Commit=${COMMIT} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.BuildTime=${BUILD_TIME}"

case "$ARCH" in
  x86_64|amd64) ARCH="x86_64"; GOARCH="amd64"; TRIPLE="x86_64-apple-darwin" ;;
  arm64|aarch64) ARCH="arm64"; GOARCH="arm64"; TRIPLE="aarch64-apple-darwin" ;;
  universal) GOARCH=""; TRIPLE="" ;;
  *) echo "unsupported arch: $ARCH (use x86_64, arm64 or universal)" >&2; exit 2 ;;
esac

build_arch() {
  local arch="$1" goarch="$2" triple="$3" work="$4"
  rm -rf "$work"
  mkdir -p "$work"
  GOOS=darwin GOARCH="$goarch" CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o "$work/egomcp" ./cmd/egomcp
  GOOS=darwin GOARCH="$goarch" CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o "$work/egosmoke" ./cmd/egosmoke
  EGOMCP_VERSION="$VERSION" EGOMCP_COMMIT="$COMMIT" EGOMCP_BUILD_TIME="$BUILD_TIME" \
    "$CARGO" build --release --locked --manifest-path desktop/Cargo.toml --target "$triple"
  cp "desktop/target/${triple}/release/ego-lite-mcp-desktop" "$work/EgoLiteMCP"
  chmod +x "$work/EgoLiteMCP" "$work/egomcp" "$work/egosmoke"
}

WORK="build/macos-${ARCH}"
if [ "$ARCH" = "universal" ]; then
  build_arch x86_64 amd64 x86_64-apple-darwin "build/macos-x86_64"
  build_arch arm64 arm64 aarch64-apple-darwin "build/macos-arm64"
  rm -rf "$WORK"; mkdir -p "$WORK"
  lipo -create build/macos-x86_64/EgoLiteMCP build/macos-arm64/EgoLiteMCP -output "$WORK/EgoLiteMCP"
  lipo -create build/macos-x86_64/egomcp build/macos-arm64/egomcp -output "$WORK/egomcp"
  lipo -create build/macos-x86_64/egosmoke build/macos-arm64/egosmoke -output "$WORK/egosmoke"
  chmod +x "$WORK/EgoLiteMCP" "$WORK/egomcp" "$WORK/egosmoke"
else
  build_arch "$ARCH" "$GOARCH" "$TRIPLE" "$WORK"
fi

APP="dist/EgoLiteMCP.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$WORK/EgoLiteMCP" "$APP/Contents/MacOS/EgoLiteMCP"
cp "$WORK/egomcp" "$APP/Contents/Resources/egomcp"
cp "$WORK/egosmoke" "$APP/Contents/Resources/egosmoke"
cp packaging/macos/Info.plist "$APP/Contents/Info.plist"
cp packaging/icons/EgoLiteMCP.icns "$APP/Contents/Resources/EgoLiteMCP.icns"
# README text follows the package version (internal default or tag-derived).
sed "s/0\.1\.0-internal\.2/${VERSION}/g" packaging/macos/README.txt > "$APP/Contents/Resources/README.txt"
cat > "$APP/Contents/Resources/build-info.txt" <<INFO
version=${VERSION}
arch=${ARCH}
commit=${COMMIT}
build_time=${BUILD_TIME}
platform=macos
deployment_target=${MACOSX_DEPLOYMENT_TARGET}
INFO
chmod +x "$APP/Contents/MacOS/EgoLiteMCP" "$APP/Contents/Resources/egomcp" "$APP/Contents/Resources/egosmoke"

# Info.plist version follows the requested package version.
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString ${VERSION}" "$APP/Contents/Info.plist" >/dev/null 2>&1 || true

ZIP="dist/ego-lite-mcp-${VERSION}-macos-${ARCH}.zip"
rm -f "$ZIP"
if command -v ditto >/dev/null 2>&1; then
  ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"
else
  (cd dist && zip -qry -y "$(basename "$ZIP")" EgoLiteMCP.app)
fi

DMG=""
if [ "$NO_DMG" -eq 0 ] && command -v hdiutil >/dev/null 2>&1; then
  DMG="dist/ego-lite-mcp-${VERSION}-macos-${ARCH}.dmg"
  STAGE="build/dmg-${ARCH}"
  rm -rf "$STAGE" "$DMG"
  mkdir -p "$STAGE"
  cp -R "$APP" "$STAGE/EgoLiteMCP.app"
  sed "s/0\.1\.0-internal\.2/${VERSION}/g" packaging/macos/README.txt > "$STAGE/README.txt"
  ln -s /Applications "$STAGE/Applications"
  hdiutil create -volname "EgoLite MCP Internal ${VERSION}" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
fi

echo "== built unsigned internal macOS package =="
echo "app:  $APP"
echo "zip:  $ZIP"
[ -n "$DMG" ] && echo "dmg:  $DMG"
if [ "$ARCH" = "universal" ]; then
  echo "archs: $(lipo -archs "$APP/Contents/MacOS/EgoLiteMCP")"
else
  echo "arch:  $ARCH ($(file -b "$APP/Contents/MacOS/EgoLiteMCP" | head -c 120))"
fi
echo "version: $VERSION commit: $COMMIT built: $BUILD_TIME (unsigned; internal testing only)"
