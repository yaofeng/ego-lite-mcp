# Verify an installed Windows EgoLite MCP package directory (or a foreign-arch
# Windows package on an incompatible host):
#  - copies the package to an isolated install directory (relocatability),
#  - statically validates PE binaries' machine architecture against
#    --ExpectedArch / build-info.txt and consistency,
#  - decides runnability from host CPU architecture + PE architecture:
#      host-runnable -> runs EgoLiteMCP.exe --print-resolution (PATH-local
#                       ego-browser.exe) and egosmoke.exe (without -egomcp);
#                       any runtime failure is a hard error (throws).
#      foreign arch  -> static validation only, prints STATIC PASS +
#                       PENDING real run, emits RESULT runtime=pending, returns
#                       unless -RequireRun is passed.
#  - emits: RESULT runtime=tested|pending arch=<arch> format=pe host=windows/<arch> status=pass|fail
param(
    [string]$Dir = "",
    [string]$EgoBrowser = "",
    [string]$ExpectedArch = "",
    [switch]$RequireRun,
    [switch]$SidecarOnly,
    [switch]$Keep
)
$ErrorActionPreference = "Stop"

function Normalize-Arch([string]$a) {
    $v = "$a".Trim().ToLowerInvariant()
    switch ($v) {
        "x86_64" { return "x86_64" }
        "x86-64" { return "x86_64" }
        "amd64" { return "x86_64" }
        "arm64" { return "arm64" }
        "aarch64" { return "arm64" }
        default { return "unknown" }
    }
}

function Get-PEBinaryArch([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "missing" }
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            if ($fs.Length -lt 64) { return "unknown" }
            $br = New-Object System.IO.BinaryReader($fs)
            if ($br.ReadUInt16() -ne 0x5A4D) { return "unknown" }
            $fs.Position = 0x3C
            $peOffset = $br.ReadInt32()
            if ($peOffset -lt 0 -or ($peOffset + 6) -gt $fs.Length) { return "unknown" }
            $fs.Position = $peOffset
            if ($br.ReadUInt32() -ne 0x00004550) { return "unknown" }
            $machine = $br.ReadUInt16()
            if ($machine -eq 0x8664) { return "x86_64" }
            if ($machine -eq 0xAA64) { return "arm64" }
            return "unknown"
        } finally { $fs.Close() }
    } catch { return "unknown" }
}

$root = Split-Path -Parent $PSScriptRoot
$hostArch = "x86_64"
if (($env:PROCESSOR_ARCHITECTURE -match "ARM64") -or ($env:PROCESSOR_ARCHITEW6432 -match "ARM64")) { $hostArch = "arm64" }
$hostLabel = "windows/$hostArch"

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
    $buildInfo = Join-Path $pkg "build-info.txt"

    $expected = Normalize-Arch $ExpectedArch
    $buildVersion = ""
    if (Test-Path $buildInfo) {
        $biArch = ""
        foreach ($line in Get-Content $buildInfo) {
            if ($line -match "^arch=(.+)$") { $biArch = Normalize-Arch $Matches[1].Trim() }
            if ($line -match "^version=(.+)$") { $buildVersion = $Matches[1].Trim() }
        }
        if ($biArch -eq "unknown" -or -not $biArch) { throw "STATIC FAIL: build-info.txt has invalid arch" }
        if ($expected -ne "unknown" -and $expected -ne $biArch) { throw "STATIC FAIL: -ExpectedArch=$expected disagrees with build-info arch=$biArch" }
        $expected = $biArch
    }

    $required = @()
    if (-not $SidecarOnly -and (Test-Path $gui)) { $required += @{ Role = "desktop"; Path = $gui } }
    $required += @{ Role = "sidecar"; Path = $sidecar }
    $required += @{ Role = "egosmoke"; Path = $smoke }
    if (-not (Test-Path $sidecar) -or -not (Test-Path $smoke)) { throw "STATIC FAIL: package missing egomcp.exe/egosmoke.exe in $pkg" }

    $archSet = @()
    foreach ($item in $required) {
        if (-not (Test-Path -LiteralPath $item.Path)) { throw "STATIC FAIL role=$($item.Role) missing" }
        $arch = Get-PEBinaryArch $item.Path
        if ($arch -eq "unknown" -or $arch -eq "missing") { throw "STATIC FAIL role=$($item.Role) is not a valid PE executable (arch=$arch)" }
        $archSet += $arch
        if (-not $expected -or $expected -eq "unknown") { $expected = $arch }
        if ($expected -ne $arch) { throw "STATIC FAIL role=$($item.Role) arch=$arch does not match expected=$expected" }
        foreach ($other in $archSet) { if ($other -ne $arch) { throw "STATIC FAIL inconsistent PE architectures: $($archSet -join ',')" } }
        Write-Host "STATIC PASS role=$($item.Role) format=pe arch=$arch expected=$expected"
    }
    if (-not $expected -or $expected -eq "unknown") { throw "STATIC FAIL: cannot determine package architecture" }
    Write-Host "STATIC PASS package arch=$expected format=pe host=$hostLabel"

    if ($expected -ne $hostArch) {
        if ($RequireRun) {
            Write-Host "RESULT runtime=pending arch=$expected format=pe host=$hostLabel status=fail reason=foreign_arch"
            throw "FAIL: package arch=$expected cannot run on host $hostLabel (-RequireRun)"
        }
        Write-Host "PENDING real run: package arch=$expected is foreign to host $hostLabel; static validation passed, runtime requires $expected host"
        Write-Host "RESULT runtime=pending arch=$expected format=pe host=$hostLabel status=pass"
        Write-Host "STATIC PASS (runtime pending on $expected host)"
        return
    }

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
        Write-Host "RESULT runtime=tested arch=$expected format=pe host=$hostLabel status=fail reason=ego_browser_missing"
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
        $verOut = @()
        try {
            # EgoLiteMCP.exe is a GUI-subsystem app in release builds. A bare
            # `& $gui ...` assignment in PowerShell returns immediately without
            # capturing output for GUI apps; piping through Out-String makes
            # PowerShell wait for the CLI flags and capture stdout.
            $resOut = & $gui --print-resolution | Out-String
            if ($LASTEXITCODE -ne 0) { throw "EgoLiteMCP.exe --print-resolution exited $LASTEXITCODE" }
            $res = @($resOut -split "`r?`n" | Where-Object { $_.Trim().Length -gt 0 })
            $verOut = @((& $gui --version | Out-String) -split "`r?`n" | Where-Object { $_.Trim().Length -gt 0 })
            if ($LASTEXITCODE -ne 0) { throw "EgoLiteMCP.exe --version exited $LASTEXITCODE" }
        } finally {
            $env:PATH = $oldPath
            if ($null -ne $oldBin) { $env:EGOMCP_BIN = $oldBin }
            if ($null -ne $oldEgoEnv) { $env:EGOMCP_EGO_BROWSER_PATH = $oldEgoEnv }
        }
        $res | ForEach-Object { Write-Host "  [resolve] $_" }
        $verOut | ForEach-Object { Write-Host "  [version] $_" }
        $joined = ($res -join "`n")
        $expectedSidecar = "sidecar=$sidecar"
        if (($joined -notmatch "(?m)^sidecar_found=true$") -or ($joined -notmatch [regex]::Escape($expectedSidecar)) -or ($joined -notmatch "(?m)^ego_browser_found=true$") -or ($joined -notmatch "(?m)^ego_browser_source=path$")) {
            Write-Host "RESULT runtime=tested arch=$expected format=pe host=$hostLabel status=fail reason=desktop_resolution_mismatch"
            throw "desktop resolution mismatch (expected sidecar=$sidecar and PATH-resolved ego-browser)"
        }
        Write-Host "PASS  desktop.resolution embedded egomcp.exe + local ego-browser.exe"
        if ($buildVersion) {
            $verJoined = ($verOut -join "`n")
            if ($verJoined -notmatch [regex]::Escape("EgoLiteMCP $buildVersion ")) {
                Write-Host "RESULT runtime=tested arch=$expected format=pe host=$hostLabel status=fail reason=desktop_version_mismatch"
                throw "desktop --version does not match build-info.txt version=$buildVersion (got: $verJoined)"
            }
            Write-Host "PASS  desktop.version matches build-info version=$buildVersion"
        }
    }

    $smokeOut = & $smoke -ego-browser $EgoBrowser 2>&1
    $smokeOut | ForEach-Object { Write-Host $_ }
    if ($LASTEXITCODE -ne 0 -or (($smokeOut -join "`n") -notmatch "ALL PASS \(egosmoke\)")) {
        Write-Host "RESULT runtime=tested arch=$expected format=pe host=$hostLabel status=fail reason=smoke_failed"
        throw "egosmoke.exe failed (exit $LASTEXITCODE)"
    }
    Write-Host "RESULT runtime=tested arch=$expected format=pe host=$hostLabel status=pass"
    Write-Host "PASS  smoke complete (runtime tested on $hostLabel)"
} finally {
    $env:PATH = $oldPath
    if ($null -eq $oldBin) { Remove-Item Env:EGOMCP_BIN -ErrorAction SilentlyContinue } else { $env:EGOMCP_BIN = $oldBin }
    if ($null -eq $oldEgoEnv) { Remove-Item Env:EGOMCP_EGO_BROWSER_PATH -ErrorAction SilentlyContinue } else { $env:EGOMCP_EGO_BROWSER_PATH = $oldEgoEnv }
    if ($Keep) { Write-Host "kept install copy: $tmp" } else { Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue }
}
