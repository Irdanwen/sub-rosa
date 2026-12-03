param(
  [switch]$SkipSelfTest
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

function Log([string]$Message) {
  Write-Host "[bundle-hermes-windows] $Message"
}

function Fail([string]$Message) {
  throw "[bundle-hermes-windows] $Message"
}

function Invoke-Native {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [string[]]$Arguments = @()
  )

  & $FilePath @Arguments
  if ($LASTEXITCODE -ne 0) {
    Fail "$FilePath exited with code $LASTEXITCODE."
  }
}

function Resolve-Python {
  $candidates = @(
    @{ Exe = "py"; Args = @("-3.11") },
    @{ Exe = "py"; Args = @("-3.12") },
    @{ Exe = "py"; Args = @("-3.13") },
    @{ Exe = "python"; Args = @() },
    @{ Exe = "python3"; Args = @() }
  )

  foreach ($candidate in $candidates) {
    try {
      $args = @($candidate.Args + @(
        "-c",
        "import sys; raise SystemExit(0 if (3, 11) <= sys.version_info[:2] < (3, 14) else 1)"
      ))
      & $candidate.Exe @args
      if ($LASTEXITCODE -eq 0) {
        return $candidate
      }
    } catch {
    }
  }

  Fail "Python 3.11, 3.12, or 3.13 is required to install uv for the Windows Hermes bundle."
}

# The exact CPython and uv, pinned once for every platform
# (scripts/hermes-runtime-pins.env, read by the macOS script too).
$pins = @{}
foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot "hermes-runtime-pins.env")) {
  # The same grammar as the macOS script and check-release-package.py: a blank
  # line, a # comment, or exactly KEY=1.2.3 (upper-case key, dotted digits).
  if ($line -match '^([A-Z][A-Z0-9_]*)=([0-9]+(\.[0-9]+)*)$') { $pins[$Matches[1]] = $Matches[2] }
}
$pythonVersion = $pins["HERMES_PYTHON_VERSION"]
$uvVersion = $pins["HERMES_UV_VERSION"]
if ($pythonVersion -notmatch '^3\.11\.[0-9]+$' -or [string]::IsNullOrEmpty($uvVersion)) {
  Fail "scripts/hermes-runtime-pins.env does not pin HERMES_PYTHON_VERSION and HERMES_UV_VERSION."
}

# The sha256 of every wheel pip may take for the pinned uv (PyPI, 2026-12-03:
# win32, win_amd64, win_arm64). A uv bump adds its line here, or the script stops.
$uvHashes = @{
  "0.13.12" = @(
    "ba12ae5734b5a354ed85fd973889936f8879bba858f66e53c97194a6698ec9fd",
    "6122dd1196dc2fcd236c4d13a327eeae995ec62bf3b85428c8aef7c72ccf0808",
    "b2901f0d8648dcbb7133dce535373c0d5a260782f63af3942d5935d0f10cf4b7"
  )
}

# The uv version an executable reports, or $null when it does not run (the WinGet
# uv does not start for a user without a profile).
function Get-UvVersion([string]$Exe) {
  try {
    $text = (& $Exe --version 2>$null) -join " "
    if ($LASTEXITCODE -eq 0 -and $text -match '^uv ([0-9][0-9.]*)') { return $Matches[1] }
  } catch {
  }
  return $null
}

function Ensure-Uv {
  # A uv already on the PATH is used only when it IS the pinned one. Any other
  # (older, newer, broken) is left alone: the pinned uv is installed beside it
  # and called by its path.
  $found = Get-Command "uv.exe" -ErrorAction SilentlyContinue
  if ($null -ne $found -and (Get-UvVersion $found.Source) -eq $uvVersion) {
    return @{ Exe = $found.Source; Args = @() }
  }

  if (-not $uvHashes.ContainsKey($uvVersion)) {
    Fail "no sha256 is recorded for uv $uvVersion in Ensure-Uv: add the wheel hashes before bumping HERMES_UV_VERSION."
  }
  $python = Resolve-Python
  Log "uv $uvVersion is not on the PATH; installing it through Python (hash-checked)"
  $requirements = Join-Path ([IO.Path]::GetTempPath()) "uv-$uvVersion-requirements.txt"
  $hashArgs = ($uvHashes[$uvVersion] | ForEach-Object { "--hash=sha256:$_" }) -join " "
  Set-Content -LiteralPath $requirements -Value "uv==$uvVersion $hashArgs" -Encoding ascii
  try {
    Invoke-Native $python.Exe @($python.Args + @("-m", "pip", "install", "--user", "--require-hashes", "--no-deps", "--force-reinstall", "-r", $requirements))
  } finally {
    Remove-Item -LiteralPath $requirements -Force -ErrorAction SilentlyContinue
  }

  $userScriptProbe = @'
import os
import site
import sysconfig

paths = []
for scheme in ("nt_user", "posix_user", "osx_framework_user"):
    try:
        path = sysconfig.get_path("scripts", scheme=scheme)
    except Exception:
        path = None
    if path:
        paths.append(path)
paths.append(os.path.join(site.USER_BASE, "Scripts"))

seen = set()
print(os.pathsep.join(path for path in paths if not (path in seen or seen.add(path))))
'@
  $candidateDirs = (& $python.Exe @($python.Args + @("-c", $userScriptProbe))).Trim() -split [IO.Path]::PathSeparator
  $installed = $null
  foreach ($dir in $candidateDirs) {
    if ([string]::IsNullOrWhiteSpace($dir)) {
      continue
    }
    $candidateUv = Join-Path $dir "uv.exe"
    if (Test-Path -LiteralPath $candidateUv -PathType Leaf) {
      $installed = $candidateUv
      break
    }
  }
  if ($null -eq $installed) {
    $userBase = (& $python.Exe @($python.Args + @("-c", "import site; print(site.USER_BASE)"))).Trim()
    $foundUv = Get-ChildItem -Path $userBase -Filter "uv.exe" -Recurse -File -ErrorAction SilentlyContinue |
      Select-Object -First 1
    if ($null -ne $foundUv) {
      $installed = $foundUv.FullName
    }
  }
  if ($null -eq $installed) {
    Fail "uv installed but uv.exe was not found under the Python user scripts directory."
  }
  $reported = Get-UvVersion $installed
  if ($reported -ne $uvVersion) {
    Fail "the installed uv ($installed) reports '$reported', HERMES_UV_VERSION pins $uvVersion."
  }
  return @{ Exe = $installed; Args = @() }
}

function Invoke-Uv {
  param(
    [Parameter(Mandatory = $true)]$Uv,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [hashtable]$ExtraEnv = @{},
    [string]$WorkingDirectory = ""
  )

  $saved = @{}
  foreach ($key in $ExtraEnv.Keys) {
    $saved[$key] = [Environment]::GetEnvironmentVariable($key, "Process")
    [Environment]::SetEnvironmentVariable($key, [string]$ExtraEnv[$key], "Process")
  }

  $previousLocation = $null
  try {
    if (![string]::IsNullOrWhiteSpace($WorkingDirectory)) {
      $previousLocation = Get-Location
      Set-Location $WorkingDirectory
    }
    Invoke-Native $Uv.Exe @($Uv.Args + $Arguments)
  } finally {
    if ($null -ne $previousLocation) {
      Set-Location $previousLocation
    }
    foreach ($key in $ExtraEnv.Keys) {
      if ($null -eq $saved[$key]) {
        # PowerShell coerces $null to "" when binding the .NET string
        # parameter, which would leave the variable defined with an empty
        # value — uv then rejects it ("expected a boolish value") on every
        # later call. Remove the variable instead of writing "".
        Remove-Item -Path ("Env:" + $key) -ErrorAction SilentlyContinue
      } else {
        [Environment]::SetEnvironmentVariable($key, $saved[$key], "Process")
      }
    }
  }
}

function Read-Pin([string]$BridgePath, [string]$Name) {
  $lines = Get-Content -Path $BridgePath
  $declaration = "const $Name" + ": &str ="
  for ($index = 0; $index -lt $lines.Count; $index++) {
    if ($lines[$index].Contains($declaration)) {
      for ($inner = $index; $inner -lt [Math]::Min($index + 3, $lines.Count); $inner++) {
        if ($lines[$inner] -match '"([^"]+)"') {
          return $Matches[1]
        }
      }
    }
  }
  Fail "could not read $Name from $BridgePath."
}

function Get-Tarball {
  # Downloading the pinned Hermes source used to be a bare Invoke-WebRequest,
  # which is unauthenticated -- and GitHub's anonymous rate limit is shared
  # across the whole hosted-runner IP pool. A busy hour therefore answers
  # "429 Too Many Requests" and fails the release for reasons that have
  # nothing to do with the release. Two fixes, both required:
  #
  #   * authenticate when a token exists. The 429 came from github.com's own
  #     anti-scraping response on the FIRST hop, and an authenticated request
  #     there gets the per-token limit instead of the per-IP one. The URL then
  #     302s to codeload.github.com and PowerShell drops the header across
  #     hosts, which is correct and does not matter: the first hop is the one
  #     that refused us.
  #   * retry anyway, because a rate limit is transient by definition and a
  #     signed release is too expensive to throw away over one HTTP status.
  param(
    [Parameter(Mandatory = $true)][string] $Url,
    [Parameter(Mandatory = $true)][string] $OutFile
  )
  $headers = @{ "User-Agent" = "sub-rosa-release" }
  $token = $env:GITHUB_TOKEN
  if ([string]::IsNullOrWhiteSpace($token)) { $token = $env:GH_TOKEN }
  if (-not [string]::IsNullOrWhiteSpace($token)) {
    $headers["Authorization"] = "Bearer $token"
    Log "downloading with an authenticated request"
  }
  else {
    Log "no GITHUB_TOKEN in the environment: downloading anonymously, which is rate limited"
  }

  $delays = @(0, 5, 15, 45, 90, 180, 300)
  for ($attempt = 0; $attempt -lt $delays.Count; $attempt++) {
    if ($delays[$attempt] -gt 0) {
      Log "retrying the download in $($delays[$attempt])s (attempt $($attempt + 1) of $($delays.Count))"
      Start-Sleep -Seconds $delays[$attempt]
    }
    try {
      Invoke-WebRequest -Uri $Url -OutFile $OutFile -Headers $headers -MaximumRedirection 5
      return
    }
    catch {
      $status = $null
      if ($null -ne $_.Exception.Response) {
        $status = [int] $_.Exception.Response.StatusCode
      }
      # 4xx that is not a rate limit means the pin is wrong, and no amount of
      # waiting fixes a wrong URL.
      if ($null -ne $status -and $status -ge 400 -and $status -lt 500 -and $status -ne 429) {
        Fail "downloading the Hermes tarball failed with HTTP $status. The pinned URL is probably wrong."
      }
      $where = if ($null -ne $status) { "HTTP $status" } else { "no response" }
      Log "download attempt failed ($where): $($_.Exception.Message)"
    }
  }
  Fail "could not download the Hermes tarball after $($delays.Count) attempts."
}

$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$outParent = Join-Path $root ".tauri-hermes"
$out = Join-Path $outParent "hermes"
$work = Join-Path $outParent "work-windows"
$bridgeRs = Join-Path $root "src-tauri\src\hermes_bridge.rs"

$commit = Read-Pin $bridgeRs "HERMES_AGENT_INSTALL_COMMIT"
$tarballUrl = Read-Pin $bridgeRs "HERMES_SOURCE_TARBALL_URL"
$tarballSha256 = (Read-Pin $bridgeRs "HERMES_SOURCE_TARBALL_SHA256").ToLowerInvariant()
Log "pin: $commit"

Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $out, $work
New-Item -ItemType Directory -Force -Path $out, $work | Out-Null

$uv = Ensure-Uv
Log "uv: $(& $uv.Exe @($uv.Args + @('--version')))"

Log "downloading hermes-agent@$commit"
$archive = Join-Path $work "hermes-agent.tar.gz"
Get-Tarball -Url $tarballUrl -OutFile $archive
$actualSha256 = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
if ($actualSha256 -ne $tarballSha256) {
  Fail "tarball sha256 mismatch: expected $tarballSha256, got $actualSha256."
}

Invoke-Native "tar" @("-xzf", $archive, "-C", $work)
$unpacked = Get-ChildItem -Path $work -Directory |
  Where-Object { $_.Name -like "hermes-agent-*" } |
  Select-Object -First 1
if ($null -eq $unpacked) {
  Fail "tarball did not contain a hermes-agent directory."
}
Move-Item -Path $unpacked.FullName -Destination (Join-Path $out "hermes-agent")
$agentDir = Join-Path $out "hermes-agent"

# Fork patch: fix the plugins/cron sys.path shadow that 500s the Routines page.
# Mirror of scripts/patch-hermes-cron-shadow.sh (see it for the root cause).
# The two platform adapters insert their grandparent (hermes-agent/plugins) at
# sys.path[0], shadowing the core `cron` package with the plugins/cron plugin;
# point the insert at the hermes-agent root (parents[3]) instead.
$cronShadowBad  = 'sys.path.insert(0, str(_Path(__file__).resolve().parents[2]))'
$cronShadowGood = 'sys.path.insert(0, str(_Path(__file__).resolve().parents[3]))'
$cronShadowPatched = 0
foreach ($rel in @("plugins\platforms\raft\adapter.py", "plugins\platforms\discord\adapter.py")) {
  $f = Join-Path $agentDir $rel
  if (!(Test-Path -LiteralPath $f -PathType Leaf)) { continue }
  $content = Get-Content -LiteralPath $f -Raw
  if ($content.Contains($cronShadowGood)) { $cronShadowPatched = 1; continue }
  if (!$content.Contains($cronShadowBad)) {
    Fail "${rel}: expected cron-shadow insert line not found - upstream changed, re-audit the fix."
  }
  $content = $content.Replace($cronShadowBad, $cronShadowGood)
  Set-Content -LiteralPath $f -Value $content -NoNewline
  $cronShadowPatched = 1
  Log "patched cron-shadow: $rel"
}
if ($cronShadowPatched -eq 0) {
  Fail "no adapter files present to patch - hermes layout changed."
}

# Fork patch: accept the Windows webview origin on WebSocket upgrades.
# Mirror of scripts/patch-hermes-ws-origin.sh (see it for the root cause).
# The dashboard's /api/ws DNS-rebinding guard only accepts http(s) Origins
# whose host is in _LOOPBACK_HOST_VALUES; the Windows Tauri webview lives on
# http://tauri.localhost, so every chat WebSocket was refused (close 4403
# before accept) -> "Could not connect to Hermes gateway." *.localhost is
# loopback-only per RFC 6761, so the entry adds no rebinding surface.
$wsOriginFile = Join-Path $agentDir "hermes_cli\web_server.py"
# Leading indentation anchors the match to the _LOOPBACK_HOST_VALUES member
# line; the same substring also appears unindented inside the unrelated
# _local_dashboard_request local_hosts literal, which must stay untouched.
$wsOriginBad  = '    "localhost", "127.0.0.1", "::1",'
$wsOriginGood = '    "localhost", "127.0.0.1", "::1", "tauri.localhost",'
if (!(Test-Path -LiteralPath $wsOriginFile -PathType Leaf)) {
  Fail "hermes_cli\web_server.py missing - hermes layout changed, re-audit the ws-origin fix."
}
$wsOriginText = Get-Content -LiteralPath $wsOriginFile -Raw
if (!$wsOriginText.Contains('"tauri.localhost"')) {
  if (!$wsOriginText.Contains($wsOriginBad)) {
    Fail "web_server.py: expected _LOOPBACK_HOST_VALUES line not found - upstream changed, re-audit the ws-origin fix."
  }
  $wsOriginText = $wsOriginText.Replace($wsOriginBad, $wsOriginGood)
  Set-Content -LiteralPath $wsOriginFile -Value $wsOriginText -NoNewline
  Log "patched ws-origin: hermes_cli\web_server.py"
}

# Give this Hermes home its own gateway service (mirror of
# scripts/patch-hermes-service-label.sh, see it for the root cause): any home
# outside %LOCALAPPDATA%\hermes counted as the default root and claimed the
# bare Hermes_Gateway task, so Sub Rosa's homes and a standalone Hermes took
# over one another's gateway. Only the first `if home == default:` inside
# _profile_suffix (_profile_arg has the same line). Read and written as UTF-8
# without BOM: gateway.py holds non-ASCII text a default encoding would mangle.
$serviceLabelFile = Join-Path $agentDir "hermes_cli\gateway.py"
if (Test-Path -LiteralPath $serviceLabelFile -PathType Leaf) {
  $utf8 = New-Object System.Text.UTF8Encoding $false
  $serviceLabelText = [System.IO.File]::ReadAllText($serviceLabelFile, $utf8)
  if (!$serviceLabelText.Contains("patch-hermes-service-label")) {
    $serviceLabelBad = "`n    if home == default:"
    $serviceLabelGood = "`n    # Sub Rosa (patch-hermes-service-label.sh): only the platform home is the default." +
      "`n    from hermes_constants import _get_platform_default_hermes_home" +
      "`n    if home == default and home == _get_platform_default_hermes_home().resolve():"
    $fnAt = $serviceLabelText.IndexOf("`ndef _profile_suffix() -> str:")
    $lineAt = -1
    $nextFnAt = -1
    if ($fnAt -ge 0) {
      $lineAt = $serviceLabelText.IndexOf($serviceLabelBad, $fnAt, [System.StringComparison]::Ordinal)
      $nextFnAt = $serviceLabelText.IndexOf("`ndef ", $fnAt + 1, [System.StringComparison]::Ordinal)
    }
    if ($lineAt -lt 0 -or ($nextFnAt -ge 0 -and $lineAt -gt $nextFnAt)) {
      Fail "gateway.py: expected _profile_suffix default-root test not found - upstream changed, re-audit the service-label fix."
    }
    $serviceLabelText = $serviceLabelText.Substring(0, $lineAt) + $serviceLabelGood +
      $serviceLabelText.Substring($lineAt + $serviceLabelBad.Length)
    [System.IO.File]::WriteAllText($serviceLabelFile, $serviceLabelText, $utf8)
    Log "patched service-label: hermes_cli\gateway.py"
  }
} else {
  Fail "hermes_cli\gateway.py missing - hermes layout changed, re-audit the service-label fix."
}

# Hermes 0.19 web imports apps/shared, so apps must remain through the build.
foreach ($prune in @("tests", "website", ".github")) {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue (Join-Path $agentDir $prune)
}

$licenseFiles = Get-ChildItem -Path $agentDir -Recurse -File |
  Where-Object { $_.Name -match '^(LICENSE(\..*)?|NOTICE(\..*)?|COPYING(\..*)?)$' } |
  Sort-Object FullName
if (!(Test-Path -LiteralPath (Join-Path $agentDir "LICENSE") -PathType Leaf)) {
  Fail "hermes-agent LICENSE missing from pinned tarball."
}
if (($licenseFiles | Measure-Object).Count -eq 0) {
  Fail "no Hermes license or notice files found."
}

$noticesDir = Join-Path $out "third_party_notices"
New-Item -ItemType Directory -Force -Path $noticesDir | Out-Null
$noticeLines = @(
  "Third-party notices for bundled Hermes runtime",
  "",
  "Hermes Agent source: $tarballUrl",
  "Hermes Agent commit: $commit",
  "",
  "Preserved upstream license and notice files:"
)
foreach ($file in $licenseFiles) {
  $relative = [IO.Path]::GetRelativePath($agentDir, $file.FullName).Replace("\", "/")
  $noticeLines += "- hermes-agent/$relative"
}
[IO.File]::WriteAllLines((Join-Path $noticesDir "THIRD_PARTY_NOTICES.txt"), $noticeLines, [Text.UTF8Encoding]::new($false))

if ($null -eq (Get-Command "npm.cmd" -ErrorAction SilentlyContinue)) {
  Fail "npm is required to prebuild the Hermes dashboard web UI."
}
Log "prebuilding dashboard web UI"
Push-Location (Join-Path $agentDir "web")
try {
  Invoke-Native "npm.cmd" @("ci", "--no-audit", "--no-fund")
  Invoke-Native "npm.cmd" @("run", "build")
} finally {
  Pop-Location
}
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue `
  (Join-Path $agentDir "node_modules"),
  (Join-Path $agentDir "web\node_modules"),
  (Join-Path $agentDir "ui-tui\node_modules"),
  (Join-Path $agentDir "apps")
if (!(Test-Path -LiteralPath (Join-Path $agentDir "hermes_cli\web_dist\index.html") -PathType Leaf)) {
  Fail "web_dist missing after build."
}

Log "installing standalone CPython $pythonVersion"
Invoke-Uv $uv @("python", "install", $pythonVersion) @{
  UV_PYTHON_INSTALL_DIR = (Join-Path $out "python")
  UV_PYTHON_INSTALL_BIN = "0"
  UV_NO_CONFIG = "1"
}

$pythonRoot = Join-Path $out "python"
$pythonInstall = Get-ChildItem -Path $pythonRoot -Directory |
  Where-Object { $_.Name -like "cpython-3.11*" } |
  Select-Object -First 1
if ($null -eq $pythonInstall) {
  Fail "uv did not install a cpython-3.11 runtime."
}
$currentPythonRoot = Join-Path $pythonRoot "current"
if (($pythonInstall.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
  Log "copying CPython runtime out of uv reparse point"
  New-Item -ItemType Directory -Force -Path $currentPythonRoot | Out-Null
  Copy-Item -Recurse -Force -Path (Join-Path $pythonInstall.FullName "*") -Destination $currentPythonRoot
  Remove-Item -Recurse -Force -LiteralPath $pythonInstall.FullName
} else {
  Move-Item -Path $pythonInstall.FullName -Destination $currentPythonRoot
}
if (((Get-Item -LiteralPath $currentPythonRoot).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
  Fail "bundled python runtime is still a reparse point: $currentPythonRoot"
}
$py = Join-Path $pythonRoot "current\python.exe"
if (!(Test-Path -LiteralPath $py -PathType Leaf)) {
  Fail "bundled python missing at $py."
}
$installedPython = (& $py -c "import platform; print(platform.python_version())").Trim()
if ($installedPython -ne $pythonVersion) {
  Fail "bundled CPython is $installedPython, scripts/hermes-runtime-pins.env pins $pythonVersion."
}

Log "installing python deps"
$venvDir = Join-Path $agentDir "venv"
$syncSucceeded = $true
try {
  Invoke-Uv $uv @("sync", "--extra", "all", "--locked", "--python", $py) @{
    UV_PROJECT_ENVIRONMENT = $venvDir
    UV_NO_CONFIG = "1"
    UV_PYTHON_INSTALL_DIR = $pythonRoot
  } $agentDir
} catch {
  $syncSucceeded = $false
  Log "lockfile sync unavailable; falling back to: uv pip install -e .[all]"
}
if (!$syncSucceeded) {
  Invoke-Uv $uv @("pip", "install", "-p", $venvDir, "-e", ".[all]") @{
    UV_NO_CONFIG = "1"
    UV_PYTHON_INSTALL_DIR = $pythonRoot
  } $agentDir
}

$venvSp = Join-Path $venvDir "Lib\site-packages"
$baseSp = Join-Path $pythonRoot "current\Lib\site-packages"
foreach ($path in @($venvSp, $baseSp)) {
  if (!(Test-Path -LiteralPath $path -PathType Container)) {
    Fail "site-packages directory missing: $path"
  }
}

Get-ChildItem -Path $venvSp -Force |
  Where-Object { $_.Name -like "*editable*" -or $_.Name -like "_hermes*" } |
  Remove-Item -Recurse -Force
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue (Join-Path $venvDir "Scripts")

[IO.File]::WriteAllLines(
  (Join-Path $baseSp "hermes-bundle.pth"),
  @(
    "../../../../hermes-agent",
    "../../../../hermes-agent/venv/Lib/site-packages"
  ),
  [Text.UTF8Encoding]::new($false)
)
[IO.File]::WriteAllText(
  (Join-Path $baseSp "sitecustomize.py"),
  "import sys`n`nsys.dont_write_bytecode = True`n",
  [Text.UTF8Encoding]::new($false)
)

Log "precompiling bytecode"
try {
  Invoke-Native $py @("-m", "compileall", "-q", "--invalidation-mode", "checked-hash", $agentDir, $baseSp)
} catch {
  Log "bytecode precompile skipped some files"
}

$links = Get-ChildItem -Path $out -Recurse -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue |
  Select-Object -First 5
if (($links | Measure-Object).Count -gt 0) {
  $linkList = ($links | ForEach-Object { $_.FullName }) -join "`n"
  Fail "bundle still contains reparse points:`n$linkList"
}

Log "building relocatable launcher"
$binDir = Join-Path $out "bin"
New-Item -ItemType Directory -Force -Path $binDir | Out-Null
$launcherSource = Join-Path $work "hermes-launcher.rs"
@'
use std::{
    env,
    path::PathBuf,
    process::{exit, Command},
};

fn main() {
    let exe = env::current_exe().unwrap_or_else(|error| {
        eprintln!("Could not resolve launcher path: {error}");
        exit(1);
    });
    let root = exe
        .parent()
        .and_then(|path| path.parent())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            eprintln!("Could not resolve Hermes bundle root.");
            exit(1);
        });
    let python = root.join("python").join("current").join("python.exe");
    let mut cmd = Command::new(python);
    cmd.arg("-m")
        .arg("hermes_cli.main")
        .args(env::args_os().skip(1))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONNOUSERSITE", "1");
    match cmd.status() {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("Could not start bundled Hermes Python: {error}");
            exit(1);
        }
    }
}
'@ | Set-Content -Path $launcherSource -Encoding utf8
Invoke-Native "rustc" @($launcherSource, "-O", "-o", (Join-Path $binDir "hermes.exe"))

[IO.File]::WriteAllText((Join-Path $out "PIN"), "$commit`n", [Text.UTF8Encoding]::new($false))

if (!$SkipSelfTest) {
  Log "self-test: running the launcher from a relocated copy"
  $selftestRoot = Join-Path ([IO.Path]::GetTempPath()) ("hermes-bundle-" + [guid]::NewGuid().ToString("N"))
  try {
    $selftest = Join-Path $selftestRoot "re located"
    New-Item -ItemType Directory -Force -Path $selftest | Out-Null
    Copy-Item -Recurse -Path $out -Destination (Join-Path $selftest "hermes")
    $testHome = Join-Path $selftestRoot "hermes-home"
    New-Item -ItemType Directory -Force -Path $testHome | Out-Null
    $previousHome = $env:HERMES_HOME
    try {
      $env:HERMES_HOME = $testHome
      Invoke-Native (Join-Path $selftest "hermes\bin\hermes.exe") @("--version")
      Invoke-Native (Join-Path $selftest "hermes\python\current\python.exe") @("-c", "import hermes_cli.main")
    } finally {
      $env:HERMES_HOME = $previousHome
    }
  } finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $selftestRoot
  }
}

Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $work
$size = (Get-ChildItem -Path $out -Recurse -File | Measure-Object -Property Length -Sum).Sum
Log ("bundle size: {0:N1} MB" -f ($size / 1MB))
Log "done: $out"
