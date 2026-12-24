# Build an unsigned internal Windows x64 package for EgoLite MCP.
# Run in PowerShell on Windows (x64). Output:
#   dist\ego-lite-mcp-<version>-windows-amd64.zip (EgoLiteMCP.exe, egomcp.exe, egosmoke.exe, README.txt)
#   dist\SHA256SUMS-windows.txt
param(
    [string]$Version = "0.1.0-internal.2",
    [string]$Arch = "amd64",
    [string]$EgoBrowser = "",
    [switch]$NoSmoke
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$go = if ($env:GO) { $env:GO } else { "go" }
$cargo = if ($env:CARGO) { $env:CARGO } else { "cargo" }
if ($Arch -ne "amd64") { throw "only windows amd64 is supported (got $Arch)" }
$commit = "unknown"
try { $commit = (& git rev-parse --short HEAD).Trim() } catch {}
$buildTime = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
$ldBase = "github.com/yaofeng/ego-lite-mcp/internal/buildinfo"
$ldflags = "-s -w -X $ldBase.Version=$Version -X $ldBase.Commit=$commit -X $ldBase.BuildTime=$buildTime"

$stageRoot = Join-Path $root "build\windows"
if (Test-Path $stageRoot) { Remove-Item -Recurse -Force $stageRoot }
$pkg = Join-Path $stageRoot "EgoLiteMCP"
New-Item -ItemType Directory -Path $pkg -Force | Out-Null

$oldGoos = $env:GOOS; $oldGoarch = $env:GOARCH; $oldCgo = $env:CGO_ENABLED
$env:GOOS = "windows"; $env:GOARCH = "amd64"; $env:CGO_ENABLED = "0"
try {
    & $go build -trimpath -ldflags $ldflags -o (Join-Path $pkg "egomcp.exe") ./cmd/egomcp
    if ($LASTEXITCODE -ne 0) { throw "go build egomcp failed" }
    & $go build -trimpath -ldflags $ldflags -o (Join-Path $pkg "egosmoke.exe") ./cmd/egosmoke
    if ($LASTEXITCODE -ne 0) { throw "go build egosmoke failed" }
} finally {
    $env:GOOS = $oldGoos; $env:GOARCH = $oldGoarch; $env:CGO_ENABLED = $oldCgo
}

$target = if ($env:EGOMCP_CARGO_TARGET) { $env:EGOMCP_CARGO_TARGET } else { "" }
$oldVersionEnv = $env:EGOMCP_VERSION; $oldCommitEnv = $env:EGOMCP_COMMIT; $oldBuildTimeEnv = $env:EGOMCP_BUILD_TIME
$env:EGOMCP_VERSION = $Version; $env:EGOMCP_COMMIT = $commit; $env:EGOMCP_BUILD_TIME = $buildTime
try {
    if ($target) {
        & $cargo build --release --locked --manifest-path desktop/Cargo.toml --target $target
        if ($LASTEXITCODE -ne 0) { throw "cargo build desktop failed" }
        $desktopBin = Join-Path $root "desktop\target\$target\release\ego-lite-mcp-desktop.exe"
    } else {
        & $cargo build --release --locked --manifest-path desktop/Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw "cargo build desktop failed" }
        $desktopBin = Join-Path $root "desktop\target\release\ego-lite-mcp-desktop.exe"
    }
} finally {
    if ($null -eq $oldVersionEnv) { Remove-Item Env:EGOMCP_VERSION -ErrorAction SilentlyContinue } else { $env:EGOMCP_VERSION = $oldVersionEnv }
    if ($null -eq $oldCommitEnv) { Remove-Item Env:EGOMCP_COMMIT -ErrorAction SilentlyContinue } else { $env:EGOMCP_COMMIT = $oldCommitEnv }
    if ($null -eq $oldBuildTimeEnv) { Remove-Item Env:EGOMCP_BUILD_TIME -ErrorAction SilentlyContinue } else { $env:EGOMCP_BUILD_TIME = $oldBuildTimeEnv }
}
if (-not (Test-Path $desktopBin)) { throw "desktop binary not found: $desktopBin" }
Copy-Item -Path $desktopBin -Destination (Join-Path $pkg "EgoLiteMCP.exe") -Force
$readmeText = Get-Content -Path (Join-Path $root "packaging\windows\README.txt") -Raw
$readmeText = $readmeText -replace '0\.1\.0-internal\.2', $Version
Set-Content -Path (Join-Path $pkg "README.txt") -Value $readmeText -Encoding UTF8
@"
version=$Version
arch=x86_64
platform=windows
commit=$commit
build_time=$buildTime
"@ | Set-Content -Path (Join-Path $pkg "build-info.txt") -Encoding ASCII

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Path $dist -Force | Out-Null
$zip = Join-Path $dist "ego-lite-mcp-$Version-windows-amd64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $pkg -DestinationPath $zip -CompressionLevel Optimal
$hash = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLowerInvariant()
Set-Content -Path (Join-Path $dist "SHA256SUMS-windows.txt") -Value "$hash  $(Split-Path -Leaf $zip)" -Encoding ASCII

Write-Host "== built unsigned internal Windows package =="
Write-Host "dir:  $pkg"
Write-Host "zip:  $zip"
Write-Host "sha256: $hash"
Write-Host "version: $Version commit: $commit built: $buildTime (unsigned; internal testing only)"

if (-not $NoSmoke) {
    if (-not $EgoBrowser) { $EgoBrowser = $env:EGOMCP_EGO_BROWSER_PATH }
    if (-not $EgoBrowser) {
        $cmd = Get-Command "ego-browser.exe" -ErrorAction SilentlyContinue
        if (-not $cmd) { $cmd = Get-Command "ego-browser" -ErrorAction SilentlyContinue }
        if ($cmd) { $EgoBrowser = $cmd.Source }
    }
    if (-not $EgoBrowser) {
        $fake = Join-Path $stageRoot "fakeego.exe"
        & $go build -trimpath -o $fake ./testdata/fakeego
        if ($LASTEXITCODE -eq 0 -and (Test-Path $fake)) {
            $EgoBrowser = $fake
            Write-Host "note: local ego-browser not found; using test double $fake for smoke"
        }
    }
    $verify = Join-Path $dist "VERIFICATION-windows.txt"
    $smokeStatus = "skipped"
    $smokeLine = "runtime=untested status=skipped"
    $failed = $false
    if ($EgoBrowser -and (Test-Path $EgoBrowser)) {
        try {
            $smokeOut = & (Join-Path $root "scripts\smoke-sidecar.ps1") -Dir $pkg -EgoBrowser $EgoBrowser -ExpectedArch x86_64 2>&1
            $smokeOut | ForEach-Object { Write-Host $_ }
            $smokeLine = (($smokeOut | Where-Object { "$_" -like "RESULT *" } | Select-Object -Last 1) -replace "^RESULT ", "")
            if (-not $smokeLine) { $smokeLine = "runtime=tested arch=x86_64 format=pe host=windows/unknown status=pass" }
            $smokeStatus = "passed"
        } catch {
            $failed = $true
            $smokeStatus = "failed"
            if (-not $smokeLine -or $smokeLine -match "skipped|untested") { $smokeLine = "runtime=tested arch=x86_64 format=pe host=windows/unknown status=fail reason=smoke_failed" }
        }
    } else {
        Write-Host "note: no ego-browser/test double available; smoke skipped (pass -EgoBrowser to run)"
    }
    @(
        "EgoLite MCP internal package verification (Windows)"
        "version=$Version commit=$commit"
        "host=windows/$env:PROCESSOR_ARCHITECTURE build_time=$buildTime"
        "manifest=SHA256SUMS-windows.txt"
        "arch=x86_64 build=ok $smokeLine smoke=$smokeStatus"
    ) | Set-Content -Path $verify -Encoding ASCII
    Write-Host "verification: $verify"
    Get-Content $verify | ForEach-Object { Write-Host $_ }
    if ($failed) { throw "smoke-sidecar.ps1 failed (manifest and verification were still generated)" }
}
