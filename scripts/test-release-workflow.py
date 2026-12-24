#!/usr/bin/env python3
"""Local structural validation for the GitHub workflows.

Checks the release workflow YAML structure (tag trigger, guard, tests,
macOS/Windows builds, checksums, GitHub Release, artifact uploads), GitHub tag
filter semantics for vX.Y.Z, scripts/release-version.sh behavior, and the
version injection hooks in the build/smoke scripts. Also validates the manual
test workflow (`.github/workflows/test.yml`): workflow_dispatch trigger with a
`ref` input defaulting to `main`, Ubuntu test parity with `release.yml`, the
Windows-only test job, and failure-log artifact uploads.

Requires PyYAML (`python3 -c "import yaml"`).
"""
import re
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github/workflows/release.yml"
MANUAL_WORKFLOW = ROOT / ".github/workflows/test.yml"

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


def step_dicts(job):
    return [s for s in job.get("steps", []) if isinstance(s, dict)]


def steps_using(job, prefix):
    return [s for s in step_dicts(job) if str(s.get("uses", "")).startswith(prefix)]


def rust_cache_with(job):
    caches = steps_using(job, "Swatinem/rust-cache@")
    return (caches[0].get("with") or {}) if caches else {}


def setup_go_with(job):
    steps = steps_using(job, "actions/setup-go@")
    return (steps[0].get("with") or {}) if steps else {}


def check_manual_workflow():
    if not MANUAL_WORKFLOW.is_file():
        check("manual_workflow_exists", False, str(MANUAL_WORKFLOW))
        return
    check("manual_workflow_exists", True)

    raw = MANUAL_WORKFLOW.read_text(encoding="utf-8")
    doc = yaml.safe_load(raw)
    # PyYAML 1.1 parses bare `on` as boolean True; normalize it.
    on = doc.get("on", doc.get(True))
    check("manual.trigger_is_workflow_dispatch_only",
          isinstance(on, dict) and set(on.keys()) == {"workflow_dispatch"},
          repr(list(on.keys()) if isinstance(on, dict) else on))
    dispatch = (on or {}).get("workflow_dispatch") if isinstance(on, dict) else None
    inputs = dispatch.get("inputs", {}) if isinstance(dispatch, dict) else {}
    ref_input = inputs.get("ref", {}) if isinstance(inputs, dict) else {}
    check("manual.ref_input_defaults_to_main",
          isinstance(ref_input, dict) and ref_input.get("default") == "main",
          repr(ref_input))
    warm_input = inputs.get("warm_release_cache", {}) if isinstance(inputs, dict) else {}
    check("manual.warm_release_cache_input_defaults_false",
          isinstance(warm_input, dict) and warm_input.get("default") is False
          and warm_input.get("type") == "boolean",
          repr(warm_input))

    jobs = doc.get("jobs", {})
    check("manual.has_ubuntu_and_windows_jobs",
          {"test-ubuntu", "test-windows"} <= set(jobs.keys()),
          repr(sorted(jobs.keys())))
    ubuntu = jobs.get("test-ubuntu", {})
    windows = jobs.get("test-windows", {})
    check("manual.ubuntu_runner_is_24_04",
          ubuntu.get("runs-on") == "ubuntu-24.04", repr(ubuntu.get("runs-on")))
    check("manual.windows_runner_is_2025",
          windows.get("runs-on") == "windows-2025", repr(windows.get("runs-on")))

    for label, job in (("ubuntu", ubuntu), ("windows", windows)):
        checkouts = steps_using(job, "actions/checkout@")
        checkout_ref = str((checkouts[0].get("with") or {}).get("ref", "")) if checkouts else ""
        check("manual.%s_checks_out_requested_ref" % label,
              "inputs.ref" in checkout_ref, repr(checkouts[:1]))
        go_steps = steps_using(job, "actions/setup-go@")
        go_with = (go_steps[0].get("with") or {}) if go_steps else {}
        check("manual.%s_go_toolchain_matches_release" % label,
              go_with.get("go-version-file") == "go.mod" and bool(go_with.get("cache")),
              repr(go_steps[:1]))
        check("manual.%s_rust_toolchain_is_stable" % label,
              any(s.get("uses") == "dtolnay/rust-toolchain@stable" for s in step_dicts(job)),
              repr([s.get("uses") for s in step_dicts(job)]))
        uploads = steps_using(job, "actions/upload-artifact@")
        failure_uploads = [
            s for s in uploads
            if "failure()" in str(s.get("if", ""))
            and "logs" in str((s.get("with") or {}).get("path", ""))
        ]
        check("manual.%s_uploads_full_logs_on_failure" % label,
              bool(failure_uploads), repr(uploads[-2:]))
        cmds = commands_text(step_dicts(job))
        check("manual.%s_tees_step_output_into_logs" % label,
              "tee" in cmds and "logs/" in cmds, cmds[-300:])

    ubuntu_cmds = commands_text(step_dicts(ubuntu))
    check("manual.ubuntu_matches_release_test_validation",
          all(s in ubuntu_cmds for s in [
              "scripts/test-release-workflow.py",
              "bash -n scripts/build-macos.sh scripts/package-internal.sh "
              "scripts/verify-macos-package.sh scripts/smoke-sidecar.sh "
              "scripts/release-version.sh scripts/test-package-scripts.sh",
              "for bad in v0.1 1.0.0 v1.0.0-rc1 v1.2.3.4 vfoo v; do",
          ]), ubuntu_cmds[-1500:])
    check("manual.ubuntu_runs_go_and_rust_tests_like_release",
          "CGO_ENABLED=0 go test ./..." in ubuntu_cmds
          and "cargo test --manifest-path desktop/Cargo.toml --locked" in ubuntu_cmds
          and "cargo run --quiet --locked --manifest-path desktop/Cargo.toml "
              "--bin ego-lite-mcp-desktop -- --version" in ubuntu_cmds,
          ubuntu_cmds[-1500:])
    check("manual.ubuntu_injects_resolved_version_like_release",
          all(s in ubuntu_cmds for s in [
              "scripts/release-version.sh",
              "Cargo.toml",
              "EGOMCP_VERSION", "EGOMCP_EXPECT_BUILD_VERSION",
              "EGOMCP_EXPECT_SIDECAR_VERSION",
              "buildinfo.Version=${VERSION}", "bin/egomcp --version",
              "egomcp $VERSION", "EgoLiteMCP $VERSION",
          ]), ubuntu_cmds[-1500:])

    windows_cmds = commands_text(step_dicts(windows))
    check("manual.windows_runs_go_and_fakeego_tests",
          "CGO_ENABLED=0 go test ./..." in windows_cmds
          and "CGO_ENABLED=0 go test ./testdata/fakeego" in windows_cmds,
          windows_cmds[-1500:])
    check("manual.windows_builds_sidecars_before_cargo_test",
          all(s in windows_cmds for s in [
              "-o bin/egomcp.exe ./cmd/egomcp",
              "-o bin/fakeego.exe ./testdata/fakeego",
              "cargo test --manifest-path desktop/Cargo.toml --locked",
          ]), windows_cmds[-1500:])
    if all(s in windows_cmds for s in [
            "-o bin/fakeego.exe ./testdata/fakeego",
            "cargo test --manifest-path desktop/Cargo.toml --locked"]):
        check("manual.windows_cargo_test_after_sidecar_build",
              windows_cmds.index("cargo test --manifest-path desktop/Cargo.toml --locked")
              > windows_cmds.index("-o bin/fakeego.exe ./testdata/fakeego"))

    windows_steps = step_dicts(windows)
    windows_by_id = {s.get("id"): s for s in windows_steps if s.get("id")}
    resumable_ids = ["go_tests", "fakeego_tests", "build_sidecars", "rust_tests"]
    check("manual.windows_keeps_running_after_failures",
          all(windows_by_id.get(i, {}).get("continue-on-error") is True
              for i in resumable_ids),
          repr({i: windows_by_id.get(i, {}).get("continue-on-error")
                for i in resumable_ids}))
    summary = windows_by_id.get("result_summary", {})
    summary_env = summary.get("env") or {}
    summary_run = str(summary.get("run", ""))
    check("manual.windows_final_summary_gate",
          str(summary.get("if", "")) == "always()"
          and all(any("steps.%s.outcome" % i in str(v)
                      for v in summary_env.values())
                  for i in resumable_ids)
          and "exit 1" in summary_run
          and "tee" in summary_run,
          repr((summary.get("if"), summary_env, summary_run[-500:])))
    if summary in windows_steps:
        upload_idx = next((i for i, s in enumerate(windows_steps)
                           if "actions/upload-artifact@" in str(s.get("uses", ""))
                           and "failure()" in str(s.get("if", ""))), -1)
        check("manual.windows_failure_upload_after_summary",
              upload_idx > windows_steps.index(summary),
              repr((windows_steps.index(summary), upload_idx)))

    warm_macos = jobs.get("warm-macos", {})
    warm_windows = jobs.get("warm-windows", {})
    check("manual.has_warm_release_cache_jobs",
          {"warm-macos", "warm-windows"} <= set(jobs.keys()),
          repr(sorted(jobs.keys())))
    check("manual.warm_macos_uses_apple_silicon_and_both_targets",
          warm_macos.get("runs-on") == "macos-15"
          and "matrix" not in warm_macos.get("strategy", {})
          and "rustup target add x86_64-apple-darwin aarch64-apple-darwin"
          in commands_text(step_dicts(warm_macos)),
          repr((warm_macos.get("runs-on"), warm_macos.get("strategy"))))
    check("manual.warm_windows_runner_is_2025",
          warm_windows.get("runs-on") == "windows-2025",
          repr(warm_windows.get("runs-on")))
    for label, job in (("macos", warm_macos), ("windows", warm_windows)):
        check("manual.warm_%s_gated_on_input" % label,
              job.get("if") == "inputs.warm_release_cache == true",
              repr(job.get("if")))
        checkouts = steps_using(job, "actions/checkout@")
        checkout_ref = str((checkouts[0].get("with") or {}).get("ref", "")) if checkouts else ""
        check("manual.warm_%s_checks_out_requested_ref" % label,
              "inputs.ref" in checkout_ref, repr(checkouts[:1]))
        check("manual.warm_%s_rust_toolchain_is_stable" % label,
              any(s.get("uses") == "dtolnay/rust-toolchain@stable" for s in step_dicts(job)),
              repr([s.get("uses") for s in step_dicts(job)]))
        caches = steps_using(job, "Swatinem/rust-cache@")
        cw = rust_cache_with(job)
        check("manual.warm_%s_rust_cache_config" % label,
              len(caches) == 1
              and str(caches[0].get("uses", "")) == "Swatinem/rust-cache@v2.9.3"
              and cw.get("workspaces") == "desktop -> target"
              and cw.get("add-job-id-key") is False
              and "release" in str(cw.get("key", ""))
              and cw.get("save-if") is not False,
              repr(caches))
    check("manual.warm_cache_keys_match_release",
          rust_cache_with(warm_macos).get("key")
          == "macos-x86_64-apple-darwin-aarch64-apple-darwin-release"
          and rust_cache_with(warm_windows).get("key") == "windows-x86_64-pc-windows-msvc-release",
          repr((rust_cache_with(warm_macos), rust_cache_with(warm_windows))))
    # rust-cache hashes CARGO*/CC/CFLAGS/CXX/CMAKE/RUST* env vars into the key;
    # job-level env here must not drift from release.yml's build jobs.
    hashed_prefixes = ("CARGO", "CC", "CFLAGS", "CXX", "CMAKE", "RUST")
    for label, job in (("macos", warm_macos), ("windows", warm_windows)):
        env_keys = sorted((job.get("env") or {}).keys())
        check("manual.warm_%s_env_matches_release_cache_key" % label,
              not any(k.startswith(hashed_prefixes) for k in env_keys),
              repr(env_keys))
    warm_macos_cmds = commands_text(step_dicts(warm_macos))
    warm_macos_go = setup_go_with(warm_macos)
    check("manual.warm_macos_setup_go_disables_cache",
          warm_macos_go.get("go-version-file") == "go.mod"
          and warm_macos_go.get("cache") is False,
          repr(warm_macos_go))
    check("manual.warm_macos_adds_target_and_builds_release",
          "rustup target add x86_64-apple-darwin aarch64-apple-darwin" in warm_macos_cmds
          and "for target in x86_64-apple-darwin aarch64-apple-darwin; do" in warm_macos_cmds
          and "cargo build --release --locked --manifest-path desktop/Cargo.toml --target" in warm_macos_cmds
          and "rust_cache_hit" in warm_macos_cmds
          and "cargo_build_seconds" in warm_macos_cmds
          and "MACOSX_DEPLOYMENT_TARGET" in warm_macos_cmds,
          warm_macos_cmds[-1500:])
    check("manual.warm_macos_rehearses_packaging_and_verification",
          all(s in warm_macos_cmds for s in [
              'scripts/package-internal.sh --arch "$arch" --version "$VERSION"',
              'scripts/verify-macos-package.sh --arch "$arch" --version "$VERSION"',
              "unzip -q", "lipo -archs", "PlistBuddy", "build-info.txt",
              "artifact_metadata",
          ]), warm_macos_cmds[-2000:])
    warm_macos_uploads = {
        str(s.get("with", {}).get("name")): str(s.get("with", {}).get("path", ""))
        for s in step_dicts(warm_macos)
        if str(s.get("uses", "")).startswith("actions/upload-artifact@")
    }
    check("manual.warm_macos_uploads_rehearsal_artifacts",
          warm_macos_uploads == {
              "warm-macos-x86_64": "release-out/warm-macos-x86_64/*",
              "warm-macos-arm64": "release-out/warm-macos-arm64/*",
          }, repr(warm_macos_uploads))
    warm_windows_cmds = commands_text(step_dicts(warm_windows))
    warm_windows_go = setup_go_with(warm_windows)
    check("manual.warm_windows_setup_go_disables_cache",
          warm_windows_go.get("go-version-file") == "go.mod"
          and warm_windows_go.get("cache") is False,
          repr(warm_windows_go))
    check("manual.warm_windows_builds_release",
          "cargo build --release --locked --manifest-path desktop/Cargo.toml" in warm_windows_cmds
          and "rust_cache_hit" in warm_windows_cmds
          and "cargo_build_seconds" in warm_windows_cmds,
          warm_windows_cmds[-1200:])
    check("manual.warm_windows_rehearses_packaging_and_verification",
          all(s in warm_windows_cmds for s in [
              "./scripts/build-windows.ps1 -Version $v",
              "build-info.txt", "egomcp $v ", "EgoLiteMCP $v ",
              "Get-PeMachine", "0x8664", "artifact_pe_machine",
              "pe-machine-windows-amd64.txt", "release-out/warm-windows-amd64",
          ]), warm_windows_cmds[-2000:])
    warm_windows_uploads = {
        str(s.get("with", {}).get("name")): str(s.get("with", {}).get("path", ""))
        for s in step_dicts(warm_windows)
        if str(s.get("uses", "")).startswith("actions/upload-artifact@")
    }
    check("manual.warm_windows_uploads_rehearsal_artifact",
          warm_windows_uploads == {
              "warm-windows-amd64": "release-out/warm-windows-amd64/*",
          }, repr(warm_windows_uploads))

    docs = (ROOT / "docs/release-automation.md").read_text(encoding="utf-8")
    check("manual.docs_describe_trigger_and_logs",
          all(s in docs for s in [
              ".github/workflows/test.yml", "workflow_dispatch",
              "test-logs-ubuntu", "test-logs-windows",
              "bin/egomcp.exe", "bin/fakeego.exe",
              "continue-on-error", "Check test results",
          ]), "docs/release-automation.md")
    check("manual.docs_describe_warm_cache",
          all(s in docs for s in [
              "warm_release_cache", "Swatinem/rust-cache@v2.9.3",
              "warm-macos", "warm-windows", "refs/heads/main",
              "save-if: false", "cargo_build_seconds",
          ]), "docs/release-automation.md")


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
    check("test_job_syntax_checks_verify_helper",
          "scripts/verify-macos-package.sh" in test_cmds)
    check("test_job_injects_tag_version_into_rust",
          all(s in test_cmds for s in [
              "EGOMCP_VERSION", "EGOMCP_EXPECT_BUILD_VERSION",
              "EGOMCP_EXPECT_SIDECAR_VERSION", "--bin ego-lite-mcp-desktop", "EgoLiteMCP $VERSION",
              "buildinfo.Version=${VERSION}", "egomcp $VERSION"]),
          test_cmds[-2000:])

    mac = jobs.get("build-macos", {})
    check("macos_builds_both_arches_on_apple_silicon",
          mac.get("runs-on") == "macos-15" and "matrix" not in mac.get("strategy", {}),
          repr((mac.get("runs-on"), mac.get("strategy"))))
    mac_steps = mac.get("steps", [])
    mac_cmds = commands_text(mac_steps)
    mac_go = setup_go_with(mac)
    check("macos_setup_go_disables_cache",
          mac_go.get("go-version-file") == "go.mod" and mac_go.get("cache") is False,
          repr(mac_go))
    mac_cache = rust_cache_with(mac)
    check("macos_uses_rust_cache_pinned_version",
          any(str(s.get("uses", "")) == "Swatinem/rust-cache@v2.9.3" for s in step_dicts(mac)),
          repr([s.get("uses") for s in step_dicts(mac)]))
    check("macos_rust_cache_config",
          mac_cache.get("workspaces") == "desktop -> target"
          and mac_cache.get("key") == "macos-x86_64-apple-darwin-aarch64-apple-darwin-release"
          and mac_cache.get("add-job-id-key") is False
          and mac_cache.get("save-if") is False,
          repr(mac_cache))
    check("macos_adds_rust_targets_for_cross_compile",
          "rustup target add x86_64-apple-darwin aarch64-apple-darwin" in mac_cmds
          and 'for spec in "x86_64 x86_64-apple-darwin" "arm64 aarch64-apple-darwin"; do' in mac_cmds,
          mac_cmds[-2500:])
    check("macos_build_uses_package_script_with_version",
          'scripts/package-internal.sh --arch "$arch" --version "$VERSION"' in mac_cmds)
    check("macos_calls_shared_verify_and_stage_helper",
          'scripts/verify-macos-package.sh --arch "$arch" --version "$VERSION" '
          '--out "release-out/macos-${arch}" --verification dist/VERIFICATION.txt' in mac_cmds,
          mac_cmds[-1200:])
    verify_macos = ROOT / "scripts/verify-macos-package.sh"
    verify_text = verify_macos.read_text(encoding="utf-8") if verify_macos.is_file() else ""
    check("verify_macos_helper_exists_and_executable",
          verify_macos.is_file() and (os.name == "nt" or bool(verify_macos.stat().st_mode & 0o111)))
    check("macos_verifies_build_info_plist_sidecar_and_desktop_version",
          all(s in verify_text for s in [
              "build-info.txt", "CFBundleShortVersionString",
              "egomcp $VERSION", "EgoLiteMCP $VERSION",
              "ego-lite-mcp-${VERSION}-macos-${ARCH}.zip",
              "ego-lite-mcp-${VERSION}-macos-${ARCH}.dmg"]), verify_text[-1200:])
    check("macos_verifies_foreign_arch_honestly",
          all(s in verify_text for s in [
              "/usr/bin/arch -x86_64 /usr/bin/true",
              "verify_runtime=static",
              "reason=rosetta_unavailable",
              "binary_format",
              "expected_arch_allows",
              "verify_runtime=${runtime_mode}",
              "VERIFICATION", "metadata version=",
          ]), verify_text[-2500:])
    artifact_uploads = {
        str(s.get("with", {}).get("name")): str(s.get("with", {}).get("path", ""))
        for s in mac_steps
        if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/upload-artifact@")
    }
    check("macos_uploads_both_arch_artifacts",
          artifact_uploads == {
              "release-macos-x86_64": "release-out/macos-x86_64/*",
              "release-macos-arm64": "release-out/macos-arm64/*",
          }, repr(artifact_uploads))

    win = jobs.get("build-windows", {})
    win_cmds = commands_text(win.get("steps", []))
    check("windows_runner_is_x64", win.get("runs-on") == "windows-2025", repr(win.get("runs-on")))
    win_go = setup_go_with(win)
    check("windows_setup_go_disables_cache",
          win_go.get("go-version-file") == "go.mod" and win_go.get("cache") is False,
          repr(win_go))
    win_cache = rust_cache_with(win)
    check("windows_rust_cache_config",
          any(str(s.get("uses", "")) == "Swatinem/rust-cache@v2.9.3" for s in step_dicts(win))
          and win_cache.get("workspaces") == "desktop -> target"
          and win_cache.get("key") == "windows-x86_64-pc-windows-msvc-release"
          and win_cache.get("add-job-id-key") is False
          and win_cache.get("save-if") is False,
          repr(win_cache))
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
    hashed_prefixes = ("CARGO", "CC", "CFLAGS", "CXX", "CMAKE", "RUST")
    check("build_jobs_have_no_rust_cache_env_drift",
          not any(k.startswith(hashed_prefixes)
                  for k in list(mac.get("env") or {}) + list(win.get("env") or {})),
          repr((mac.get("env"), win.get("env"))))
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
          helper.is_file() and (os.name == "nt" or bool(helper.stat().st_mode & 0o111)))

    def run_release_helper(tag):
        """Run the POSIX helper, using Git Bash on Windows when available."""
        if os.name == "nt":
            bash = shutil.which("bash")
            if not bash:
                for candidate in (r"C:\Program Files\Git\bin\bash.exe",
                                  r"C:\Program Files\Git\usr\bin\bash.exe"):
                    if Path(candidate).is_file():
                        bash = candidate
                        break
            if not bash:
                return None
            return subprocess.run([bash, str(helper).replace("\\", "/"), tag],
                                  capture_output=True, text=True)
        return subprocess.run([str(helper), tag], capture_output=True, text=True)

    for tag, expected in [("v0.1.0", "0.1.0"), ("v1.0.0", "1.0.0"),
                          ("v12.34.56", "12.34.56")]:
        r = run_release_helper(tag)
        if r is None:
            check("helper_accepts_%s" % tag, False, "bash not available on Windows")
            continue
        check("helper_accepts_%s" % tag, r.returncode == 0 and r.stdout.strip() == expected,
              "%r %r" % (r.returncode, r.stdout))
    for tag in ["v0.1", "1.0.0", "v1.0.0-rc1", "v1.2.3.4", "vfoo", "v", ""]:
        r = run_release_helper(tag)
        if r is None:
            check("helper_rejects_%s" % (tag or "<empty>"), False, "bash not available on Windows")
            continue
        check("helper_rejects_%s" % (tag or "<empty>"), r.returncode != 0,
              "%r %r" % (r.returncode, r.stdout))

    # Build/smoke script injection hooks.
    build_macos = (ROOT / "scripts/build-macos.sh").read_text(encoding="utf-8")
    build_win = (ROOT / "scripts/build-windows.ps1").read_text(encoding="utf-8")
    smoke_sh = (ROOT / "scripts/smoke-sidecar.sh").read_text(encoding="utf-8")
    smoke_ps = (ROOT / "scripts/smoke-sidecar.ps1").read_text(encoding="utf-8")
    check("build_macos_injects_rust_version_env",
          'EGOMCP_VERSION="$VERSION" EGOMCP_COMMIT="$COMMIT" EGOMCP_BUILD_TIME="$BUILD_TIME"' in build_macos)
    check("build_macos_builds_release_locked_for_target",
          '--release --locked --manifest-path desktop/Cargo.toml --target "$triple"' in build_macos)
    check("build_macos_replaces_readme_version",
          'packaging/macos/README.txt > "$APP/Contents/Resources/README.txt"' in build_macos)
    check("build_windows_injects_rust_version_env",
          "$env:EGOMCP_VERSION = $Version" in build_win)
    check("build_windows_builds_release_locked",
          "--release --locked --manifest-path desktop/Cargo.toml" in build_win)
    check("build_windows_replaces_readme_version",
          "README.txt" in build_win and "0\\.1\\.0-internal\\.2" in build_win)
    docs = (ROOT / "docs/release-automation.md").read_text(encoding="utf-8")
    check("docs_describe_release_cache_and_cross_compile",
          all(s in docs for s in [
              "Swatinem/rust-cache@v2.9.3", "macos-15-intel",
              "x86_64-apple-darwin", "aarch64-apple-darwin",
              "rosetta", "verify_runtime=static", "save-if: false",
          ]), "docs/release-automation.md")
    check("smoke_sh_checks_desktop_version", "desktop.version matches build-info" in smoke_sh)
    check("smoke_ps_checks_desktop_version", "desktop.version matches build-info" in smoke_ps)

    check_manual_workflow()

    if failures:
        print("FAILED %d checks: %s" % (len(failures), ", ".join(failures)))
        return 1
    print("ALL RELEASE WORKFLOW CHECKS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
