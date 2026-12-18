#!/usr/bin/env bash
# Reproducible S1 verification script.
#
# Works on Linux (Go tests + Rust IPC/sidecar tests only) and on macOS
# (additionally builds the GPUI desktop shell and checks that SIGKILLing the
# GUI makes the sidecar exit on stdin EOF within 2 seconds).
#
# Manual tray checks are still required on macOS; the script prints them.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$(pwd)
GO=${GO:-go}
CARGO=${CARGO:-cargo}

echo "== host =="
uname -a
"$CARGO" --version
rustc --version

if command -v "$GO" >/dev/null 2>&1; then
  "$GO" version
  echo
  echo "== build go binaries =="
  mkdir -p bin
  CGO_ENABLED=0 "$GO" build -trimpath -o bin/egomcp ./cmd/egomcp
  CGO_ENABLED=0 "$GO" build -trimpath -o bin/testpage ./cmd/testpage
  CGO_ENABLED=0 "$GO" build -trimpath -o bin/fakeego ./testdata/fakeego

  echo
  echo "== go test ./... (plus testdata/fakeego, which ./... skips) =="
  "$GO" test ./...
  "$GO" test ./testdata/fakeego
else
  echo "go toolchain not found: skipping Go build/tests (install Go >= 1.26 for the full run)"
  if [ ! -x bin/egomcp ] || [ ! -x bin/fakeego ]; then
    echo "FAIL: go toolchain missing and bin/egomcp or bin/fakeego not present (unpack the darwin binaries into bin/)"
    exit 1
  fi
fi

echo
echo "== cargo test --manifest-path desktop/Cargo.toml =="
"$CARGO" test --manifest-path desktop/Cargo.toml

echo
echo "== package script regression tests (arch-aware smoke/manifest) =="
"$ROOT/scripts/test-package-scripts.sh"

if [ "$(uname -s)" != "Darwin" ]; then
  echo
  echo "== GUI build/runtime checks skipped on $(uname -s); run this script on macOS for the S1 GUI checks =="
  exit 0
fi

echo
echo "== cargo build (macOS GUI) =="
"$CARGO" build --manifest-path desktop/Cargo.toml
BIN="$ROOT/desktop/target/debug/ego-lite-mcp-desktop"
if [ ! -x "$BIN" ]; then
  echo "FAIL: desktop binary not found at $BIN"
  exit 1
fi

echo
echo "== kill -9 GUI -> sidecar must exit within 2s =="
LOG=$(mktemp -t egomcp-s1-gui)
EGOMCP_BIN="$ROOT/bin/egomcp" EGOMCP_EGO_BROWSER_PATH="$ROOT/bin/fakeego" \
  "$BIN" >"$LOG" 2>&1 &
GUI_PID=$!
sleep 2
if ! kill -0 "$GUI_PID" 2>/dev/null; then
  echo "FAIL: GUI exited early; log:"
  cat "$LOG"
  exit 1
fi
SIDE_PID=$(pgrep -P "$GUI_PID" | head -1 || true)
if [ -z "$SIDE_PID" ]; then
  echo "FAIL: no sidecar child process found under GUI pid $GUI_PID; log:"
  cat "$LOG"
  kill -9 "$GUI_PID" 2>/dev/null || true
  exit 1
fi
echo "GUI pid=$GUI_PID sidecar pid=$SIDE_PID"
kill -9 "$GUI_PID"
EXITED=0
for _ in $(seq 1 40); do
  if ! kill -0 "$SIDE_PID" 2>/dev/null; then
    EXITED=1
    break
  fi
  sleep 0.05
done
if [ "$EXITED" -ne 1 ]; then
  echo "FAIL: sidecar $SIDE_PID still alive 2s after GUI SIGKILL"
  kill -9 "$SIDE_PID" 2>/dev/null || true
  exit 1
fi
echo "PASS: sidecar exited within 2s after GUI SIGKILL"
echo "GUI log: $LOG"

echo
echo "Manual tray checklist (still required on the Intel Mac):"
echo "  1. Launch: EGOMCP_BIN=$ROOT/bin/egomcp EGOMCP_EGO_BROWSER_PATH=$ROOT/bin/fakeego $BIN"
echo "  2. Window shows 'sidecar: 运行中', version 0.1.0-internal.1, pid, event #1 service.started."
echo "  3. Tray menu shows 显示窗口 / 退出."
echo "  4. Click the red close button: window disappears, process + sidecar stay alive."
echo "  5. Tray 显示窗口: window returns and shows live status."
echo "  6. Tray 退出: app exits and 'pgrep -fl egomcp' is empty (no fakeego left)."