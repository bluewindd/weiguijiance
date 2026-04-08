Param(
    [string]$RepoRoot = "."
)

$ErrorActionPreference = "Stop"

function Assert-Contains {
    Param(
        [string]$Content,
        [string]$Pattern,
        [string]$Message
    )

    if ($Content -notmatch [regex]::Escape($Pattern)) {
        throw $Message
    }
}

$edgeAgentPath = Join-Path $RepoRoot "src-tauri\src\core\edge_agent.rs"
$mainPath = Join-Path $RepoRoot "src-tauri\src\main.rs"
if (-not (Test-Path $edgeAgentPath)) {
    throw "Phase9 smoke failed: edge_agent.rs not found at $edgeAgentPath"
}
if (-not (Test-Path $mainPath)) {
    throw "Phase9 smoke failed: main.rs not found at $mainPath"
}

$edgeAgent = Get-Content -Raw $edgeAgentPath
$mainRs = Get-Content -Raw $mainPath

Assert-Contains $mainRs "--edge-agent" "Phase9 smoke failed: missing headless launch contract '--edge-agent'."
Assert-Contains $edgeAgent "DEFAULT_HEARTBEAT_INTERVAL_SEC: u64 = 30" "Phase9 smoke failed: missing heartbeat interval baseline."
Assert-Contains $edgeAgent 'start: "19:00"' "Phase9 smoke failed: missing default schedule start 19:00."
Assert-Contains $edgeAgent 'end: "09:00"' "Phase9 smoke failed: missing default schedule end 09:00."
Assert-Contains $edgeAgent "outside_schedule_window" "Phase9 smoke failed: missing local gate reason outside_schedule_window."
Assert-Contains $edgeAgent "/api/edge/register" "Phase9 smoke failed: missing register endpoint contract."
Assert-Contains $edgeAgent "/api/edge/heartbeat" "Phase9 smoke failed: missing heartbeat endpoint contract."
Assert-Contains $edgeAgent "/api/edge/tasks/claim" "Phase9 smoke failed: missing claim endpoint contract."
Assert-Contains $edgeAgent "/api/edge/tasks/" "Phase9 smoke failed: missing task route contract."
Assert-Contains $edgeAgent "/result" "Phase9 smoke failed: missing result report contract."

Write-Host "Phase9 smoke passed: edge backend contracts are present."
