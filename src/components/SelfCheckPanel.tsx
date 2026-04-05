import type { CheckItem } from "../types";

type SelfCheckPanelProps = {
  checkItems: CheckItem[];
  checksExpanded: boolean;
  onToggle: () => void;
};

export function SelfCheckPanel({ checkItems, checksExpanded, onToggle }: SelfCheckPanelProps) {
  return (
    <section className="selfcheck-wrap">
      <button className="selfcheck-toggle" type="button" onClick={onToggle}>
        自检详情 {checksExpanded ? "收起" : "展开"}
      </button>
      {checksExpanded && (
        <div className="selfcheck-panel">
          {checkItems.map((item) => (
            <div className="selfcheck-item" key={`${item.name}-${item.message}`}>
              <span className={`selfcheck-icon icon-${item.status}`}>
                {item.status === "ok" ? "✓" : item.status === "warn" ? "⚠" : "✗"}
              </span>
              <span className="selfcheck-name">{item.name}</span>
              <span className="muted">{item.message}</span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
