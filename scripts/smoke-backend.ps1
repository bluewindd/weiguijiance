param(
  [string]$ResourceRoot = "src-tauri/resources",
  [string]$InputMedia = "",
  [string]$ModelName = "small"
)

$ErrorActionPreference = "Stop"

function Resolve-ModelPath {
  param([string]$ResourceRoot, [string]$ModelName)

  $fileName = if ($ModelName -eq "large-v3-turbo") { "ggml-large-v3-turbo.bin" } else { "ggml-small.bin" }
  $localModel = Join-Path $env:LOCALAPPDATA "violation-detector\models\$fileName"
  if (Test-Path -LiteralPath $localModel) {
    return $localModel
  }

  $bundledModel = Join-Path $ResourceRoot "models\$fileName"
  if (Test-Path -LiteralPath $bundledModel) {
    return $bundledModel
  }

  throw "MODEL_NOT_FOUND: $fileName not found in $localModel or $bundledModel"
}

$ffmpeg = Join-Path $ResourceRoot "ffmpeg.exe"
$whisper = Join-Path $ResourceRoot "whisper-cli.exe"
$model = Resolve-ModelPath -ResourceRoot $ResourceRoot -ModelName $ModelName

if (-not (Test-Path -LiteralPath $ffmpeg)) { throw "FFMPEG_NOT_FOUND: $ffmpeg" }
if (-not (Test-Path -LiteralPath $whisper)) { throw "WHISPER_NOT_FOUND: $whisper" }

$helpText = & cmd /c """$whisper"" --help 2>&1" | Out-String
if ($helpText -notmatch "--model FNAME" -or $helpText -notmatch "--output-file FNAME") {
  throw "INVALID_WHISPER_BINARY: $whisper is not the ASR CLI binary"
}

$workDir = Join-Path $env:TEMP ("violation-detector-smoke-" + [guid]::NewGuid().ToString())
New-Item -ItemType Directory -Force -Path $workDir | Out-Null
$wav = Join-Path $workDir "input.wav"
$outBase = Join-Path $workDir "out_whisper"
$json = "$outBase.json"

try {
  if ($InputMedia -and (Test-Path -LiteralPath $InputMedia)) {
    & cmd /c """$ffmpeg"" -i ""$InputMedia"" -ar 16000 -ac 1 -c:a pcm_s16le -vn ""$wav"" -y >nul 2>&1"
  } else {
    & cmd /c """$ffmpeg"" -f lavfi -i anullsrc=channel_layout=mono:sample_rate=16000 -t 2 -c:a pcm_s16le ""$wav"" -y >nul 2>&1"
  }

  if (-not (Test-Path -LiteralPath $wav)) {
    throw "WAV_NOT_CREATED: $wav"
  }

  $whisperOutput = & cmd /c """$whisper"" -m ""$model"" -f ""$wav"" --language zh -oj -ojf -of ""$outBase"" --threads 4 --beam-size 5 2>&1" | Out-String
  $exitCode = $LASTEXITCODE

  if ($exitCode -ne 0) {
    throw "WHISPER_EXIT_FAILED: exit=$exitCode output=$whisperOutput"
  }

  if (-not (Test-Path -LiteralPath $json)) {
    $match = [regex]::Match($whisperOutput, "output_json: saving output to '([^']+\.json)'")
    if ($match.Success) {
      $json = $match.Groups[1].Value
    }
  }

  if (-not (Test-Path -LiteralPath $json)) {
    $candidates = Get-ChildItem $workDir -Filter *.json -File -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName }
    throw "WHISPER_OUTPUT_MISSING: expected=$outBase.json candidates=$($candidates -join ',') output=$whisperOutput"
  }

  $segmentCount = & node -e "const fs=require('fs');const p=process.argv[1];const d=JSON.parse(fs.readFileSync(p,'utf8'));if(!Array.isArray(d.transcription)){process.exit(2)}console.log(d.transcription.length)" $json
  if ($LASTEXITCODE -ne 0) {
    throw "WHISPER_JSON_INVALID: transcription missing or json parse failed for $json"
  }

  Write-Host "SMOKE_OK"
  Write-Host "FFMPEG=$ffmpeg"
  Write-Host "WHISPER=$whisper"
  Write-Host "MODEL=$model"
  Write-Host "WAV=$wav"
  Write-Host "JSON=$json"
  Write-Host "SEGMENTS=$segmentCount"
}
finally {
  if (Test-Path -LiteralPath $workDir) {
    Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
