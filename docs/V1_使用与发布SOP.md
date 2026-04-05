# V1 使用与发布 SOP

> 版本基准：2026-04-05（Asia/Shanghai）

## 1. 文档目标

- 让一线使用者可以独立完成安装、检测、导出
- 让发布人员可以按统一流程完成预检、打包、验收
- 让接手开发人员可以快速定位常见问题

---

## 2. 安装与首次启动

1. 获取安装包并完成安装  
2. 启动应用后先看自检结果（WebView2 / whisper / 词库 / SQLite）  
3. 先执行一轮最小可用验证：
   - 选择一个短音视频
   - 使用 `small（推荐）` 模型
   - 跑一次“仅转写”
   - 跑一次“违规检测”
   - 导出 Excel

---

## 3. 日常使用流程

1. 选择文件（支持拖拽）
2. 选择模型（默认 `small`）
3. 选择模式（违规检测 / 仅转写）
4. 提交任务并观察任务状态
5. 查看违规明细/转写内容
6. 导出 Excel

任务列表支持：
- 状态筛选
- 文件名搜索
- 归档清理（不删除历史）
- 查看已归档历史并恢复

---

## 4. 模型策略（V1）

模型加载优先级：
1. `%LOCALAPPDATA%\violation-detector\models\...`
2. `\\Lanfeng\拍摄素材\常用软件\models\...`
3. 安装包 `resources/models/...`（若发布时选择内置）

发布时支持两种策略：
- **内置模型**：安装后开箱即用，包体更大
- **不内置模型（推荐）**：包体更小，依赖本地/共享模型

GitHub Actions 手动触发时：
- `bundle_model=false`：不内置模型（默认）
- `bundle_model=true`：内置 `ggml-small.bin`

---

## 5. 排错顺序（统一口径）

1. `npm run check:resources`
2. `npm run smoke:backend`
3. `npm run build`
4. 再看日志与错误码（FFMPEG_* / WHISPER_* / MODEL_NOT_FOUND）

安装目录复检：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/verify-resources.ps1 -ResourceRoot "D:\Program Files (x86)\违规词检测\resources"
powershell -ExecutionPolicy Bypass -File scripts/smoke-backend.ps1 -ResourceRoot "D:\Program Files (x86)\违规词检测\resources"
```

---

## 6. 发布 SOP

### 6.1 发布前

```powershell
npm run check:resources
npm run smoke:backend
npm run build
```

### 6.2 云端打包（唯一正式产出）

```powershell
gh workflow run "Build Installer" --ref master
gh run watch <run_id> --exit-status
```

> 若需内置模型，在 Actions 页面手动触发并设置 `bundle_model=true`。

### 6.3 安装包验收

- 安装后自检通过
- 能跑“仅转写”与“违规检测”
- Excel 导出字段与样式符合要求
- 任务列表筛选/清理可用

---

## 7. 性能基线（P0）

系统会记录最近任务的阶段耗时（队列等待、探测后端、ASR、匹配、落库、总耗时），
用于 V2 性能优化前后对比。

---

## 8. V2 优化开关（灰度/回退）

为满足“可灰度、可回退”，V2 优化全部保留环境变量开关：

- `VD_ENABLE_SEGMENT_ASR`：是否开启长视频分段转写（默认 `true`）
- `VD_SEGMENT_TRIGGER_MS`：触发分段阈值（默认 15 分钟）
- `VD_SEGMENT_CHUNK_MS`：分段时长（默认 8 分钟）
- `VD_SEGMENT_OVERLAP_MS`：分段重叠（默认 0）
- `VD_ENABLE_THROUGHPUT_OPT`：是否启用吞吐优化默认参数（默认 `true`）
- `VD_WHISPER_CONCURRENCY`：Whisper 并发
- `VD_FFMPEG_CONCURRENCY`：音频提取并发
- `VD_MAX_INFLIGHT_TASKS`：队列最大并行在途任务
- `VD_MATCH_ENGINE`：匹配引擎（`aho` / `naive`，默认 `aho`）

回退示例（快速恢复旧行为）：

```powershell
$env:VD_ENABLE_SEGMENT_ASR="false"
$env:VD_MATCH_ENGINE="naive"
$env:VD_WHISPER_CONCURRENCY="1"
```
