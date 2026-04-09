import type { Task, TaskStatus, Transcript, Violation } from "../types";

type TaskCenterPanelProps = {
  visibleTasks: Task[];
  totalTasks: number;
  selectedTaskIds: Set<string>;
  includeArchived: boolean;
  statusFilter: "all" | TaskStatus;
  severityFilter: "all" | "s2" | "s3" | "s5";
  keyword: string;
  expandedViolations: Record<string, boolean>;
  violationMap: Record<string, Violation[]>;
  loadingViolationTaskIds: Set<string>;
  expandedTranscripts: Record<string, boolean>;
  transcriptMap: Record<string, Transcript[]>;
  loadingTranscriptTaskIds: Set<string>;
  onSelectAllVisible: () => void;
  onClearSelected: () => void;
  onExportSelected: () => void;
  onRetrySelected: () => void;
  onArchiveSelected: () => void;
  onRefresh: () => void;
  onArchiveCompleted: () => void;
  onArchiveVisibleTerminal: () => void;
  onRestoreArchived: () => void;
  onStatusFilterChange: (status: "all" | TaskStatus) => void;
  onSeverityFilterChange: (severity: "all" | "s2" | "s3" | "s5") => void;
  onKeywordChange: (keyword: string) => void;
  onIncludeArchivedChange: (value: boolean) => void;
  onToggleSelectTask: (taskId: string) => void;
  onCancelTask: (taskId: string) => void;
  onRetryTask: (taskId: string) => void;
  onToggleTranscripts: (task: Task) => void;
  onToggleViolations: (task: Task) => void;
  onArchiveOneTask: (taskId: string) => void;
  statusLabel: (status: TaskStatus) => string;
  formatMsTime: (ms?: number) => string;
};

export function TaskCenterPanel({
  visibleTasks,
  totalTasks,
  selectedTaskIds,
  includeArchived,
  statusFilter,
  severityFilter,
  keyword,
  expandedViolations,
  violationMap,
  loadingViolationTaskIds,
  expandedTranscripts,
  transcriptMap,
  loadingTranscriptTaskIds,
  onSelectAllVisible,
  onClearSelected,
  onExportSelected,
  onRetrySelected,
  onArchiveSelected,
  onRefresh,
  onArchiveCompleted,
  onArchiveVisibleTerminal,
  onRestoreArchived,
  onStatusFilterChange,
  onSeverityFilterChange,
  onKeywordChange,
  onIncludeArchivedChange,
  onToggleSelectTask,
  onCancelTask,
  onRetryTask,
  onToggleTranscripts,
  onToggleViolations,
  onArchiveOneTask,
  statusLabel,
  formatMsTime,
}: TaskCenterPanelProps) {
  return (
    <section className="task-panel">
      <div className="panel-head">
        <h2>
          任务列表（{visibleTasks.length}/{totalTasks}）
        </h2>
        <div className="panel-actions">
          <button type="button" onClick={onSelectAllVisible} disabled={visibleTasks.length === 0}>
            全选当前页
          </button>
          <button type="button" onClick={onClearSelected} disabled={selectedTaskIds.size === 0}>
            清空选择
          </button>
          <button type="button" onClick={onExportSelected} disabled={selectedTaskIds.size === 0}>
            导出选中（{selectedTaskIds.size}）
          </button>
          <button type="button" onClick={onRetrySelected} disabled={selectedTaskIds.size === 0}>
            批量失败重试
          </button>
          <button type="button" onClick={onArchiveSelected} disabled={selectedTaskIds.size === 0}>
            归档选中
          </button>
          <button type="button" onClick={onRefresh}>
            刷新
          </button>
          <button type="button" onClick={onArchiveCompleted}>
            清理已完成
          </button>
          <button type="button" onClick={onArchiveVisibleTerminal}>
            清理当前筛选
          </button>
          {includeArchived && (
            <button type="button" onClick={onRestoreArchived}>
              恢复历史
            </button>
          )}
        </div>
      </div>

      <div className="task-filters">
        <select value={statusFilter} onChange={(e) => onStatusFilterChange(e.target.value as "all" | TaskStatus)}>
          <option value="all">全部状态</option>
          <option value="queued">队列中</option>
          <option value="running">进行中</option>
          <option value="succeeded">已完成</option>
          <option value="failed">失败</option>
          <option value="canceled">已取消</option>
        </select>
        <select
          value={severityFilter}
          onChange={(e) => onSeverityFilterChange(e.target.value as "all" | "s2" | "s3" | "s5")}
        >
          <option value="all">全部等级</option>
          <option value="s2">S2及以上</option>
          <option value="s3">S3及以上</option>
          <option value="s5">仅S5严重</option>
        </select>
        <input className="task-search" value={keyword} placeholder="按文件名搜索" onChange={(e) => onKeywordChange(e.target.value)} />
        <label className="archived-switch">
          <input type="checkbox" checked={includeArchived} onChange={(e) => onIncludeArchivedChange(e.target.checked)} />
          显示历史（已清理）
        </label>
      </div>

      <div className={`task-list ${visibleTasks.length > 10 ? "task-list-scroll" : ""}`}>
        {visibleTasks.map((task) => (
          <article key={task.id} className={`task-item ${selectedTaskIds.has(task.id) ? "task-item-selected" : ""}`}>
            {(() => {
              const isTranscribeOnly = (task.model ?? "").endsWith(":transcribe");
              return (
                <>
                  <div className="task-main">
                    <label className="task-select">
                      <input type="checkbox" checked={selectedTaskIds.has(task.id)} onChange={() => onToggleSelectTask(task.id)} />
                    </label>
                    <div className="task-name">{task.fileName || task.filePath || task.id}</div>
                    <span className={`badge badge-${task.status}`}>{statusLabel(task.status)}</span>
                    {task.archivedAt && <span className="badge badge-archived">历史</span>}
                    <span className="violation-count">违规词: {task.violationCnt ?? 0}</span>
                    {task.wordLibVer && <span className="muted">词库: {task.wordLibVer}</span>}
                    {(task.maxViolationSeverity ?? 0) > 0 && (
                      <span className={`sev-badge sev-${severityClass(task.maxViolationSeverity)}`}>
                        最高: {severityLabel(task.maxViolationSeverity)}
                      </span>
                    )}
                  </div>

                  {task.status === "running" ? (
                    <div className="progress-wrap">
                      <div className="progress-bar">
                        <div className="progress-fill" style={{ width: `${task.progress ?? 0}%` }} />
                      </div>
                      <span className="muted">
                        {task.phase ?? "处理中"} {task.progress ?? 0}%
                      </span>
                    </div>
                  ) : null}

                  <div className="task-actions">
                    {(task.status === "running" || task.status === "queued") && (
                      <button type="button" onClick={() => onCancelTask(task.id)}>
                        取消
                      </button>
                    )}

                    {(task.status === "failed" || task.status === "canceled") && (
                      <button type="button" onClick={() => onRetryTask(task.id)}>
                        失败重试
                      </button>
                    )}

                    {task.status === "succeeded" && (
                      <button type="button" onClick={() => onToggleTranscripts(task)}>
                        {expandedTranscripts[task.id] ? "收起转写" : "查看转写"}
                      </button>
                    )}

                    {task.status === "succeeded" && !isTranscribeOnly && (
                      <button type="button" disabled={task.violationCnt <= 0} onClick={() => onToggleViolations(task)}>
                        {expandedViolations[task.id] ? "收起" : "查看"}
                      </button>
                    )}

                    {(task.status === "failed" || task.status === "succeeded" || task.status === "canceled") && (
                      <button className="icon-btn" type="button" onClick={() => onArchiveOneTask(task.id)}>
                        ×
                      </button>
                    )}

                    {task.status === "failed" && task.errorCode && <span className="error-code">{task.errorCode}</span>}
                  </div>
                  {task.status === "failed" && task.errorMsg && <div className="task-error-msg muted">{task.errorMsg}</div>}

                  {expandedViolations[task.id] && (
                    <div className="violation-panel">
                      {loadingViolationTaskIds.has(task.id) ? (
                        <div className="muted">加载中...</div>
                      ) : (
                        <table className="violation-table">
                          <thead>
                            <tr>
                              <th>违规词</th>
                              <th>等级</th>
                              <th>分类</th>
                              <th>上下文</th>
                              <th>时间戳</th>
                            </tr>
                          </thead>
                          <tbody>
                            {(violationMap[task.id] ?? []).map((v) => (
                              <tr key={v.id}>
                                <td>
                                  <span className={`sev-word sev-${severityClass(v.severity)}`}>{v.word}</span>
                                </td>
                                <td>
                                  <span className={`sev-badge sev-${severityClass(v.severity)}`}>
                                    {severityLabel(v.severity)}
                                  </span>
                                </td>
                                <td>{v.category || "-"}</td>
                                <td>{v.context}</td>
                                <td>
                                  {formatMsTime(v.startMs)} - {formatMsTime(v.endMs)}
                                </td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      )}
                    </div>
                  )}

                  {expandedTranscripts[task.id] && (
                    <div className="violation-panel">
                      {loadingTranscriptTaskIds.has(task.id) ? (
                        <div className="muted">加载中...</div>
                      ) : (
                        <table className="violation-table">
                          <thead>
                            <tr>
                              <th>序号</th>
                              <th>开始(ms)</th>
                              <th>结束(ms)</th>
                              <th>文本</th>
                            </tr>
                          </thead>
                          <tbody>
                            {(transcriptMap[task.id] ?? []).map((t) => (
                              <tr key={t.id}>
                                <td>{t.segIndex}</td>
                                <td>{formatMsTime(t.startMs)}</td>
                                <td>{formatMsTime(t.endMs)}</td>
                                <td>{t.text}</td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      )}
                    </div>
                  )}
                </>
              );
            })()}
          </article>
        ))}
        {visibleTasks.length === 0 && <div className="muted">暂无任务</div>}
      </div>
    </section>
  );
}

function severityLabel(severity?: number) {
  if ((severity ?? 1) >= 5) return "S5 严重";
  if ((severity ?? 1) >= 3) return "S3 高危";
  if ((severity ?? 1) >= 2) return "S2 中等";
  return "S1 一般";
}

function severityClass(severity?: number) {
  if ((severity ?? 1) >= 5) return "s5";
  if ((severity ?? 1) >= 3) return "s3";
  if ((severity ?? 1) >= 2) return "s2";
  return "s1";
}
