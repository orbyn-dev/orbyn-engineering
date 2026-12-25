# Installs the `orbyn` command on Windows from a GitHub release, without the desktop app.
#
#   irm https://raw.githubusercontent.com/orbyn-dev/orbyn-engineering/main/scripts/install.ps1 | iex
#
# $env:ORBYN_VERSION = "1.2.3" pins an exact release; $env:ORBYN_CHANNEL = "nightly"
# takes the nightly release instead of the latest stable one. The command and its
# service go to ~\.local\share\orbyn\cli and a small launcher to ~\.local\bin\orbyn.cmd
# (ORBYN_INSTALL_DIR and ORBYN_HOME move them). The archive must match its .sha256.
# On macOS, use install.sh.
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

# Throws rather than exits, so `irm | iex` leaves the caller's PowerShell open.
function Fail($message) {
  throw "orbyn install: $message"
}

function Setting($name, $default) {
  $value = [Environment]::GetEnvironmentVariable($name)
  if ([string]::IsNullOrEmpty($value)) { $default } else { $value }
}

$repo = "orbyn-dev/orbyn-engineering"
$base = Setting "ORBYN_INSTALL_BASE" "https://github.com/$repo/releases"
$bin = Setting "ORBYN_INSTALL_DIR" (Join-Path $HOME ".local\bin")
$home_ = Setting "ORBYN_HOME" (Join-Path $HOME ".local\share\orbyn")
$channel = Setting "ORBYN_CHANNEL" "stable"
$version = Setting "ORBYN_VERSION" ""

if ($version) {
  # A version names one release folder: digits first, then letters, digits, dots, plus and hyphen only, so it cannot
  # carry a path, a query, a space or a newline into the download address. -cnotmatch is case-sensitive and \z anchors
  # the end without the newline exception of $, so this accepts exactly what the shell installer's case guards do.
  if ($version -cnotmatch '^v?[0-9][0-9A-Za-z.+-]*\z') {
    Fail "ORBYN_VERSION must look like 1.2.3 or v1.2.3-beta.1, not '$version'."
  }
  $url = "$base/download/v$($version.TrimStart('v'))"
} elseif ($channel -eq "stable") {
  $url = "$base/latest/download"
} elseif ($channel -eq "nightly") {
  $url = "$base/download/nightly"
} else {
  Fail "ORBYN_CHANNEL must be stable or nightly, not '$channel'."
}

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
switch ("$arch") {
  "X64" { $target = "x86_64-pc-windows-msvc" }
  "Arm64" { $target = "aarch64-pc-windows-msvc" }
  default { Fail "this processor ($arch) has no build." }
}
if ([Environment]::OSVersion.Platform -ne "Win32NT") {
  Fail "this script installs on Windows; on macOS run install.sh."
}

$asset = "orbyn-cli-$target.tar.gz"
$work = Join-Path ([IO.Path]::GetTempPath()) ("orbyn-install-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
try {
  Write-Host "Downloading $url/$asset"
  try {
    Invoke-WebRequest -UseBasicParsing -Uri "$url/$asset" -OutFile (Join-Path $work $asset)
    Invoke-WebRequest -UseBasicParsing -Uri "$url/$asset.sha256" -OutFile (Join-Path $work "$asset.sha256")
  } catch {
    Fail "could not download $asset. Is there a release for this channel or version?"
  }

  $expected = ((Get-Content -Raw (Join-Path $work "$asset.sha256")) -split '\s+')[0]
  $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $work $asset)).Hash
  if (-not $expected -or $expected.ToLowerInvariant() -ne $actual.ToLowerInvariant()) {
    Fail "$asset does not match its checksum; nothing was installed."
  }

  $cli = Join-Path $work "cli"
  New-Item -ItemType Directory -Path $cli | Out-Null
  # Windows 10 and later ship tar.exe; the system copy avoids a Git or MSYS tar on PATH.
  $tar = Join-Path $env:SystemRoot "System32\tar.exe"
  if (-not (Test-Path $tar)) { $tar = "tar" }
  & $tar -xzf (Join-Path $work $asset) -C $cli
  if ($LASTEXITCODE -ne 0) { Fail "could not unpack $asset; nothing was installed." }
  if (-not (Test-Path (Join-Path $cli "orbyn.exe")) -or -not (Test-Path (Join-Path $cli "orbynd.exe"))) {
    Fail "$asset does not hold orbyn.exe and orbynd.exe; nothing was installed."
  }
  $index = Join-Path $cli "ui/index.html"
  $indexItem = if (Test-Path -LiteralPath $index -PathType Leaf) { Get-Item -LiteralPath $index -Force }
  if (-not $indexItem -or $indexItem.LinkType -or ($indexItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $indexItem.Length -eq 0) {
    Fail "$asset needs a nonempty ui/index.html. Nothing was installed."
  }
  New-Item -ItemType Directory -Force -Path $home_, $bin | Out-Null
  $installed = Join-Path $home_ "cli"
  $old = Join-Path $home_ "cli.old"
  # Neither the launcher nor its temporary file can move with the package.
  $separator = [IO.Path]::DirectorySeparatorChar
  $binPath = [IO.Path]::GetFullPath($bin).TrimEnd($separator) + $separator
  foreach ($folder in @($installed, $old)) {
    $prefix = [IO.Path]::GetFullPath($folder).TrimEnd($separator) + $separator
    if ($binPath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
      Fail "ORBYN_INSTALL_DIR must be outside cli and cli.old."
    }
  }
  # A launcher rather than a copy, so `orbyn` finds `orbynd` and the UI beside itself.
  $launcher = Join-Path $bin "orbyn.cmd"
  # cmd reads batch files in the active code page. Switch before it reads the
  # UTF-8 path, then restore the caller's code page and the command's exit status.
  # The saved code page is digits only (German prints "850."); Ctrl+C then Y at "Terminate batch job" skips the restore.
  $launcherText = @(
    '@echo off'
    'setlocal DisableDelayedExpansion'
    'for /f "tokens=2 delims=:." %%c in (''""%SystemRoot%\System32\chcp.com""'') do for %%d in (%%c) do set "_orbyn_cp=%%d"'
    '"%SystemRoot%\System32\chcp.com" 65001 >nul'
    "`"$($installed.Replace('%', '%%'))\orbyn.exe`" %*"
    'set "_orbyn_exit=%errorlevel%"'
    '"%SystemRoot%\System32\chcp.com" %_orbyn_cp% >nul'
    'endlocal & exit /b %_orbyn_exit%'
    ''
  ) -join "`r`n"
  # Finish the copy on the destination volume before moving the current command.
  $stage = Join-Path $home_ (".orbyn-install." + [Guid]::NewGuid())
  $backup = "$stage.old"
  $nextLauncher = Join-Path $bin (".orbyn." + [Guid]::NewGuid())
  $priorLauncher = "$nextLauncher.old"
  $switched = $false
  try {
    [IO.File]::WriteAllText($nextLauncher, $launcherText, [Text.UTF8Encoding]::new($false))
    Copy-Item -LiteralPath $cli -Destination $stage -Recurse
    if (Test-Path -LiteralPath $installed) {
      Move-Item -LiteralPath $installed -Destination $backup
    }
    # A junction can point into the moved directory even when the path strings differ.
    if (![IO.File]::Exists($nextLauncher)) { Fail "ORBYN_INSTALL_DIR moved with the package." }
    Move-Item -LiteralPath $stage -Destination $installed
    $switched = $true
    if ([IO.File]::Exists($launcher)) {
      [IO.File]::Replace($nextLauncher, $launcher, $priorLauncher)
    } else {
      [IO.File]::Move($nextLauncher, $launcher)
    }
    if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Recurse -Force }
  } finally {
    if ($switched -and [IO.File]::Exists($nextLauncher)) {
      try {
        Move-Item -LiteralPath $installed -Destination $stage
      } catch {
        [Console]::Error.WriteLine("orbyn install: could not undo package switch: $($_.Exception.Message)")
      }
    }
    if (!(Test-Path -LiteralPath $installed) -and (Test-Path -LiteralPath $backup)) {
      try {
        Move-Item -LiteralPath $backup -Destination $installed
      } catch {
        [Console]::Error.WriteLine("orbyn install: restore the previous command from $backup ($($_.Exception.Message))")
      }
    }
    if ([IO.File]::Exists($priorLauncher) -and ![IO.File]::Exists($launcher)) {
      try {
        [IO.File]::Move($priorLauncher, $launcher)
      } catch {
        [Console]::Error.WriteLine("orbyn install: restore the previous launcher from $priorLauncher ($($_.Exception.Message))")
      }
    }
    Remove-Item -LiteralPath $nextLauncher -Force -ErrorAction SilentlyContinue
    if ([IO.File]::Exists($launcher)) {
      Remove-Item -LiteralPath $priorLauncher -Force -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
  }

  Write-Host "Installed orbyn to $launcher"

  $path = [Environment]::GetEnvironmentVariable("Path", "User")
  if (-not (($path -split ';') -contains $bin)) {
    Write-Host "Add $bin to your PATH to run orbyn from any folder."
  }
} finally {
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
