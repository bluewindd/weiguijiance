# Phase 8 执行日志（边缘仓）

> 仓库：`D:\xiangmu\weiguijiance`  
> 分支：`feature/phase7-edge-agent-control`

---

## Phase 8A：真实联调最小闭环

### 联调方式（沿用现有 Rust/Tauri 客户端）

- UI 模式：`weiguijiance.exe`
- Headless Agent 模式：`weiguijiance.exe --edge-agent`

### 最小闭环检查点

1. Agent 启动并向中心 `/api/edge/register` 注册
2. 周期心跳 `/api/edge/heartbeat`
3. 中心下发任务后自动 claim
4. 本地执行并写入本地任务库
5. 调用 `/api/edge/tasks/{id}/result` 回传
6. 中心可通过 `/api/edge/task-results` 查询

### 说明

- 本阶段不重做客户端，继续升级现有 Rust/Tauri 代码。
- UI 不打开时，`--edge-agent` 后台链路可独立运行。

