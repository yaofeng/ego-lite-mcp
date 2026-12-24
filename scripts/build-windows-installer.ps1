[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$Iscc = ""
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$stage = Join-Path $root 'build\windows\EgoLiteMCP'

foreach ($name in 'EgoLiteMCP.exe', 'egomcp.exe', 'README.txt', 'build-info.txt') {
    if (-not (Test-Path (Join-Path $stage $name))) {
        throw "missing staged file: $name; run build-windows.ps1 first"
    }
}

if (-not $Version) {
    $info = Join-Path $stage 'build-info.txt'
    $line = Get-Content -LiteralPath $info | Where-Object { $_ -match '^version=' } | Select-Object -First 1
    if ($line) { $Version = ($line -split '=', 2)[1].Trim() }
    if (-not $Version) { throw 'could not determine version from build-info.txt; pass -Version' }
}

if (-not $Iscc) {
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) {
        $Iscc = $cmd.Source
    } else {
        $candidates = @(
            (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe'),
            (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
            (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
        )
        $Iscc = $candidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    }
    if (-not $Iscc) { throw 'ISCC.exe not found; pass -Iscc <path-to-ISCC.exe>' }
}
if (-not (Test-Path $Iscc)) { throw "ISCC.exe not found: $Iscc" }

$iss = Join-Path $root 'packaging\windows\installer.iss'
& $Iscc "/DAppVersion=$Version" $iss
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }

$setup = Join-Path $root "dist\EgoLiteMCP-Setup-$Version-windows-amd64.exe"
if (-not (Test-Path $setup)) { throw "installer was not produced: $setup" }
$hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Output "installer=$setup"
Write-Output "size_bytes=$((Get-Item -LiteralPath $setup).Length)"
Write-Output "sha256=$hash"
