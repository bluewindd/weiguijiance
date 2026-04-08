# Phase 9 实施日志（边缘仓）

## Phase 9C：最小联调（本机预检）

日期：2026-04-08

### 已完成

- `cargo test edge_agent` 通过，覆盖边缘 agent 时间窗、模型策略、结果上报构建、Phase9 runtime 路径与自检报告。
- `tests/phase9_smoke_backend.ps1` 通过，确认核心协议字符串与入口参数存在。
- 新增 `--edge-agent-print-paths` 与 `--edge-agent-self-check` 便于现场联调定位配置/日志/状态文件路径。

### 执行命令

```powershell
cargo test edge_agent -- --nocapture
powershell -ExecutionPolicy Bypass -File tests\phase9_smoke_backend.ps1 -RepoRoot .
```

### 结果

- cargo test: 12 passed
- smoke script: passed

### Hard Blocker（进入真实 Phase 9C 前）

1. 需要真实剪辑机安装权限与自启动配置权限。
2. 需要真实中心地址与 API Key。

### 下一步

- 进入 Phase 9D 夜间试运行执行清单与观测指标固化。

## Phase 9D：夜间试运行（边缘侧执行前清单）

日期：2026-04-08

### 已完成

- 通过 `cargo test edge_agent` 验证夜间时间窗逻辑（19:00~09:00 跨日窗口）。
- 提供 `--edge-agent-self-check` 生成现场自检报告，便于夜间值守排障。

### 执行命令

```powershell
cargo test edge_agent -- --nocapture
weiguijiance.exe --edge-agent-self-check
weiguijiance.exe --edge-agent-print-paths
```

### 夜间实跑前检查

1. `edge_agent.json` 的 `schedule_window.enabled=true`。
2. `center_api_base` 指向中心局域网地址。
3. 自检报告存在：`%LOCALAPPDATA%\violation-detector\edge-agent-self-check.json`。
4. 日志文件存在：`%LOCALAPPDATA%\violation-detector\logs\edge-agent.log`。

### Hard Blocker（真实夜间实跑）

1. 需要真实剪辑机开机与任务计划/服务权限。
2. 需要真实中心 API Key 与局域网连通性。
