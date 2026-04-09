import type { LocalFile, SubmitMode } from "../types";

type WorkspaceUploadPanelProps = {
  dragOver: boolean;
  model: "small" | "large-v3-turbo";
  asrEngine?: "whisper-cli" | "faster-whisper";
  taskMode: "detect" | "transcribe";
  submitMode: SubmitMode;
  submitting: boolean;
  files: LocalFile[];
  onDragOverChange: (value: boolean) => void;
  onDropHint: () => void;
  onPickFiles: () => void;
  onStart: () => void;
  onSubmitModeChange: (value: SubmitMode) => void;
  pathBatchInput: string;
  pathScanRecursive: boolean;
  scanningPaths: boolean;
  scanWarnings: string[];
  onPathBatchInputChange: (value: string) => void;
  onPathScanRecursiveChange: (value: boolean) => void;
  onScanPathBatch: () => void;
  onOpenSettings: () => void;
  formatSize: (bytes: number) => string;
};

export function WorkspaceUploadPanel({
  dragOver,
  model,
  asrEngine,
  taskMode,
  submitMode,
  submitting,
  files,
  onDragOverChange,
  onDropHint,
  onPickFiles,
  onStart,
  onSubmitModeChange,
  pathBatchInput,
  pathScanRecursive,
  scanningPaths,
  scanWarnings,
  onPathBatchInputChange,
  onPathScanRecursiveChange,
  onScanPathBatch,
  onOpenSettings,
  formatSize,
}: WorkspaceUploadPanelProps) {
  return (
    <section
      className={`upload-zone ${dragOver ? "drag-over" : ""}`}
      onDragOver={(e) => {
        e.preventDefault();
        onDragOverChange(true);
      }}
      onDragLeave={() => onDragOverChange(false)}
      onDrop={(e) => {
        e.preventDefault();
        onDragOverChange(false);
        onDropHint();
      }}
    >
      <p>拖拽文件到此，或点击选择文件</p>
      <p className="muted">支持: mp4 / mov / avi / mkv / mp3 / wav</p>
      <div className="upload-actions">
        <button type="button" onClick={onPickFiles}>
          选择文件
        </button>
        <span className="muted">
          当前模型：{model} ｜ ASR引擎：{asrEngine ?? "whisper-cli"} ｜ 当前模式：
          {taskMode === "detect" ? "违规检测" : "仅转写"}
        </span>
        <select value={submitMode} onChange={(e) => onSubmitModeChange(e.target.value as SubmitMode)}>
          <option value="smart_detect">智能检测</option>
          <option value="force_recheck">强制重检</option>
          <option value="failed_retry">失败重试</option>
        </select>
        <button type="button" onClick={onOpenSettings}>
          去设置修改
        </button>
        <button type="button" onClick={onStart} disabled={submitting || files.length === 0}>
          {submitting ? "提交中..." : taskMode === "transcribe" ? "开始转写" : "开始检测"}
        </button>
      </div>
      {model === "large-v3-turbo" && (
        <p className="muted">该模型体积较大，若报 MODEL_NOT_FOUND，请按错误信息中的下载链接下载并放到指定目录。</p>
      )}
      <ul className="selected-files">
        {files.map((f) => (
          <li key={f.id}>
            <span>{f.name}</span>
            <span className="muted">{formatSize(f.size)}</span>
          </li>
        ))}
      </ul>

      <div className="path-batch-panel">
        <p className="muted">批量路径导入（每行一个文件或目录，支持局域网路径）</p>
        <textarea
          className="path-batch-input"
          rows={5}
          value={pathBatchInput}
          placeholder={"示例：\n\\\\Lanfeng\\拍摄素材\\2026\\广告组\nD:\\素材\\待审核\nD:\\clips\\a.mp4"}
          onChange={(e) => onPathBatchInputChange(e.target.value)}
        />
        <div className="panel-actions">
          <label className="archived-switch">
            <input
              type="checkbox"
              checked={pathScanRecursive}
              onChange={(e) => onPathScanRecursiveChange(e.target.checked)}
            />
            递归扫描子目录
          </label>
          <button type="button" onClick={onScanPathBatch} disabled={scanningPaths}>
            {scanningPaths ? "扫描中..." : "扫描路径并导入"}
          </button>
        </div>
        {scanWarnings.length > 0 && (
          <details className="scan-warning-box">
            <summary>扫描警告（{scanWarnings.length}）</summary>
            <ul>
              {scanWarnings.map((warning, idx) => (
                <li key={`${warning}-${idx}`}>{warning}</li>
              ))}
            </ul>
          </details>
        )}
      </div>
    </section>
  );
}
