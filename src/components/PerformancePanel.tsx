type PerfSummary = {
  avgTotal: number;
  avgAsr: number;
  avgRtf: string;
  latestBackend: string;
  latestBackendSource: string;
} | null;

type PerformancePanelProps = {
  perfSummary: PerfSummary;
  onRefresh: () => void;
};

export function PerformancePanel({ perfSummary, onRefresh }: PerformancePanelProps) {
  return (
    <section className="task-panel">
      <div className="panel-head">
        <h2>性能看板（最近20条）</h2>
        <button type="button" onClick={onRefresh}>
          刷新
        </button>
      </div>
      {perfSummary ? (
        <div className="perf-summary">
          <span>平均总耗时: {(perfSummary.avgTotal / 1000).toFixed(1)}s</span>
          <span>平均ASR耗时: {(perfSummary.avgAsr / 1000).toFixed(1)}s</span>
          <span>平均RTF(ASR/音频): {perfSummary.avgRtf}</span>
          <span>
            最近任务后端: {perfSummary.latestBackend}（{perfSummary.latestBackendSource}）
          </span>
        </div>
      ) : (
        <div className="muted">暂无性能样本</div>
      )}
    </section>
  );
}
