#!/usr/bin/env bash
# Task 19 reproducible Intel Mac / real ego-lite verification entry.
#
# Runs the core real-ego checks against an isolated sidecar data dir, loopback
# test page, temporary API key and self-created egomcp-sess_* Spaces:
#   1. scripts/lib/platform_checks.py
#      doctor, 18-tool surface, full core chain + handoff/approval + fresh
#      snapshot, 4 concurrent sessions (no cross-page markers), timeout and
#      cancel/cancel_children process-tree cleanup, allowlist redirect block,
#      Space count before/after (all real-ego assertions).
#   2. scripts/e2e_m1.py --ego-browser <ego>
#      full 22-tool chain incl. advanced page_evaluate/cdp/file_upload/
#      file_download, legacy stateful protocol and audit redaction checks.
#
# By default a real `ego-browser` CLI is required. `--allow-fake-ego` is only
# for script self-tests on Linux/CI (uses bin/fakeego; page-content, redirect
# and Space-count assertions are reported as SKIP, never as PASS).
#
# Usage:
#   scripts/verify-real-ego.sh --ego-browser "$(command -v ego-browser)"
#   scripts/verify-real-ego.sh --allow-fake-ego           # CI self-test
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
# shellcheck source=scripts/lib/arch.sh
. "$ROOT/scripts/lib/arch.sh"

EGO="${EGOMCP_EGO_BROWSER_PATH:-}"
OUT="${VERIFY_OUT:-$ROOT/build/verify-real-ego}"
GO=${GO:-go}
ALLOW_FAKE=0
KEEP=0
SKIP_E2E=0
EXPECT_VERSION="${EXPECT_VERSION:-}"
EXPECT_COMMIT="${EXPECT_COMMIT:-}"

while [ $# -gt 0 ]; do
  case "$1" in
    --ego-browser) EGO="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --expect-version) EXPECT_VERSION="$2"; shift 2 ;;
    --expect-commit) EXPECT_COMMIT="$2"; shift 2 ;;
    --allow-fake-ego) ALLOW_FAKE=1; shift ;;
    --skip-e2e) SKIP_E2E=1; shift ;;
    --keep) KEEP=1; shift ;;
    -h|--help)
      echo "usage: scripts/verify-real-ego.sh [--ego-browser PATH] [--out DIR] [--expect-version V] [--expect-commit SHA] [--allow-fake-ego] [--skip-e2e] [--keep]"
      exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

HOST_OS=$(host_os)
HOST_ARCH=$(host_arch)
VERSION="${VERSION:-0.1.0-internal.2}"
BUILD_COMMIT=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
BUILD_TIME=$(date -u +%Y-%m-%dT%H:%M:%SZ)
LDFLAGS="-X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Version=${VERSION} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.Commit=${BUILD_COMMIT} -X github.com/yaofeng/ego-lite-mcp/internal/buildinfo.BuildTime=${BUILD_TIME}"
echo "== host =="
uname -a
echo "host=$HOST_OS/$HOST_ARCH"
echo "build version=$VERSION commit=$BUILD_COMMIT"
mkdir -p "$OUT" bin

if ! command -v "$GO" >/dev/null 2>&1; then
  echo "note: go toolchain not found; using existing bin/egomcp, bin/egosmoke, bin/testpage if present"
fi
if command -v "$GO" >/dev/null 2>&1; then
  echo "== build Go binaries ($("$GO" version)) =="
  # Embed version/commit/build time so `--expect-commit`/`--expect-version`
  # checks against the freshly built sidecar match the current checkout.
  CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o bin/egomcp ./cmd/egomcp
  CGO_ENABLED=0 "$GO" build -trimpath -ldflags "$LDFLAGS" -o bin/egosmoke ./cmd/egosmoke
  CGO_ENABLED=0 "$GO" build -trimpath -o bin/testpage ./cmd/testpage
  CGO_ENABLED=0 "$GO" build -trimpath -o bin/fakeego ./testdata/fakeego
fi
for b in bin/egomcp bin/egosmoke bin/testpage; do
  if [ ! -x "$b" ]; then
    echo "FAIL: missing executable $b (install Go >= 1.26 or build the binaries first)" >&2
    exit 2
  fi
done

if [ -z "$EGO" ]; then
  if command -v ego-browser >/dev/null 2>&1; then
    EGO=$(command -v ego-browser)
  elif [ "$ALLOW_FAKE" -eq 1 ] && [ -x bin/fakeego ]; then
    EGO="$ROOT/bin/fakeego"
  elif [ -x "$HOME/.local/bin/ego-browser" ]; then
    EGO="$HOME/.local/bin/ego-browser"
  else
    echo "FAIL: real ego-browser not found (pass --ego-browser PATH or set EGOMCP_EGO_BROWSER_PATH)." >&2
    echo "      For a Linux/CI script self-test use --allow-fake-ego." >&2
    exit 2
  fi
fi
if [ ! -x "$EGO" ]; then
  echo "FAIL: ego-browser not executable: $EGO" >&2
  exit 2
fi
IS_FAKE=0
case "$(basename "$EGO" | tr '[:upper:]' '[:lower:]')" in
  *fakeego*) IS_FAKE=1 ;;
esac
if [ "$IS_FAKE" -eq 1 ] && [ "$ALLOW_FAKE" -ne 1 ]; then
  echo "FAIL: $EGO is the fakeego test double; pass a real ego-browser (or --allow-fake-ego for a self-test)" >&2
  exit 2
fi

echo "== environment =="
echo "ego_browser=$EGO"
EGO_VERSION=$("$EGO" --version 2>&1 | tail -1 || true)
echo "ego_browser_version=$EGO_VERSION"
if command -v sw_vers >/dev/null 2>&1; then
  echo "macos=$(sw_vers -productVersion) build=$(sw_vers -buildVersion)"
  echo "chip=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)"
fi
if command -v git >/dev/null 2>&1; then
  echo "git_commit=$(git rev-parse HEAD 2>/dev/null || echo unknown)"
fi
"$ROOT/bin/egomcp" --version 2>&1 | tail -1 || true
echo "fake_ego=$IS_FAKE"

REPORT="$OUT/report.txt"
: > "$REPORT"
{
  echo "EgoLite MCP Task 19 real-ego verification"
  echo "host=$HOST_OS/$HOST_ARCH"
  echo "ego_browser=$EGO"
  echo "ego_browser_version=$EGO_VERSION"
  echo "fake_ego=$IS_FAKE"
  echo "started_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
} >> "$REPORT"

FAIL=0
PC_ARGS=(--egomcp "$ROOT/bin/egomcp" --ego-browser "$EGO" --out "$OUT/platform-checks.json")
if [ "$ALLOW_FAKE" -eq 1 ]; then PC_ARGS+=(--allow-fake-ego); fi
if [ "$KEEP" -eq 1 ]; then PC_ARGS+=(--keep); fi
if [ -n "$EXPECT_VERSION" ]; then PC_ARGS+=(--expect-version "$EXPECT_VERSION"); fi
if [ -n "$EXPECT_COMMIT" ]; then PC_ARGS+=(--expect-commit "$EXPECT_COMMIT"); fi

echo
echo "== platform_checks.py (doctor / core chain / 4 concurrency / cancel / domain / cleanup) =="
set +e
python3 "$ROOT/scripts/lib/platform_checks.py" "${PC_ARGS[@]}" 2>&1 | tee "$OUT/platform-checks.log"
PC_RC=${PIPESTATUS[0]}
set -e
echo "platform_checks_rc=$PC_RC" >> "$REPORT"
if [ "$PC_RC" -ne 0 ]; then FAIL=1; fi

if [ "$SKIP_E2E" -eq 0 ]; then
  echo
  echo "== e2e_m1.py (22 tools incl. advanced / legacy stateful / audit) =="
  set +e
  python3 "$ROOT/scripts/e2e_m1.py" --ego-browser "$EGO" 2>&1 | tee "$OUT/e2e-m1.log"
  E2E_RC=${PIPESTATUS[0]}
  set -e
  echo "e2e_m1_rc=$E2E_RC" >> "$REPORT"
  if [ "$E2E_RC" -ne 0 ]; then FAIL=1; fi
else
  echo "e2e_m1=skipped" >> "$REPORT"
fi

if [ "$IS_FAKE" -eq 1 ]; then
  echo "note: fakeego self-test: real page-content, redirect-block and Space-count assertions were SKIPped" >> "$REPORT"
fi
{
  echo "finished_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "result=$([ "$FAIL" -eq 0 ] && echo pass || echo fail)"
} >> "$REPORT"

echo
if [ "$FAIL" -eq 0 ]; then
  if [ "$IS_FAKE" -eq 1 ]; then
    echo "RESULT task19 fake_ego_self_test=1 status=pass (real-ego assertions skipped; run with real ego-browser on macOS)"
  else
    echo "RESULT task19 fake_ego=0 status=pass"
  fi
else
  echo "RESULT task19 status=fail"
fi
echo "report: $REPORT"
exit "$FAIL"