#!/usr/bin/env bash
# Derive the release version (without leading "v") from a vX.Y.Z git tag.
# Exits 0 with the version on stdout for v<major>.<minor>.<patch>; exits 2
# otherwise so release workflows can reject non-semver tags.
set -euo pipefail
tag="${1:-}"
if [[ ! "$tag" =~ ^v([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
  echo "invalid release tag: '${tag}' (expected v<major>.<minor>.<patch>, e.g. v0.1.0)" >&2
  exit 2
fi
printf '%s\n' "${tag#v}"
