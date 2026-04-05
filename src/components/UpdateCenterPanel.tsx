import type { SharedUpdateInfo } from "../types";

type UpdateCenterPanelProps = {
  updateChecking: boolean;
  updateError: string;
  updateInfo: SharedUpdateInfo | null;
  hasPendingUpdate: boolean;
  onCheckUpdate: () => void;
};

export function UpdateCenterPanel({
  updateChecking,
  updateError,
  updateInfo,
  hasPendingUpdate,
  onCheckUpdate,
}: UpdateCenterPanelProps) {
  return (
    <section className="task-panel">
      <div className="panel-head">
        <h2>更新中心</h2>
        <button type="button" onClick={onCheckUpdate} disabled={updateChecking}>
          {updateChecking ? "检查中..." : "检查更新"}
        </button>
      </div>
      {updateError && <div className="muted">{updateError}</div>}
      {updateInfo ? (
        <div className="perf-summary">
          <span>当前版本: {updateInfo.currentVersion}</span>
          <span>目标版本: {updateInfo.targetVersion ?? "-"}</span>
          <span>状态: {hasPendingUpdate ? "有可更新版本" : "已是最新或已跳过"}</span>
          {updateInfo.notes && <span>说明: {updateInfo.notes}</span>}
        </div>
      ) : (
        <div className="muted">尚未检查更新</div>
      )}
    </section>
  );
}
