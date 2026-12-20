#!/usr/bin/env bash
# Regression tests for packaging/smoke script architecture handling:
#  1. host/binary format+arch detection helpers;
#  2. foreign-arch package: static validation only, marked PENDING real run
#     (exit 0), --require-run rejects foreign package (non-zero);
#  3. static arch/build-info mismatch is rejected;
#  4. host-runnable package with working binaries runs desktop resolution +
#     egosmoke and reports runtime=tested status=pass;
#  5. host-runnable package whose egomcp fails at runtime must fail non-zero
#     (RESULT runtime=tested ... status=fail);
#  6. complete SHA-256 manifest helper (args and newline-list forms).
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
# shellcheck source=scripts/lib/arch.sh
. "$ROOT/scripts/lib/arch.sh"

GO=${GO:-go}
CARGO=${CARGO:-cargo}
HOST_OS=$(host_os)
HOST_ARCH=$(host_arch)
case "$HOST_ARCH" in
  x86_64) FOREIGN_ARCH="arm64"; FOREIGN_GOARCH="arm64" ;;
  arm64) FOREIGN_ARCH="x86_64"; FOREIGN_GOARCH="amd64" ;;
  *) echo "FAIL: unsupported test host arch: $HOST_ARCH" >&2; exit 1 ;;
esac

TMP="$ROOT/build/script-tests.$$"
rm -rf "$TMP"
mkdir -p "$TMP"
cleanup() { rm -rf "$TMP"; }
trap cleanup EXIT

PASS_COUNT=0
pass() { PASS_COUNT=$((PASS_COUNT + 1)); echo "PASS  $1"; }
fail() { echo "FAIL  $1" >&2; exit 1; }

expect_contains() {
  local text="$1" needle="$2" label="$3"
  printf '%s' "$text" | grep -qF -- "$needle" || fail "$label: output missing '$needle': $text"
}
expect_not_contains() {
  local text="$1" needle="$2" label="$3"
  if printf '%s' "$text" | grep -qF -- "$needle"; then fail "$label: output unexpectedly contains '$needle': $text"; fi
}
assert_eq() {
  [ "$1" = "$2" ] || fail "$3: got '$1' want '$2'"
}

# Build host + foreign Mach-O fixtures (cached by Go).
env -u GOOS -u GOARCH CGO_ENABLED=0 "$GO" build -trimpath -o "$TMP/host-egomcp" ./cmd/egomcp
env -u GOOS -u GOARCH CGO_ENABLED=0 "$GO" build -trimpath -o "$TMP/host-egosmoke" ./cmd/egosmoke
env -u GOOS -u GOARCH CGO_ENABLED=0 "$GO" build -trimpath -o "$TMP/host-fakeego" ./testdata/fakeego
GOOS=darwin GOARCH="$FOREIGN_GOARCH" CGO_ENABLED=0 "$GO" build -trimpath -o "$TMP/foreign-egomcp" ./cmd/egomcp
GOOS=darwin GOARCH="$FOREIGN_GOARCH" CGO_ENABLED=0 "$GO" build -trimpath -o "$TMP/foreign-egosmoke" ./cmd/egosmoke

# Desktop self-check binary (--print-resolution / --version) for host-run
# dynamic tests. Fixture packages use the internal default version, so make
# sure the cached binary was built with the same embedded version.
FIXTURE_VERSION="0.1.0-internal.2"
DESKTOP="$ROOT/desktop/target/debug/ego-lite-mcp-desktop"
if [ ! -x "$DESKTOP" ] || ! "$DESKTOP" --version 2>/dev/null | grep -qF "EgoLiteMCP ${FIXTURE_VERSION} "; then
  EGOMCP_VERSION="$FIXTURE_VERSION" EGOMCP_COMMIT=script-test \
    EGOMCP_BUILD_TIME=2026-12-19T00:00:00Z \
    "$CARGO" build --manifest-path desktop/Cargo.toml >/dev/null 2>&1 || fail "cannot build desktop self-check binary with cargo"
fi
[ -x "$DESKTOP" ] || fail "desktop self-check binary missing: $DESKTOP"

case "$HOST_OS" in
  Darwin) HOST_FMT="macho" ;;
  Linux) HOST_FMT="elf" ;;
  *) fail "unsupported test host OS: $HOST_OS" ;;
esac

# --- 1. architecture helpers -------------------------------------------------
assert_eq "$(binary_format "$TMP/host-egomcp")" "$HOST_FMT" "host format"
assert_eq "$(binary_archs "$TMP/host-egomcp")" "$HOST_ARCH" "host arch"
assert_eq "$(binary_format "$TMP/foreign-egomcp")" "macho" "foreign format"
assert_eq "$(binary_archs "$TMP/foreign-egomcp")" "$FOREIGN_ARCH" "foreign arch"
assert_eq "$(binary_format "$TMP/host-fakeego")" "$HOST_FMT" "fakeego format"
if host_can_run "$HOST_OS" "$HOST_ARCH" "$HOST_FMT" "$HOST_ARCH"; then :; else fail "host_can_run should accept host binary"; fi
if host_can_run "$HOST_OS" "$HOST_ARCH" "macho" "$FOREIGN_ARCH"; then
  # Universal containing host arch is the only allowed overlap; single foreign arch must be false.
  fail "host_can_run accepted foreign Mach-O $FOREIGN_ARCH on $HOST_OS/$HOST_ARCH"
fi
if expected_arch_allows "universal" "x86_64 arm64"; then :; else fail "universal should allow both archs"; fi
if expected_arch_allows "x86_64" "arm64"; then fail "x86_64 must not allow arm64"; fi
if expected_arch_allows "arm64" "x86_64"; then fail "arm64 must not allow x86_64"; fi
pass "arch detection/helpers: host=$HOST_OS/$HOST_ARCH foreign=macho/$FOREIGN_ARCH"

make_app() {
  local name="$1" gui="$2" sidecar="$3" smoke="$4" arch="$5"
  local dir="$TMP/$name/EgoLiteMCP.app"
  mkdir -p "$dir/Contents/MacOS" "$dir/Contents/Resources"
  cp "$gui" "$dir/Contents/MacOS/EgoLiteMCP"
  cp "$sidecar" "$dir/Contents/Resources/egomcp"
  cp "$smoke" "$dir/Contents/Resources/egosmoke"
  cp packaging/macos/Info.plist "$dir/Contents/Info.plist"
  cp packaging/icons/EgoLiteMCP.icns "$dir/Contents/Resources/EgoLiteMCP.icns"
  cp packaging/macos/README.txt "$dir/Contents/Resources/README.txt"
  cat > "$dir/Contents/Resources/build-info.txt" <<INFO
version=0.1.0-internal.2
arch=${arch}
commit=script-test
build_time=2026-12-19T00:00:00Z
platform=test
INFO
  chmod +x "$dir/Contents/MacOS/EgoLiteMCP" "$dir/Contents/Resources/egomcp" "$dir/Contents/Resources/egosmoke"
  echo "$dir"
}

# --- 2. foreign arch: static validation only, pending real run --------------
FAPP=$(make_app foreign "$TMP/foreign-egomcp" "$TMP/foreign-egomcp" "$TMP/foreign-egosmoke" "$FOREIGN_ARCH")
set +e
OUT=$(scripts/smoke-sidecar.sh --app "$FAPP" --expected-arch "$FOREIGN_ARCH" 2>&1); RC=$?
set -e
[ "$RC" -eq 0 ] || fail "foreign arch smoke should statically pass (rc=$RC): $OUT"
expect_contains "$OUT" "STATIC PASS" "foreign" 
expect_contains "$OUT" "PENDING real run" "foreign"
expect_contains "$OUT" "RESULT runtime=pending arch=$FOREIGN_ARCH format=macho host=$HOST_OS/$HOST_ARCH status=pass" "foreign"
expect_contains "$OUT" "arch=$FOREIGN_ARCH" "foreign"
expect_not_contains "$OUT" "ALL PASS (egosmoke)" "foreign must not run egosmoke"
expect_not_contains "$OUT" "ipc.service.started" "foreign must not start sidecar"
expect_not_contains "$OUT" "PASS  desktop.resolution" "foreign must not execute GUI"
pass "foreign-arch static validation (pending real run on $FOREIGN_ARCH)"

set +e
OUT=$(scripts/smoke-sidecar.sh --app "$FAPP" --expected-arch "$FOREIGN_ARCH" --require-run 2>&1); RC=$?
set -e
[ "$RC" -ne 0 ] || fail "foreign arch --require-run must fail: $OUT"
expect_contains "$OUT" "RESULT runtime=pending arch=$FOREIGN_ARCH format=macho host=$HOST_OS/$HOST_ARCH status=fail reason=foreign_arch" "require-run"
pass "foreign-arch --require-run rejected with non-zero exit"

# --- 3. static arch / build-info mismatch must fail -------------------------
MAPP=$(make_app mismatch "$TMP/foreign-egomcp" "$TMP/foreign-egomcp" "$TMP/foreign-egosmoke" "$HOST_ARCH")
set +e
OUT=$(scripts/smoke-sidecar.sh --app "$MAPP" 2>&1); RC=$?
set -e
[ "$RC" -ne 0 ] || fail "arch mismatch must fail static validation: $OUT"
expect_contains "$OUT" "STATIC FAIL" "mismatch"
expect_contains "$OUT" "status=fail" "mismatch"
pass "static validation rejects arch/build-info mismatch"

# --- 3b. missing app icon must fail static validation -----------------------
NOICONAPP=$(make_app noicon "$TMP/foreign-egomcp" "$TMP/foreign-egomcp" "$TMP/foreign-egosmoke" "$FOREIGN_ARCH")
rm -f "$NOICONAPP/Contents/Resources/EgoLiteMCP.icns"
set +e
OUT=$(scripts/smoke-sidecar.sh --app "$NOICONAPP" --expected-arch "$FOREIGN_ARCH" 2>&1); RC=$?
set -e
[ "$RC" -ne 0 ] || fail "missing app icon must fail static validation: $OUT"
expect_contains "$OUT" "STATIC FAIL app bundle missing CFBundleIconFile" "noicon"
pass "static validation rejects app bundle without EgoLiteMCP.icns"

# --- 4. host-runnable package: desktop resolution + egosmoke pass -----------
HAPP=$(make_app host "$DESKTOP" "$TMP/host-egomcp" "$TMP/host-egosmoke" "$HOST_ARCH")
set +e
OUT=$(scripts/smoke-sidecar.sh --app "$HAPP" --ego-browser "$TMP/host-fakeego" --expected-arch "$HOST_ARCH" 2>&1); RC=$?
set -e
[ "$RC" -eq 0 ] || fail "host-runnable smoke failed (rc=$RC): $OUT"
expect_contains "$OUT" "STATIC PASS role=sidecar format=$HOST_FMT arch=$HOST_ARCH" "host"
expect_contains "$OUT" "PASS  desktop.resolution embedded egomcp + local ego-browser" "host"
expect_contains "$OUT" "PASS  ipc.service.started" "host"
expect_contains "$OUT" "ALL PASS (egosmoke)" "host"
expect_contains "$OUT" "RESULT runtime=tested arch=$HOST_ARCH format=$HOST_FMT host=$HOST_OS/$HOST_ARCH status=pass" "host"
pass "host-runnable package executes desktop resolution + egosmoke (runtime=tested)"

# --- 5. host-runnable but runtime failure must still error ------------------
FAILAPP=$(make_app failrun "$DESKTOP" "$TMP/host-egomcp" "$TMP/host-egosmoke" "$HOST_ARCH")
cat > "$TMP/failmain.go" <<'GO'
package main
import "os"
func main() { os.Exit(3) }
GO
env -u GOOS -u GOARCH CGO_ENABLED=0 "$GO" build -trimpath -o "$FAILAPP/Contents/Resources/egomcp" "$TMP/failmain.go"
# static validation still sees a valid host-arch binary; smoke must fail at runtime.
assert_eq "$(binary_format "$FAILAPP/Contents/Resources/egomcp")" "$HOST_FMT" "failing egomcp format"
assert_eq "$(binary_archs "$FAILAPP/Contents/Resources/egomcp")" "$HOST_ARCH" "failing egomcp arch"
set +e
OUT=$(scripts/smoke-sidecar.sh --app "$FAILAPP" --ego-browser "$TMP/host-fakeego" --expected-arch "$HOST_ARCH" 2>&1); RC=$?
set -e
[ "$RC" -ne 0 ] || fail "host runtime failure must exit non-zero: $OUT"
expect_contains "$OUT" "STATIC PASS role=sidecar" "run-failure"
expect_contains "$OUT" "RESULT runtime=tested arch=$HOST_ARCH format=$HOST_FMT host=$HOST_OS/$HOST_ARCH status=fail reason=smoke_failed" "run-failure"
expect_not_contains "$OUT" "ALL PASS (egosmoke)" "run-failure must not claim pass"
pass "host-runnable runtime failure still reports error (non-zero exit)"

# --- 6. complete checksum manifest helper ------------------------------------
printf 'alpha\n' > "$TMP/a.bin"
printf 'beta\n' > "$TMP/b.bin"
write_sha256_manifest "$TMP/MANIFEST" "$TMP/a.bin" "$TMP/b.bin" >/dev/null
LINES=$(wc -l < "$TMP/MANIFEST" | tr -d ' ')
assert_eq "$LINES" "2" "manifest line count"
expect_contains "$(cat "$TMP/MANIFEST")" "  a.bin" "manifest"
expect_contains "$(cat "$TMP/MANIFEST")" "  b.bin" "manifest"
expect_contains "$(cat "$TMP/MANIFEST")" "$(sha256_file "$TMP/a.bin")  a.bin" "manifest a hash"
LIST=$(printf '%s\n%s\n' "$TMP/a.bin" "$TMP/b.bin")
write_sha256_manifest_list "$TMP/MANIFEST2" "$LIST" >/dev/null
if ! cmp -s "$TMP/MANIFEST" "$TMP/MANIFEST2"; then fail "manifest list variant differs from args variant"; fi
pass "complete checksum manifest helper (args + list, sorted, atomic)"

echo "ALL PASS ($PASS_COUNT script regression checks)"
