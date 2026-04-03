# 违规词检测工具 — 打包脚本
# 用法：在项目根目录执行 powershell -File scripts/package.ps1
# 前提：src-tauri/resources/ 下已放置所有真实二进制文件

$ErrorActionPreference = "Stop"
Set-Location -Path (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location ..

Write-Host "=== [1/4] 验证资源文件 ===" -ForegroundColor Cyan
& .\scripts\verify-resources.ps1
if ($LASTEXITCODE -ne 0) {
    Write-Host "资源验证失败，终止打包。" -ForegroundColor Red
    exit 1
}

Write-Host "=== [2/4] 构建前端 ===" -ForegroundColor Cyan
npm run build
if ($LASTEXITCODE -ne 0) {
    Write-Host "前端构建失败，终止打包。" -ForegroundColor Red
    exit 1
}

Write-Host "=== [3/4] 构建 Tauri 安装包 ===" -ForegroundColor Cyan
cargo tauri build
if ($LASTEXITCODE -ne 0) {
    Write-Host "Tauri 构建失败，终止打包。" -ForegroundColor Red
    exit 1
}

Write-Host "=== [4/4] 输出产物路径 ===" -ForegroundColor Cyan
$installer = Get-ChildItem -Path "src-tauri\target\release\bundle\nsis" -Filter "*.exe" | Select-Object -First 1
if ($installer) {
    Write-Host "安装包已生成：$($installer.FullName)" -ForegroundColor Green
} else {
    Write-Host "未找到安装包，请检查构建日志。" -ForegroundColor Yellow
}
