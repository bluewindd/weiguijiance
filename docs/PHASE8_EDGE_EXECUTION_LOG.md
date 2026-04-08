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

---

## Phase 9 试运行记录模板

> 用于真实中心机 + 真实边缘机的夜间试运行记录。

### 记录项

- 日期：
- 中心仓 tag：
- 边缘仓 tag：
- 节点 ID：
- 中心地址：
- 试运行窗口：
- 任务数：
- 成功数：
- 失败数：
- 失败原因：
- 是否触发回滚：
- 是否恢复到稳定版本：
- 备注：

### 现场结论

- register 是否成功：
- heartbeat 是否稳定：
- claim 是否可控：
- execute 是否完成：
- result 是否回传：
- 白天是否抑制重任务：
- 夜间是否自动运行：

### 回滚证据

- 旧包版本：
- 回滚时间：
- 恢复后的节点状态：
- 恢复后的任务状态：

