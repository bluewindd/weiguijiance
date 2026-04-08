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

## Phase 9C：真实边缘机投放准备（已完成）

日期：2026-04-08

### 现场条件

- 目标机器：`192.168.2.65` / `Desktop-mr72sjo`
- 中心地址：`http://192.168.2.19:8080`
- 当前策略：`edge_api.require_api_key = false`

### 已完成

- 已为目标机生成专用配置：
  - `reports/phase9/desktop-mr72sjo.edge_agent.json`
- 已将投放包复制到目标机共享目录：
  - `\\192.168.2.65\0-成品视频共享\VideoGuardPhase9`
- 投放内容：
  - `weiguijiance.exe`
  - `edge_agent.json`
  - `README_PHASE9.txt`

### 目标机启动顺序

```powershell
weiguijiance.exe --edge-agent-print-paths
weiguijiance.exe --edge-agent-self-check
weiguijiance.exe --edge-agent
```

### 当前剩余问题

- 本会话已能把包投放到目标机共享目录，但还**不能直接远程启动该 exe**。
- 因此“真实边缘机主动 register/heartbeat”还差最后一步现场执行。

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

## Phase 9D：真实夜间试运行准备（边缘侧）

日期：2026-04-08

### 已完成

- 目标机投放包已就位：
  - `\\192.168.2.65\0-成品视频共享\VideoGuardPhase9`
- 当前推荐先做一次人工启动，再决定是否上计划任务：
  1. 放置 `edge_agent.json` 到 `%LOCALAPPDATA%\violation-detector\edge_agent.json`
  2. 跑 `--edge-agent-self-check`
  3. 跑 `--edge-agent`

### 夜跑前验收点

1. 自检报告生成成功
2. 日志文件持续写入
3. 中心 `/api/edge/nodes` 能看到 `edge-desktop-mr72sjo`
4. 中心 `/api/edge/ops/snapshot` 能看到 heartbeat_recent=true

### 剩余 blocker

- 仍需目标机上的**最后一步执行权限**（人工点启动或允许计划任务/服务创建）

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
- ✅ 目标机投放包已复制到真实共享目录
- ⛔ 剩余唯一 blocker：**本会话无法直接在 `192.168.2.65` 上远程启动/注册自启动**
