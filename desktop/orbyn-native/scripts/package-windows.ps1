[CmdletBinding()]
param(
    [string]$OutDir = "",
    [string]$Version = "",
    [string]$SignCertThumbprint = "",
    [string]$SignCertPfx = "",
    [string]$SignCertPassword = "",
    [string]$TimestampUrl = "http://timestamp.digicert.com",
    [string]$OrbyndBin = "",
    [switch]$SkipBuild,
    [switch]$SkipMsi
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$NativeDir = Split-Path -Parent $ScriptDir
$RepoRoot = (Resolve-Path (Join-Path $NativeDir "..\..")).Path

$NativeManifest = Join-Path $NativeDir "Cargo.toml"
$ExeManifestSrc = Join-Path $NativeDir "packaging\windows\orbyn-native.exe.manifest"
$WxsPath = Join-Path $NativeDir "packaging\windows\orbyn-native.wxs"
$IconIcoSrc = Join-Path $RepoRoot "desktop\src-tauri\icons\icon.ico"

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $NativeDir "target\package"
}

function Read-WorkspaceVersion {
    param([Parameter(Mandatory = $true)][string]$ManifestPath)
    $inSection = $false
    foreach ($line in Get-Content -LiteralPath $ManifestPath) {
        if ($line -match '^\[workspace\.package\]') {
            $inSection = $true
            continue
        }
        if ($line -match '^\[') {
            $inSection = $false
        }
        if ($inSection -and $line -match '^version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    throw "Could not determine workspace version from $ManifestPath"
}

function Assert-ToolAvailable {
    param([Parameter(Mandatory = $true)][string]$Name)
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        throw "Required tool not found in PATH: $Name"
    }
}

function Invoke-AuthenticodeSign {
    param([Parameter(Mandatory = $true)][string]$TargetPath)

    if ([string]::IsNullOrWhiteSpace($SignCertThumbprint) -and [string]::IsNullOrWhiteSpace($SignCertPfx)) {
        return
    }
    if (-not [string]::IsNullOrWhiteSpace($SignCertThumbprint) -and -not [string]::IsNullOrWhiteSpace($SignCertPfx)) {
        throw "Specify either -SignCertThumbprint or -SignCertPfx, not both."
    }

    Assert-ToolAvailable "signtool.exe"

    $signArgs = @("sign", "/fd", "SHA256", "/tr", $TimestampUrl, "/td", "SHA256")
    if (-not [string]::IsNullOrWhiteSpace($SignCertThumbprint)) {
        $signArgs += @("/sha1", $SignCertThumbprint)
    } else {
        if (-not (Test-Path -LiteralPath $SignCertPfx)) {
            throw "Signing PFX file not found: $SignCertPfx"
        }
        $signArgs += @("/f", $SignCertPfx)
        $pfxPassword = $SignCertPassword
        if ([string]::IsNullOrWhiteSpace($pfxPassword) -and -not [string]::IsNullOrWhiteSpace($env:WINDOWS_SIGN_PFX_PASSWORD)) {
            $pfxPassword = $env:WINDOWS_SIGN_PFX_PASSWORD
        }
        if (-not [string]::IsNullOrWhiteSpace($pfxPassword)) {
            $signArgs += @("/p", $pfxPassword)
        }
    }
    $signArgs += $TargetPath

    Write-Host "==> Signing $TargetPath..."
    & signtool.exe @signArgs
    if ($LASTEXITCODE -ne 0) {
        throw "signtool.exe sign failed for $TargetPath (exit code $LASTEXITCODE)"
    }

    Write-Host "==> Verifying signature for $TargetPath..."
    & signtool.exe verify /pa $TargetPath
    if ($LASTEXITCODE -ne 0) {
        throw "signtool.exe verify failed for $TargetPath (exit code $LASTEXITCODE)"
    }
}

foreach ($requiredPath in @($NativeManifest, $ExeManifestSrc, $WxsPath, $IconIcoSrc)) {
    if (-not (Test-Path -LiteralPath $requiredPath)) {
        throw "Required packaging input not found: $requiredPath"
    }
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = Read-WorkspaceVersion -ManifestPath $NativeManifest
}

if (-not [string]::IsNullOrWhiteSpace($SignCertThumbprint) -and -not [string]::IsNullOrWhiteSpace($SignCertPfx)) {
    throw "Specify either -SignCertThumbprint or -SignCertPfx, not both."
}
if (-not [string]::IsNullOrWhiteSpace($SignCertPfx) -and -not (Test-Path -LiteralPath $SignCertPfx)) {
    throw "Signing PFX file not found: $SignCertPfx"
}
if (-not [string]::IsNullOrWhiteSpace($SignCertThumbprint) -or -not [string]::IsNullOrWhiteSpace($SignCertPfx)) {
    Assert-ToolAvailable "signtool.exe"
}

if (-not $SkipBuild) {
    Assert-ToolAvailable "cargo"
    if ([string]::IsNullOrWhiteSpace($env:RUSTC_WRAPPER) -and (Get-Command "sccache" -ErrorAction SilentlyContinue)) {
        $env:RUSTC_WRAPPER = "sccache"
    }
    Write-Host "==> Building orbyn-native-app.exe (release)..."
    & cargo build --manifest-path $NativeManifest --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed (exit code $LASTEXITCODE)"
    }
}

$AppExeSrc = Join-Path $NativeDir "target\release\orbyn-native-app.exe"
if (-not (Test-Path -LiteralPath $AppExeSrc)) {
    throw "Built binary not found: $AppExeSrc"
}

if ([string]::IsNullOrWhiteSpace($OrbyndBin)) {
    $releaseOrbynd = Join-Path $RepoRoot "target\release\orbynd.exe"
    $debugOrbynd = Join-Path $RepoRoot "target\debug\orbynd.exe"
    if (Test-Path -LiteralPath $releaseOrbynd) {
        $OrbyndBin = $releaseOrbynd
    } elseif (Test-Path -LiteralPath $debugOrbynd) {
        $OrbyndBin = $debugOrbynd
    }
} elseif (-not (Test-Path -LiteralPath $OrbyndBin)) {
    throw "Specified -OrbyndBin not found: $OrbyndBin"
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$OutDirResolved = (Resolve-Path -LiteralPath $OutDir).Path
$StageDir = Join-Path $OutDirResolved "stage"
if (Test-Path -LiteralPath $StageDir) {
    Remove-Item -LiteralPath $StageDir -Recurse -Force
}
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null

Write-Host "==> Staging Windows artifacts in $StageDir..."
$StagedAppExe = Join-Path $StageDir "orbyn-native-app.exe"
Copy-Item -LiteralPath $AppExeSrc -Destination $StagedAppExe
Copy-Item -LiteralPath $ExeManifestSrc -Destination (Join-Path $StageDir "orbyn-native-app.exe.manifest")
Copy-Item -LiteralPath $IconIcoSrc -Destination (Join-Path $StageDir "icon.ico")

$IncludeOrbynd = "false"
if (-not [string]::IsNullOrWhiteSpace($OrbyndBin)) {
    $StagedOrbynd = Join-Path $StageDir "orbynd.exe"
    Copy-Item -LiteralPath $OrbyndBin -Destination $StagedOrbynd
    $IncludeOrbynd = "true"
    Write-Host "==> Staged orbynd.exe from $OrbyndBin"
    Invoke-AuthenticodeSign -TargetPath $StagedOrbynd
} else {
    Write-Host "note: orbynd.exe not found (checked target\release\orbynd.exe and target\debug\orbynd.exe); skipping daemon binary"
}

Invoke-AuthenticodeSign -TargetPath $StagedAppExe

$MsiPath = ""
if (-not $SkipMsi) {
    Assert-ToolAvailable "wix"
    $rawArch = if ([string]::IsNullOrWhiteSpace($env:PROCESSOR_ARCHITECTURE)) { "amd64" } else { $env:PROCESSOR_ARCHITECTURE.ToLowerInvariant() }
    $WixArch = switch ($rawArch) {
        "amd64" { "x64" }
        "x64"   { "x64" }
        "arm64" { "arm64" }
        "x86"   { "x86" }
        default { throw "Unsupported PROCESSOR_ARCHITECTURE for WiX MSI build: $env:PROCESSOR_ARCHITECTURE" }
    }
    $MsiPath = Join-Path $OutDirResolved "Orbyn-Engineering-$Version-$WixArch.msi"

    Write-Host "==> Building MSI installer at $MsiPath (arch: $WixArch)..."
    & wix build $WxsPath `
        -arch $WixArch `
        -d "ProductVersion=$Version" `
        -d "StageDir=$StageDir" `
        -d "IconPath=$IconIcoSrc" `
        -d "IncludeOrbynd=$IncludeOrbynd" `
        -o $MsiPath
    if ($LASTEXITCODE -ne 0) {
        throw "wix build failed (exit code $LASTEXITCODE)"
    }

    Invoke-AuthenticodeSign -TargetPath $MsiPath
}

Write-Host "==> Packaging complete:"
Write-Host "    Stage: $StageDir"
if (-not [string]::IsNullOrWhiteSpace($MsiPath)) {
    Write-Host "    MSI:   $MsiPath"
}
