import type { SharedUpdateInfo } from "../types";

type UpdateBannerProps = {
  updateInfo: SharedUpdateInfo | null;
  visible: boolean;
  onInstall: () => void;
  onSkipVersion: () => void;
  onLater: () => void;
};

export function UpdateBanner({ updateInfo, visible, onInstall, onSkipVersion, onLater }: UpdateBannerProps) {
  if (!visible || !updateInfo) return null;

  return (
    <div className="update-banner">
      <div>
        检测到新版本 {updateInfo.targetVersion}（当前 {updateInfo.currentVersion}）
        {updateInfo.notes ? ` · ${updateInfo.notes}` : ""}
      </div>
      <div className="update-actions">
        <button type="button" onClick={onInstall}>
          立即更新
        </button>
        <button type="button" onClick={onSkipVersion}>
          跳过该版本
        </button>
        <button type="button" onClick={onLater}>
          稍后提醒
        </button>
      </div>
    </div>
  );
}
