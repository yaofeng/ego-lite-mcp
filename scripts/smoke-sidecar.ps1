# Verify an installed Windows EgoLite MCP package directory:
#  - copies the package to an isolated install directory (relocatability),
#  - verifies EgoLiteMCP.exe --print-resolution locates embedded egomcp.exe
#    and local ego-browser.exe (using a temporary PATH entry),
#  - runs egosmoke.exe without -egomcp (sidecar, IPC, /mcp protocol smoke).
param(
    [string]$Dir = "",
    [string]$EgoBrowser = "",
    [switch]$SidecarOnly,
    [switch]$Keep
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not $Dir) {
    if (Test-Path (Join-Path $root "bin\egomcp.exe")) { $Dir = Join-Path $root "bin" }
    else { throw "build bin first or pass -Dir <package-dir>" }
}
if (-not (Test-Path $Dir)) { throw "package directory not found: $Dir" }

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("egomcp-smoke-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp -Force | Out-Null
$oldPath = $env:PATH
$oldBin = $env:EGOMCP_BIN
$oldEgoEnv = $env:EGOMCP_EGO_BROWSER_PATH
try {
    $pkg = Join-Path $tmp "pkg"
    Copy-Item -Recurse -Path $Dir -Destination $pkg
    $sidecar = Join-Path $pkg "egomcp.exe"
    $smoke = Join-Path $pkg "egosmoke.exe"
    $gui = Join-Path $pkg "EgoLiteMCP.exe"
    if (-not (Test-Path $sidecar)) { throw "package missing egomcp.exe: $pkg" }
    if (-not (Test-Path $smoke)) { throw "package missing egosmoke.exe: $pkg" }

    if (-not $EgoBrowser) { $EgoBrowser = $env:EGOMCP_EGO_BROWSER_PATH }
    if (-not $EgoBrowser) {
        $cmd = Get-Command "ego-browser.exe" -ErrorAction SilentlyContinue
        if (-not $cmd) { $cmd = Get-Command "ego-browser" -ErrorAction SilentlyContinue }
        if ($cmd) { $EgoBrowser = $cmd.Source }
    }
    if (-not $EgoBrowser) {
        foreach ($cand in @((Join-Path $root "bin\fakeego.exe"), (Join-Path $root "build\windows\fakeego.exe"))) {
            if (Test-Path $cand) { $EgoBrowser = $cand; Write-Host "note: local ego-browser not found; using test double $cand"; break }
        }
    }
    if (-not $EgoBrowser -or -not (Test-Path $EgoBrowser)) {
        throw "ego-browser not found; pass -EgoBrowser PATH or set EGOMCP_EGO_BROWSER_PATH"
    }

    Write-Host "== install copy: $tmp =="
    Write-Host "sidecar: $sidecar"
    Write-Host "smoke:   $smoke"
    Write-Host "ego:     $EgoBrowser"

    if (-not $SidecarOnly -and (Test-Path $gui)) {
        $bin = Join-Path $tmp "bin"
        New-Item -ItemType Directory -Path $bin -Force | Out-Null
        Copy-Item -Path $EgoBrowser -Destination (Join-Path $bin "ego-browser.exe") -Force
        Remove-Item Env:EGOMCP_BIN -ErrorAction SilentlyContinue
        Remove-Item Env:EGOMCP_EGO_BROWSER_PATH -ErrorAction SilentlyContinue
        $env:PATH = "$bin;$env:SystemRoot\System32;$env:SystemRoot"
        try {
            $res = & $gui --print-resolution
            if ($LASTEXITCODE -ne 0) { throw "EgoLiteMCP.exe --print-resolution exited $LASTEXITCODE" }
        } finally {
            $env:PATH = $oldPath
            if ($null -ne $oldBin) { $env:EGOMCP_BIN = $oldBin }
            if ($null -ne $oldEgoEnv) { $env:EGOMCP_EGO_BROWSER_PATH = $oldEgoEnv }
        }
        $res | ForEach-Object { Write-Host "  [resolve] $_" }
        $joined = ($res -join "`n")
        if ($joined -notmatch "(?m)^sidecar_found=true$") { throw "desktop did not locate embedded egomcp.exe" }
        $expectedSidecar = "sidecar=$sidecar"
        if ($joined -notmatch [regex]::Escape($expectedSidecar)) { throw "desktop sidecar path mismatch; expected $sidecar" }
        if ($joined -notmatch "(?m)^ego_browser_found=true$") { throw "desktop did not locate local ego-browser.exe from PATH" }
        if ($joined -notmatch "(?m)^ego_browser_source=path$") { throw "desktop ego-browser was not resolved via PATH" }
        Write-Host "PASS  desktop.resolution embedded egomcp.exe + local ego-browser.exe"
    } else {
        Write-Host "note: desktop --print-resolution skipped (sidecar-only or EgoLiteMCP.exe missing)"
    }

    $smokeOut = & $smoke -ego-browser $EgoBrowser 2>&1
    $smokeOut | ForEach-Object { Write-Host $_ }
    if ($LASTEXITCODE -ne 0) { throw "egosmoke.exe exited $LASTEXITCODE" }
    if (($smokeOut -join "`n") -notmatch "ALL PASS \(egosmoke\)") { throw "egosmoke output missing ALL PASS" }
} finally {
    $env:PATH = $oldPath
    if ($null -eq $oldBin) { Remove-Item Env:EGOMCP_BIN -ErrorAction SilentlyContinue } else { $env:EGOMCP_BIN = $oldBin }
    if ($null -eq $oldEgoEnv) { Remove-Item Env:EGOMCP_EGO_BROWSER_PATH -ErrorAction SilentlyContinue } else { $env:EGOMCP_EGO_BROWSER_PATH = $oldEgoEnv }
    if ($Keep) { Write-Host "kept install copy: $tmp" } else { Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue }
}
