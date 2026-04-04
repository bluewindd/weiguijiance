param(
  [string]$ResourceRoot = "src-tauri/resources",
  [bool]$RequireSharedWordLibrary = $true
)

$ErrorActionPreference = "Stop"

$required = @(
  "ffmpeg.exe",
  "whisper-cli.exe",
  "whisper_version.txt",
  "model_sha256.json",
  "violation_words_default.json",
  "t2s_table.txt"
)

$okCount = 0
$missingCount = 0

foreach ($item in $required) {
  $path = Join-Path $ResourceRoot $item
  if (Test-Path -LiteralPath $path) {
    Write-Host "OK: $path"
    $okCount++
  } else {
    Write-Host "MISSING: $path"
    $missingCount++
  }
}

$shaFile = Join-Path $ResourceRoot "model_sha256.json"
if (Test-Path -LiteralPath $shaFile) {
  $json = Get-Content -LiteralPath $shaFile -Raw | ConvertFrom-Json
  $hasPlaceholder = $false
  foreach ($prop in $json.PSObject.Properties) {
    if ($prop.Value -eq "占位sha256") {
      $hasPlaceholder = $true
      break
    }
  }
  if ($hasPlaceholder) {
    Write-Host "WARNING: model_sha256.json contains placeholder values"
  }
}

$whisperPath = Join-Path $ResourceRoot "whisper-cli.exe"
if (Test-Path -LiteralPath $whisperPath) {
  $helpText = & cmd /c """$whisperPath"" --help 2>&1" | Out-String
  $isAsrCli = $helpText -match "--model FNAME" -and $helpText -match "--output-file FNAME"
  if ($isAsrCli) {
    Write-Host "OK: whisper-cli.exe matches ASR CLI signature"
  } else {
    Write-Host "FAIL: whisper-cli.exe is not the ASR CLI binary"
    $missingCount++
  }
}

function Get-ChineseText([int[]]$CodePoints) {
  return -join ($CodePoints | ForEach-Object { [char]$_ })
}

$sharedDir1 = Get-ChineseText @(0x62CD, 0x6444, 0x7D20, 0x6750) # 拍摄素材
$sharedDir2 = Get-ChineseText @(0x5E38, 0x7528, 0x8F6F, 0x4EF6) # 常用软件
$sharedWordLibrary = "\\Lanfeng\$sharedDir1\$sharedDir2\violation_words.json"

if (Test-Path -LiteralPath $sharedWordLibrary) {
  Write-Host "OK: shared word library reachable: $sharedWordLibrary"
} else {
  if ($RequireSharedWordLibrary) {
    Write-Host "FAIL: shared word library unreachable: $sharedWordLibrary"
    $missingCount++
  } else {
    Write-Host "WARNING: shared word library unreachable: $sharedWordLibrary"
  }
}

Write-Host "SUMMARY: OK=$okCount MISSING=$missingCount"

if ($missingCount -gt 0) {
  exit 1
}

exit 0
