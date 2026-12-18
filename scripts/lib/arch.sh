#!/usr/bin/env bash
# Shared host/binary architecture helpers for packaging and smoke scripts.
# Works with macOS bash 3.2 and Linux bash (no associative arrays, no ${var,,}).

normalize_arch() {
  local raw
  raw=$(printf '%s' "${1:-}" | tr '[:upper:]' '[:lower:]')
  case "$raw" in
    x86_64|x86-64|amd64) echo "x86_64" ;;
    arm64|aarch64) echo "arm64" ;;
    *) echo "unknown" ;;
  esac
}

normalize_expected_arch() {
  local raw
  raw=$(printf '%s' "${1:-}" | tr '[:upper:]' '[:lower:]')
  case "$raw" in
    universal) echo "universal" ;;
    *) normalize_arch "$raw" ;;
  esac
}

host_os() { uname -s; }
host_arch() { normalize_arch "$(uname -m)"; }

# Print macho/elf/pe/script/unknown for a file.
binary_format() {
  local path="$1" info lower
  if [ ! -f "$path" ]; then echo "missing"; return 0; fi
  info=$(file -b "$path" 2>/dev/null || true)
  lower=$(printf '%s' "$info" | tr '[:upper:]' '[:lower:]')
  case "$lower" in
    *mach-o*) echo "macho" ;;
    *elf*) echo "elf" ;;
    *pe32*) echo "pe" ;;
    *script*|*text*) echo "script" ;;
    *) echo "unknown" ;;
  esac
}

# Print space-separated normalized architectures (e.g. "x86_64", "x86_64 arm64")
# or "any" for scripts, "unknown" if undetectable.
binary_archs() {
  local path="$1" info lower archs la a na
  if [ ! -f "$path" ]; then echo "unknown"; return 0; fi
  info=$(file -b "$path" 2>/dev/null || true)
  lower=$(printf '%s' "$info" | tr '[:upper:]' '[:lower:]')
  if [ "$(binary_format "$path")" = "script" ]; then echo "any"; return 0; fi
  if [ "$(binary_format "$path")" = "macho" ] && command -v lipo >/dev/null 2>&1; then
    la=$(lipo -archs "$path" 2>/dev/null | tr '[:upper:]' '[:lower:]')
    if [ -n "$la" ]; then
      archs=""
      for a in $la; do
        na=$(normalize_arch "$a")
        [ "$na" != "unknown" ] && archs="$archs $na"
      done
      archs=$(printf '%s' "$archs" | sed 's/^ *//')
      if [ -n "$archs" ]; then echo "$archs"; return 0; fi
    fi
  fi
  archs=""
  case "$lower" in
    *mach-o*|*elf*|*pe32*)
      if printf '%s' "$lower" | grep -qE 'x86_64|x86-64|amd64'; then archs="$archs x86_64"; fi
      if printf '%s' "$lower" | grep -qE 'arm64|aarch64'; then archs="$archs arm64"; fi
      ;;
  esac
  archs=$(printf '%s' "$archs" | sed 's/^ *//')
  echo "${archs:-unknown}"
}

# Combined "format|archs" string.
binary_info() {
  local path="$1"
  printf '%s|%s\n' "$(binary_format "$path")" "$(binary_archs "$path")"
}

list_contains() {
  local needle="$1" item
  shift
  for item in "$@"; do
    [ "$item" = "$needle" ] && return 0
  done
  return 1
}

# Check binary arch list matches expected_arch (x86_64 / arm64 / universal).
expected_arch_allows() {
  local expected="$1" archs="$2" a
  local found_x=0 found_a=0 count=0
  for a in $archs; do
    case "$a" in
      x86_64) found_x=1; count=$((count + 1)) ;;
      arm64) found_a=1; count=$((count + 1)) ;;
      *) return 1 ;;
    esac
  done
  [ "$count" -gt 0 ] || return 1
  case "$expected" in
    x86_64) [ "$found_x" -eq 1 ] && [ "$found_a" -eq 0 ] ;;
    arm64) [ "$found_a" -eq 1 ] && [ "$found_x" -eq 0 ] ;;
    universal) [ "$found_x" -eq 1 ] && [ "$found_a" -eq 1 ] ;;
    *) return 1 ;;
  esac
}

# Can this host execute a binary with the given format/architectures?
host_can_run() {
  local os="$1" harch="$2" fmt="$3" archs="$4" a
  case "$os/$fmt" in
    Darwin/macho) ;;
    Linux/elf) ;;
    *) return 1 ;;
  esac
  for a in $archs; do
    [ "$a" = "$harch" ] && return 0
  done
  return 1
}

sha256_file() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

# Write a complete checksum manifest (sorted base names) for every existing
# file passed; written atomically. Prints each line.
write_sha256_manifest() {
  local out="$1" tmp f base
  shift
  tmp="${out}.tmp.$$"
  : > "$tmp"
  for f in "$@"; do
    [ -f "$f" ] || continue
    base=$(basename "$f")
    printf '%s  %s\n' "$(sha256_file "$f")" "$base" >> "$tmp"
  done
  LC_ALL=C sort -k2 "$tmp" -o "$tmp"
  mv "$tmp" "$out"
  cat "$out"
}

# Newline-separated list variant of write_sha256_manifest (bash 3.2 friendly).
write_sha256_manifest_list() {
  local out="$1" list="$2" tmp f base
  tmp="${out}.tmp.$$"
  : > "$tmp"
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    [ -f "$f" ] || continue
    base=$(basename "$f")
    printf '%s  %s\n' "$(sha256_file "$f")" "$base" >> "$tmp"
  done <<LIST_EOF
$list
LIST_EOF
  LC_ALL=C sort -k2 "$tmp" -o "$tmp"
  mv "$tmp" "$out"
  cat "$out"
}
