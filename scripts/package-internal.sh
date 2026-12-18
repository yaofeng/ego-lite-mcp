#!/usr/bin/env bash
# Reproducible internal (unsigned) package builder for EgoLite MCP 0.1.0-internal.1.
#
# macOS host:
#   scripts/package-internal.sh [--arch x86_64|arm64|universal]... [--all-arches] [--no-dmg]
#   -> dist/ego-lite-mcp-<ver>-macos-<arch>.zip/.dmg + SHA256SUMS.txt
#   Runs scripts/smoke-sidecar.sh against each built .app (relocated install copy,
#   desktop --print-resolution + egosmoke sidecar/IPC//mcp smoke).
#
# Windows host:
#   Use scripts/build-windows.ps1 (PowerShell) -> zip + SHA256SUMS-windows.txt + smoke.
#
# Linux/CI host (no native macOS/Windows GUI linker/SDK available):
#   Cross-builds Go sidecar+egosmoke for darwin/amd64, darwin/arm64, windows/amd64,
#   linux/amd64, creates clearly-labelled sidecar-only staging zips, and verifies
#   the installed-layout resolution + smoke using a relocated .app layout with the
#   Linux-built desktop self-check binary and local Linux sidecar. Full GUI
#   packages must still be built natively on macOS/Windows.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

VERSION="${VERSION:-0.1.0-internal.1}"
ALL_ARCHES=0
NO_DMG=0
ARCHES=()
EGO="${EGOMCP_EGO_BROWSER:-}"

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --arch) ARCHES+=("$2"); shift 2 ;;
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
mkdir -p dist build

sha256_file() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

HOST=$(uname -s)

if [ "$HOST" = "Darwin" ]; then
  if [ "$ALL_ARCHES" -eq 1 ]; then
    ARCHES=(x86_64 arm64)
  fi
  if [ "${#ARCHES[@]}" -eq 0 ]; then
    case "$(uname -m)" in
      arm64|aarch64) ARCHES=(arm64) ;;
      *) ARCHES=(x86_64) ;;
    esac
  fi
  if [ -z "$EGO" ]; then
    if command -v ego-browser >/dev/null 2>&1; then
      EGO=$(command -v ego-browser)
    elif [ -x "$ROOT/bin/fakeego" ]; then
      EGO="$ROOT/bin/fakeego"
    else
      echo "note: real ego-browser not found; building fakeego test double for smoke only"
      GOOS=darwin GOARCH=amd64 CGO_ENABLED=0 "$GO" build -trimpath -o "$ROOT/build/fakeego-smoke" ./testdata/fakeego
      EGO="$ROOT/build/fakeego-smoke"
    fi
  fi
  echo "== macOS native packaging version=$VERSION arches=${ARCHES[*]} =="
  for arch in "${ARCHES[@]}"; do
    if [ "$NO_DMG" -eq 1 ]; then
      scripts/build-macos.sh --arch "$arch" --version "$VERSION" --no-dmg
    else
      scripts/build-macos.sh --arch "$arch" --version "$VERSION"
    fi
    scripts/smoke-sidecar.sh --app dist/EgoLiteMCP.app --ego-browser "$EGO"
  done
  : > dist/SHA256SUMS.txt
  shopt -s nullglob
  for f in dist/ego-lite-mcp-"$VERSION"-macos-*.zip dist/ego-lite-mcp-"$VERSION"-macos-*.dmg; do
    echo "$(sha256_file "$f")  $(basename "$f")" >> dist/SHA256SUMS.txt
  done
  echo "== artifacts =="
  cat dist/SHA256SUMS.txt
  exit 0
fi

if [ "$HOST" = "Linux" ]; then
  echo "== Linux/CI packaging version=$VERSION (Go sidecar staging; native GUI packages require macOS/Windows host) =="
  COMMIT=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
  BUILD_TIME=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  LDFLAGS="-s -w -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Version=${VERSION} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Commit=${COMMIT} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.BuildTime=${BUILD_TIME}"
  build_target() {
    local suffix="$1" goos="$2" goarch="$3" ext="$4"
    local stagedir="$ROOT/build/sidecar-$suffix"
    rm -rf "$stagedir"; mkdir -p "$stagedir"
    GOOS="$goos" GOARCH="$goarch" CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o "$stagedir/egomcp$ext" ./cmd/egomcp
    GOOS="$goos" GOARCH="$goarch" CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o "$stagedir/egosmoke$ext" ./cmd/egosmoke
    cp packaging/sidecar-README.txt "$stagedir/README.txt"
    local zipname="ego-lite-mcp-$VERSION-sidecar-$suffix.zip"
    rm -f "dist/$zipname"
    (cd "$stagedir" && zip -q -r "$ROOT/dist/$zipname" .)
    echo "built dist/$zipname"
  }
  build_target macos-amd64 darwin amd64 ""
  build_target macos-arm64 darwin arm64 ""
  build_target windows-amd64 windows amd64 ".exe"
  build_target linux-amd64 linux amd64 ""

  # Host-runnable install-layout smoke: use the Linux sidecar staging as an
  # .app-like bundle with the desktop self-check binary (--print-resolution)
  # and a PATH-local ego-browser symlink to fakeego.
  GOOS=linux GOARCH=amd64 CGO_ENABLED=0 "$GO" build -trimpath -o "$ROOT/build/fakeego-linux" ./testdata/fakeego
  if command -v cargo >/dev/null 2>&1; then
    cargo build --manifest-path desktop/Cargo.toml >/dev/null
  fi
  if [ -x "$ROOT/desktop/target/debug/ego-lite-mcp-desktop" ]; then
    CHK="$ROOT/build/install-check/EgoLiteMCP.app"
    rm -rf "$CHK"
    mkdir -p "$CHK/Contents/MacOS" "$CHK/Contents/Resources"
    cp "$ROOT/desktop/target/debug/ego-lite-mcp-desktop" "$CHK/Contents/MacOS/EgoLiteMCP"
    cp "$ROOT/build/sidecar-linux-amd64/egomcp" "$CHK/Contents/Resources/egomcp"
    cp "$ROOT/build/sidecar-linux-amd64/egosmoke" "$CHK/Contents/Resources/egosmoke"
    cp packaging/macos/Info.plist "$CHK/Contents/Info.plist"
    cp packaging/macos/README.txt "$CHK/Contents/Resources/README.txt"
    chmod +x "$CHK/Contents/MacOS/EgoLiteMCP" "$CHK/Contents/Resources/egomcp" "$CHK/Contents/Resources/egosmoke"
    scripts/smoke-sidecar.sh --app "$CHK" --ego-browser "$ROOT/build/fakeego-linux"
  else
    echo "note: cargo/desktop self-check binary unavailable; running sidecar-only smoke"
    scripts/smoke-sidecar.sh --dir "$ROOT/build/sidecar-linux-amd64" --ego-browser "$ROOT/build/fakeego-linux" --sidecar-only
  fi

  : > dist/SHA256SUMS.txt
  for f in dist/ego-lite-mcp-"$VERSION"-sidecar-*.zip; do
    echo "$(sha256_file "$f")  $(basename "$f")" >> dist/SHA256SUMS.txt
  done
  echo "== artifacts (Go sidecar staging; full GUI package builds natively on macOS/Windows) =="
  cat dist/SHA256SUMS.txt
  exit 0
fi

echo "package-internal.sh: on $HOST use scripts/build-windows.ps1 (PowerShell) or run on macOS" >&2
exit 2
