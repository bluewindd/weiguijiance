# Local preflight script (no local Tauri packaging on this machine)
# Usage: powershell -File scripts/package.ps1

$ErrorActionPreference = "Stop"
Set-Location -Path (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location ..

Write-Host "=== [1/5] check resources ===" -ForegroundColor Cyan
& .\scripts\verify-resources.ps1
if ($LASTEXITCODE -ne 0) {
    Write-Host "Resource check failed." -ForegroundColor Red
    exit 1
}

Write-Host "=== [2/5] backend smoke ===" -ForegroundColor Cyan
& .\scripts\smoke-backend.ps1
if ($LASTEXITCODE -ne 0) {
    Write-Host "Backend smoke failed." -ForegroundColor Red
    exit 1
}

Write-Host "=== [3/5] frontend build ===" -ForegroundColor Cyan
npm run build
if ($LASTEXITCODE -ne 0) {
    Write-Host "Frontend build failed." -ForegroundColor Red
    exit 1
}

Write-Host "=== [4/5] skip local tauri build ===" -ForegroundColor Yellow
Write-Host "Current machine is NOT the final packaging environment." -ForegroundColor Yellow

Write-Host "=== [5/5] next step ===" -ForegroundColor Green
Write-Host "Preflight passed. Commit + push, then use GitHub Actions for installer build." -ForegroundColor Green
exit 0
