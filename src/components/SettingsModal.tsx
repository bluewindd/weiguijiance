import type { AppSettings } from "../types";

type SettingsModalProps = {
  open: boolean;
  pendingSettings: AppSettings;
  onClose: () => void;
  onSave: () => void;
  onCheckUpdate: () => void;
  onChange: (next: AppSettings) => void;
};

export function SettingsModal({ open, pendingSettings, onClose, onSave, onCheckUpdate, onChange }: SettingsModalProps) {
  if (!open) return null;

  return (
    <section className="settings-overlay" onClick={onClose}>
      <div className="settings-panel" onClick={(e) => e.stopPropagation()}>
        <div className="panel-head">
          <h2>设置中心</h2>
          <button type="button" onClick={onClose}>
            关闭
          </button>
        </div>
        <div className="settings-grid">
          <label>
            默认模型
            <select
              value={pendingSettings.defaultModel}
              onChange={(e) =>
                onChange({
                  ...pendingSettings,
                  defaultModel: e.target.value as "small" | "large-v3-turbo",
                })
              }
            >
              <option value="small">small（推荐）</option>
              <option value="large-v3-turbo">large-v3-turbo</option>
            </select>
          </label>

          <label>
            默认模式
            <select
              value={pendingSettings.defaultMode}
              onChange={(e) =>
                onChange({
                  ...pendingSettings,
                  defaultMode: e.target.value as "detect" | "transcribe",
                })
              }
            >
              <option value="detect">违规检测</option>
              <option value="transcribe">仅转写</option>
            </select>
          </label>

          <label>
            ASR引擎
            <select
              value={pendingSettings.asrEngine ?? "whisper-cli"}
              onChange={(e) =>
                onChange({
                  ...pendingSettings,
                  asrEngine: e.target.value as "whisper-cli" | "faster-whisper",
                })
              }
            >
              <option value="whisper-cli">whisper-cli（内置，稳定）</option>
              <option value="faster-whisper">faster-whisper（实验提速）</option>
            </select>
          </label>

          <label>
            吞吐预设
            <select
              value={pendingSettings.throughputPreset ?? "balanced"}
              onChange={(e) =>
                onChange({
                  ...pendingSettings,
                  throughputPreset: e.target.value as "stable" | "balanced" | "turbo",
                })
              }
            >
              <option value="stable">稳定（低并发）</option>
              <option value="balanced">均衡（推荐）</option>
              <option value="turbo">极速（高并发）</option>
            </select>
          </label>

          <label className="settings-check">
            <input
              type="checkbox"
              checked={pendingSettings.autoCheckUpdate}
              onChange={(e) =>
                onChange({
                  ...pendingSettings,
                  autoCheckUpdate: e.target.checked,
                })
              }
            />
            启动时自动检查更新
          </label>

          <label>
            跳过版本
            <input
              className="task-search"
              value={pendingSettings.skippedUpdateVersion ?? ""}
              placeholder="例如 1.0.20；留空表示不跳过"
              onChange={(e) =>
                onChange({
                  ...pendingSettings,
                  skippedUpdateVersion: e.target.value.trim() || null,
                })
              }
            />
          </label>
        </div>
        <div className="panel-actions">
          <button type="button" onClick={onCheckUpdate}>
            手动检查更新
          </button>
          <button type="button" onClick={onSave}>
            保存设置
          </button>
        </div>
      </div>
    </section>
  );
}
