#!/usr/bin/env python3
"""Local structural validation for the tag-triggered release workflow.

Checks the workflow YAML structure (tag trigger, guard, tests, macOS/Windows
builds, checksums, GitHub Release, artifact uploads), GitHub tag filter
semantics for vX.Y.Z, scripts/release-version.sh behavior, and the version
injection hooks in the build/smoke scripts.

Requires PyYAML (`python3 -c "import yaml"`).
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github/workflows/release.yml"

try:
    import yaml
except Exception as e:  # pragma: no cover
    print("SKIP: PyYAML unavailable: %s" % e)
    sys.exit(0)

failures = []


def check(name, ok, detail=""):
    if ok:
        print("PASS  %s" % name)
    else:
        print("FAIL  %s %s" % (name, detail))
        failures.append(name)


def github_tag_pattern_to_regex(pattern):
    """Translate the GitHub workflow filter constructs used by our tag rule."""
    out = ""
    i = 0
    while i < len(pattern):
        ch = pattern[i]
        if ch == "[":
            j = pattern.index("]", i)
            out += pattern[i:j + 1]
            i = j + 1
            continue
        if ch == "+":
            out += "+"
            i += 1
            continue
        if ch == "*":
            out += ".*"
            i += 1
            continue
        if ch == "?":
            out += ".?"
            i += 1
            continue
        if ch in ".^$(){}|\\":
            out += "\\" + ch
        else:
            out += ch
        i += 1
    return re.compile("^" + out + "$")


def commands_text(steps):
    return "\n".join(str(s.get("run", "")) for s in steps if isinstance(s, dict))


def main():
    raw = WORKFLOW.read_text(encoding="utf-8")
    doc = yaml.safe_load(raw)
    # PyYAML 1.1 parses bare `on` as boolean True; normalize it.
    on = doc.get("on", doc.get(True))
    check("workflow.on_is_push_tags_only",
          isinstance(on, dict) and "push" in on and "tags" in on["push"]
          and "branches" not in on["push"] and "workflow_dispatch" not in on,
          repr(on))
    tags = (on or {}).get("push", {}).get("tags", [])
    pattern = "v[0-9]+.[0-9]+.[0-9]+"
    check("workflow.tag_filter_uses_semver_pattern", tags == [pattern], repr(tags))
    if tags:
        rx = github_tag_pattern_to_regex(tags[0])
        for tag in ["v0.1.0", "v1.0.0", "v10.20.30"]:
            check("tag_pattern_accepts_%s" % tag, bool(rx.match(tag)), tags[0])
        for tag in ["v0.1", "v1", "1.0.0", "v1.0.0-rc1", "v1.2.3.4", "vfoo",
                    "V1.0.0", "v1.0.", "v.1.0"]:
            check("tag_pattern_rejects_%s" % tag, not rx.match(tag), tags[0])

    jobs = doc.get("jobs", {})
    for name in ["guard", "test", "build-macos", "build-windows", "release"]:
        check("job_exists_%s" % name, name in jobs)
    guard = jobs.get("guard", {})
    guard_cmds = commands_text(guard.get("steps", []))
    check("guard_uses_release_version_script",
          "scripts/release-version.sh" in guard_cmds and "GITHUB_OUTPUT" in guard_cmds)
    check("guard_exposes_valid_version_tag_outputs",
          all(k in guard.get("outputs", {}) for k in ("valid", "version", "tag")),
          repr(guard.get("outputs")))
    for name in ["test", "build-macos", "build-windows", "release"]:
        job = jobs.get(name, {})
        check("%s_gated_on_valid_tag" % name,
              job.get("if") == "needs.guard.outputs.valid == 'true'"
              and "guard" in (job.get("needs") if isinstance(job.get("needs"), list)
                              else [job.get("needs")]),
              repr((job.get("needs"), job.get("if"))))

    test_job = jobs.get("test", {})
    test_cmds = commands_text(test_job.get("steps", []))
    check("test_job_runs_go_and_rust_tests",
          "go test ./..." in test_cmds and "cargo test --manifest-path desktop/Cargo.toml" in test_cmds)
    check("test_job_injects_tag_version_into_rust",
          all(s in test_cmds for s in [
              "EGOMCP_VERSION", "EGOMCP_EXPECT_BUILD_VERSION",
              "EGOMCP_EXPECT_SIDECAR_VERSION", "--bin ego-lite-mcp-desktop", "EgoLiteMCP $VERSION",
              "buildinfo.Version=${VERSION}", "egomcp $VERSION"]),
          test_cmds[-2000:])

    mac = jobs.get("build-macos", {})
    matrix = mac.get("strategy", {}).get("matrix", {}).get("include", [])
    check("macos_matrix_builds_intel_and_arm64",
          sorted((m.get("runner"), m.get("arch")) for m in matrix)
          == [("macos-15", "arm64"), ("macos-15-intel", "x86_64")],
          repr(matrix))
    mac_steps = mac.get("steps", [])
    mac_cmds = commands_text(mac_steps)
    check("macos_build_uses_package_script_with_version",
          'scripts/package-internal.sh --arch "$ARCH" --version "$VERSION"' in mac_cmds)
    check("macos_verifies_build_info_plist_sidecar_and_desktop_version",
          all(s in mac_cmds for s in [
              "build-info.txt", "CFBundleShortVersionString", "egomcp $VERSION",
              "EgoLiteMCP $VERSION", "ego-lite-mcp-${VERSION}-macos-${ARCH}.zip",
              "ego-lite-mcp-${VERSION}-macos-${ARCH}.dmg"]), mac_cmds[-1200:])
    check("macos_uploads_artifact",
          any(isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/upload-artifact@")
              and s.get("with", {}).get("name") == "release-macos-${{ matrix.arch }}"
              for s in mac_steps), repr(mac_steps[-1:]))

    win = jobs.get("build-windows", {})
    win_cmds = commands_text(win.get("steps", []))
    check("windows_runner_is_x64", win.get("runs-on") == "windows-2025", repr(win.get("runs-on")))
    check("windows_build_uses_script_with_version",
          "./scripts/build-windows.ps1 -Version $env:VERSION" in win_cmds)
    check("windows_verifies_versions_and_uploads",
          all(s in win_cmds for s in [
              "build-info.txt", "egomcp $v ", "EgoLiteMCP $v ",
              "ego-lite-mcp-$v-windows-amd64.zip"])
          and any(isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/upload-artifact@")
                  and s.get("with", {}).get("name") == "release-windows-amd64"
                  for s in win.get("steps", [])), win_cmds[-1000:])

    rel = jobs.get("release", {})
    rel_steps = rel.get("steps", [])
    rel_cmds = commands_text(rel_steps)
    check("release_has_contents_write_permission",
          rel.get("permissions", {}).get("contents") == "write", repr(rel.get("permissions")))
    check("release_downloads_artifacts_and_checksums",
          any(isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/download-artifact@")
              for s in rel_steps)
          and "sha256sum -c SHA256SUMS.txt" in rel_cmds
          and "SHA256SUMS.txt" in rel_cmds)
    check("release_requires_all_builds_and_tests",
          set(rel.get("needs", [])) == {"guard", "test", "build-macos", "build-windows"},
          repr(rel.get("needs")))
    release_gh_step = next((st for st in rel_steps if isinstance(st, dict)
                            and "gh release create" in str(st.get("run", ""))), {})
    check("release_creates_or_updates_github_release_with_assets",
          "gh release create" in rel_cmds and "gh release upload" in rel_cmds
          and "--notes-file release-notes.md" in rel_cmds
          and "GH_REPO" in (release_gh_step.get("env") or {}), rel_cmds[-800:])
    test_steps = test_job.get("steps", [])
    check("test_job_validates_workflow_when_pyyaml_available",
          any(isinstance(st, dict) and "scripts/test-release-workflow.py" in str(st.get("run", ""))
              for st in test_steps))
    for artifact in ["ego-lite-mcp-${VERSION}-macos-x86_64.zip",
                     "ego-lite-mcp-${VERSION}-macos-arm64.zip",
                     "ego-lite-mcp-${VERSION}-windows-amd64.zip"]:
        check("release_requires_%s" % Path(artifact).name, artifact in rel_cmds)

    # scripts/release-version.sh semantics.
    helper = ROOT / "scripts/release-version.sh"
    check("release_version_helper_exists_and_executable",
          helper.is_file() and bool(helper.stat().st_mode & 0o111))
    for tag, expected in [("v0.1.0", "0.1.0"), ("v1.0.0", "1.0.0"),
                          ("v12.34.56", "12.34.56")]:
        r = subprocess.run([str(helper), tag], capture_output=True, text=True)
        check("helper_accepts_%s" % tag, r.returncode == 0 and r.stdout.strip() == expected,
              "%r %r" % (r.returncode, r.stdout))
    for tag in ["v0.1", "1.0.0", "v1.0.0-rc1", "v1.2.3.4", "vfoo", "v", ""]:
        r = subprocess.run([str(helper), tag], capture_output=True, text=True)
        check("helper_rejects_%s" % (tag or "<empty>"), r.returncode != 0,
              "%r %r" % (r.returncode, r.stdout))

    # Build/smoke script injection hooks.
    build_macos = (ROOT / "scripts/build-macos.sh").read_text(encoding="utf-8")
    build_win = (ROOT / "scripts/build-windows.ps1").read_text(encoding="utf-8")
    smoke_sh = (ROOT / "scripts/smoke-sidecar.sh").read_text(encoding="utf-8")
    smoke_ps = (ROOT / "scripts/smoke-sidecar.ps1").read_text(encoding="utf-8")
    check("build_macos_injects_rust_version_env",
          'EGOMCP_VERSION="$VERSION" EGOMCP_COMMIT="$COMMIT" EGOMCP_BUILD_TIME="$BUILD_TIME"' in build_macos)
    check("build_macos_replaces_readme_version",
          'packaging/macos/README.txt > "$APP/Contents/Resources/README.txt"' in build_macos)
    check("build_windows_injects_rust_version_env",
          "$env:EGOMCP_VERSION = $Version" in build_win)
    check("build_windows_replaces_readme_version",
          "README.txt" in build_win and "0\\.1\\.0-internal\\.2" in build_win)
    check("smoke_sh_checks_desktop_version", "desktop.version matches build-info" in smoke_sh)
    check("smoke_ps_checks_desktop_version", "desktop.version matches build-info" in smoke_ps)

    if failures:
        print("FAILED %d checks: %s" % (len(failures), ", ".join(failures)))
        return 1
    print("ALL RELEASE WORKFLOW CHECKS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
