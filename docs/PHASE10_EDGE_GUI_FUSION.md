# Phase 10 边缘 GUI / Agent 融合记录

日期：2026-04-09

## 已完成

- 词库优先级调整为：
  1. 中心在线词库 `/api/edge/wordlist`
  2. 本地缓存
  3. 共享词库文件
  4. bundled 默认词库
- GUI 新增词库刷新入口。
- `submit_tasks` 新增提交语义：
  - `smart_detect`
  - `force_recheck`
  - `failed_retry`
- 本地任务复用规则升级为：
  - 文件路径
  - 文件大小
  - 文件修改时间
  - `policy_signature`
- GUI 手动检测成功后，`manual-*` 任务会自动调用中心：
  - `POST /api/edge/results/batch`
- Agent 结果回中心 payload 已补：
  - `trigger_source`
  - `execution_mode`
  - `detection_scope`
  - `policy_signature`

## 验证

```powershell
npm --prefix D:\xiangmu\weiguijiance run build
cargo check --manifest-path D:\xiangmu\weiguijiance\src-tauri\Cargo.toml
cargo test --manifest-path D:\xiangmu\weiguijiance\src-tauri\Cargo.toml --lib queries::tests:: -- --test-threads=1
cargo test --manifest-path D:\xiangmu\weiguijiance\src-tauri\Cargo.toml --lib edge_agent::tests::build_result_payload_uses_local_outputs_and_identity_fields -- --test-threads=1
```

## 下一步

- 继续补 GUI 上的中心词库状态展示
- 继续补“手动检测结果回中心”的现场联调说明
- 与中心端结果中心联动验收
