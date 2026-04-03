$ErrorActionPreference = "Stop"

$required = @(
  "src-tauri/resources/ffmpeg.exe",
  "src-tauri/resources/whisper-cli.exe",
  "src-tauri/resources/whisper_version.txt",
  "src-tauri/resources/model_sha256.json",
  "src-tauri/resources/violation_words_default.json",
  "src-tauri/resources/t2s_table.txt"
)

$okCount = 0
$missingCount = 0

foreach ($path in $required) {
  if (Test-Path -LiteralPath $path) {
    Write-Host "OK: $path"
    $okCount++
  } else {
    Write-Host "MISSING: $path"
    $missingCount++
  }
}

$shaFile = "src-tauri/resources/model_sha256.json"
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

Write-Host "SUMMARY: OK=$okCount MISSING=$missingCount"

if ($missingCount -gt 0) {
  exit 1
}

exit 0
