# 违规词检测（Tauri + React + Rust）

离线本地音视频违规词检测工具，支持两种模式：

- **违规检测**：转写 + 违规词匹配
- **仅转写**：只输出转写文本

## 技术栈

- 前端：React 19 + TypeScript + Vite
- 桌面：Tauri v2
- 后端：Rust + tokio + SQLite
- 外部资源：`ffmpeg.exe`、`whisper-cli.exe`

## 快速开始（开发机）

```powershell
npm install
npm run check:resources
npm run smoke:backend
npm run build
```

## faster-whisper（内置 Python Runtime）可选加速

项目已支持双引擎（设置中心可切换）：
- `whisper-cli`（默认稳定）
- `faster-whisper`（实验提速）
- 吞吐预设：`稳定` / `均衡` / `极速`

如需给**无开发环境**的剪辑机启用 `faster-whisper`，先在打包机执行：

```powershell
npm run setup:faster-runtime
```

该脚本会准备 `src-tauri/resources/python_runtime`（便携 Python + faster-whisper），安装包会自动携带该目录。

## 发布原则

1. 本机只做预检，不作为最终安装包依据  
2. 正式安装包只走 GitHub Actions `Build Installer`  
3. 云端打包支持“**可选内置 small 模型**”（`workflow_dispatch` 的 `bundle_model`）

## 关键文档

- `docs/下一阶段开发交接总文档_2026-04-05.md`
- `docs/项目交接与排障纪要_2026-04-04.md`
- `docs/本机验证流程.md`
- `docs/部署说明.md`
- `docs/V1_使用与发布SOP.md`

## V2 性能能力（已内置，可灰度）

- 长视频分段转写（带开关，可回退）
- 队列吞吐优化（并发与在途上限可配置）
- 违规词匹配引擎升级（Aho-Corasick，支持回退 naive）
