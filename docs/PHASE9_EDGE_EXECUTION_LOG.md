# Phase 9 实施日志（边缘仓）

## Phase 9B：边缘节点部署准备（无开发环境运行）

日期：2026-04-08

### 已完成

- headless agent 入口确认：`weiguijiance.exe --edge-agent`
- 新增实机排障入口：
  - `--edge-agent-print-paths`（输出配置/状态/日志/报告路径到日志）
  - `--edge-agent-self-check`（生成本机自检报告 JSON）
- headless 运行日志落地：
  - `%LOCALAPPDATA%\violation-detector\logs\edge-agent.log`
- 自检报告落地：
  - `%LOCALAPPDATA%\violation-detector\edge-agent-self-check.json`

### 执行命令

```powershell
cargo +1.90.0 run --manifest-path src-tauri\Cargo.toml -- --edge-agent-print-paths
cargo +1.90.0 run --manifest-path src-tauri\Cargo.toml -- --edge-agent-self-check
```

### 结果

- 命令均可执行，路径与自检报告可在 `%LOCALAPPDATA%\violation-detector` 观察到。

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

## Phase 9E：边缘侧参数建议（V1）

日期：2026-04-08

### 建议定版

1. 默认运行模式
   - 背景模式：`--edge-agent`
   - UI 与后台并行互不阻塞
2. 默认节奏
   - `heartbeat_interval_sec=30`
   - 工作时间窗：`19:00 ~ 次日 09:00`
3. 资源门控
   - CPU/内存/GPU/显存按中心门限协同阻塞 claim
   - 发现 `outside_schedule_window` / `*_threshold` 统一写入日志
4. 模型策略
   - `preferred_model=auto`
   - 按显存与 GPU 型号自动降级，保障可运行优先

### 验收结论（截至 2026-04-08）

- ✅ 边缘实机运行前置能力（路径可见、自检可见、日志可见）完成
- ✅ 本地测试与 smoke 通过
- ⛔ 真实剪辑机安装/自启动/夜间试跑仍需现场权限（hard blocker）
