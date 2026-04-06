param(
  [string]$TargetDir = "src-tauri/resources/python_runtime",
  [string]$PythonVersion = "3.11.9",
  [switch]$SkipInstallPackages
)

$ErrorActionPreference = "Stop"

function Write-Step($msg) {
  Write-Host "[faster-runtime] $msg" -ForegroundColor Cyan
}

$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root $TargetDir
$zipName = "python-$PythonVersion-embed-amd64.zip"
$zipUrl = "https://www.python.org/ftp/python/$PythonVersion/$zipName"
$zipPath = Join-Path $env:TEMP $zipName
$getPip = Join-Path $env:TEMP "get-pip.py"

Write-Step "prepare target dir: $target"
if (Test-Path $target) {
  Remove-Item -Recurse -Force $target
}
New-Item -ItemType Directory -Force -Path $target | Out-Null

Write-Step "download embeddable python: $zipUrl"
Invoke-WebRequest -Uri $zipUrl -OutFile $zipPath

Write-Step "extract runtime"
Expand-Archive -Path $zipPath -DestinationPath $target -Force

$pth = Get-ChildItem $target -Filter "python*._pth" | Select-Object -First 1
if (-not $pth) {
  throw "python*._pth not found under $target"
}

Write-Step "patch $($pth.Name) to enable site-packages"
$zipEntry = (Get-ChildItem $target -Filter "python*.zip" | Select-Object -First 1).Name
if (-not $zipEntry) { $zipEntry = "python311.zip" }
$pthContent = @"
$zipEntry
.
Lib
Lib\site-packages

import site
"@
Set-Content -Path $pth.FullName -Value $pthContent -Encoding ASCII

$pythonExe = Join-Path $target "python.exe"
if (-not (Test-Path $pythonExe)) {
  throw "python.exe not found: $pythonExe"
}

if (-not $SkipInstallPackages) {
  Write-Step "bootstrap pip"
  Invoke-WebRequest -Uri "https://bootstrap.pypa.io/get-pip.py" -OutFile $getPip
  & $pythonExe $getPip --no-warn-script-location

  Write-Step "install faster-whisper runtime packages"
  & $pythonExe -m pip install --upgrade pip
  & $pythonExe -m pip install faster-whisper
}

Write-Step "runtime ready: $target"
Write-Host ""
Write-Host "Next:" -ForegroundColor Yellow
Write-Host "1) Build app package (tauri build)." -ForegroundColor Yellow
Write-Host "2) In app settings set ASR engine to faster-whisper." -ForegroundColor Yellow
