# Phase 7E Headless Agent Deployment

## Actual Launch Contract

Current code path is:

- executable: `weiguijiance.exe`
- headless argument: `--edge-agent`

There is no separate `weiguijiance-agent.exe` in the current source tree. If packaging later introduces that filename, it should be treated as a wrapper over this same launch contract.

## Config And Env

Primary config file:

- `%LOCALAPPDATA%\violation-detector\edge_agent.json`

Optional env overrides:

- `VIDEO_GUARD_EDGE_AGENT_CONFIG`
  - absolute path to `edge_agent.json`
- `VIDEO_GUARD_AGENT_AUTOSTART`
  - truthy values such as `1`, `true`, `yes`, `on`

## Minimal Config

```json
{
  "enabled": true,
  "auto_start": true,
  "center_api_base": "http://127.0.0.1:8080",
  "api_key": "",
  "node_id": "edge-editor-01",
  "editor_name": "剪辑A",
  "preferred_model": "medium",
  "heartbeat_interval_sec": 30,
  "schedule_window": {
    "start": "19:00",
    "end": "09:00",
    "timezone": "Asia/Shanghai",
    "enabled": true
  }
}
```

## Manual Verification

1. Run:

```powershell
weiguijiance.exe --edge-agent
```

2. Check center endpoints:

```powershell
curl http://127.0.0.1:8080/api/edge/nodes
curl http://127.0.0.1:8080/api/edge/tasks
```

3. Confirm:

- node registers successfully
- heartbeat updates resource fields
- claimed tasks are inserted into local SQLite
- completed tasks report status and result back to center

## No-Dev-Env Principle

The deployment target is still a packaged runtime. Client machines must not need Python, Rust, or Node installed to run the edge agent.

## Phase 8 Production Contract

Phase 8 keeps the same launch model and tightens the deployment guarantee:

- GUI mode stays for manual editing and local review
- Headless mode stays the background agent path
- Closing the UI must not stop:
  - register
  - heartbeat
  - task claim
  - task execution
  - result report

### Packaging Expectations

- ship as an installer or portable runtime bundle
- keep the last known good package available for rollback
- preserve:
  - local config
  - local task queue
  - local SQLite state

### Upgrade / Rollback Guidance

- upgrade should replace binaries and bundled resources only
- local config migration must be backward compatible whenever possible
- if a new package fails in real use, reinstall the previous package and keep the local data directory intact

### Startup Options

Operational deployment may use one of the following:

- user logon autostart
- scheduled task
- Windows service wrapper

The exact machine-level method is an operations decision and should not require source-code changes.

### Operational Visibility

The headless agent should make it obvious why it is idle:

- outside 19:00~09:00 window
- local CPU / memory / GPU / VRAM over threshold
- center unreachable
- task already claimed locally
- node disabled by center
