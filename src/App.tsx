import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { DragDropEvent } from "@tauri-apps/api/webview";
import type { CheckItem, Task, TaskStatus } from "./types";
import "./App.css";

type LocalFile = {
  id: string;
  name: string;
  size: number;
  path: string;
};

type Violation = {
  id: number;
  taskId: string;
  word: string;
  category?: string;
  context: string;
  startMs?: number;
  endMs?: number;
};

type Transcript = {
  id: number;
  taskId: string;
  segIndex: number;
  startMs: number;
  endMs: number;
  text: string;
};

type TaskStatusEvent = {
  taskId: string;
  status: TaskStatus;
  phase?: string;
  errorCode?: string;
  errorMsg?: string;
};

type TaskProgressEvent = {
  taskId: string;
  progress: number;
  phase: string;
};

type PickedFileInfo = {
  path: string;
  name: string;
  size: number;
};

const ACCEPTED_EXTS = new Set(["mp4", "mov", "avi", "mkv", "mp3", "wav"]);

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

function statusLabel(status: TaskStatus): string {
  switch (status) {
    case "queued":
      return "队列中";
    case "running":
      return "进行中";
    case "succeeded":
      return "已完成";
    case "failed":
      return "失败";
    case "canceled":
      return "已取消";
    default:
      return status;
  }
}

function mergeTask(base: Task | undefined, patch: Partial<Task>): Task {
  const b = base ?? {
    id: patch.id ?? "",
    fileName: patch.fileName ?? "",
    filePath: patch.filePath ?? "",
    status: (patch.status ?? "queued") as TaskStatus,
    violationCnt: patch.violationCnt ?? 0,
    retryCount: patch.retryCount ?? 0,
    createdAt: patch.createdAt ?? new Date().toISOString(),
  };
  return { ...b, ...patch };
}

export default function App() {
  const [files, setFiles] = useState<LocalFile[]>([]);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [model, setModel] = useState<"small" | "large-v3-turbo">("small");
  const [taskMode, setTaskMode] = useState<"detect" | "transcribe">("detect");
  const [dragOver, setDragOver] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [errorMessage, setErrorMessage] = useState("");
  const [errorVisible, setErrorVisible] = useState(false);
  const [infoMessage, setInfoMessage] = useState("");
  const [infoVisible, setInfoVisible] = useState(false);
  const [backendText, setBackendText] = useState("检测中...");
  const [backendStatus, setBackendStatus] = useState<"ok" | "warn" | "fail">("warn");
  const [checkItems, setCheckItems] = useState<CheckItem[]>([]);
  const [checksExpanded, setChecksExpanded] = useState(false);
  const [hiddenTaskIds, setHiddenTaskIds] = useState<Set<string>>(new Set());
  const [expandedViolations, setExpandedViolations] = useState<Record<string, boolean>>({});
  const [violationMap, setViolationMap] = useState<Record<string, Violation[]>>({});
  const [loadingViolationTaskIds, setLoadingViolationTaskIds] = useState<Set<string>>(new Set());
  const [expandedTranscripts, setExpandedTranscripts] = useState<Record<string, boolean>>({});
  const [transcriptMap, setTranscriptMap] = useState<Record<string, Transcript[]>>({});
  const [loadingTranscriptTaskIds, setLoadingTranscriptTaskIds] = useState<Set<string>>(new Set());

  const errorTimerRef = useRef<number | null>(null);
  const infoTimerRef = useRef<number | null>(null);

  const showError = (msg: string) => {
    if (errorTimerRef.current) window.clearTimeout(errorTimerRef.current);
    setErrorMessage(msg);
    setErrorVisible(true);
    errorTimerRef.current = window.setTimeout(() => {
      setErrorVisible(false);
      window.setTimeout(() => setErrorMessage(""), 220);
    }, 3000);
  };

  const showInfo = (msg: string) => {
    if (infoTimerRef.current) window.clearTimeout(infoTimerRef.current);
    setInfoMessage(msg);
    setInfoVisible(true);
    infoTimerRef.current = window.setTimeout(() => {
      setInfoVisible(false);
      window.setTimeout(() => setInfoMessage(""), 220);
    }, 3000);
  };

  const closeError = () => {
    if (errorTimerRef.current) window.clearTimeout(errorTimerRef.current);
    setErrorVisible(false);
    window.setTimeout(() => setErrorMessage(""), 220);
  };

  const closeInfo = () => {
    if (infoTimerRef.current) window.clearTimeout(infoTimerRef.current);
    setInfoVisible(false);
    window.setTimeout(() => setInfoMessage(""), 220);
  };

  const addFileInfos = (incoming: PickedFileInfo[]) => {
    setFiles((prev) => {
      const seen = new Set(prev.map((p) => `${p.path}:${p.size}`));
      const next = [...prev];
      for (const info of incoming) {
        const ext = info.name.split(".").pop()?.toLowerCase() ?? "";
        if (!ACCEPTED_EXTS.has(ext)) continue;
        const key = `${info.path}:${info.size}`;
        if (!seen.has(key)) {
          seen.add(key);
          next.push({
            id: `${info.path}-${info.size}-${Date.now()}-${Math.random()}`,
            name: info.name,
            size: info.size,
            path: info.path,
          });
        }
      }
      return next;
    });
  };

  const refreshTasks = async () => {
    try {
      const rows = await invoke<Task[]>("get_tasks", { limit: 200, offset: 0 });
      setTasks((prev) => {
        const map = new Map(prev.map((t) => [t.id, t]));
        for (const r of rows) {
          const base = map.get(r.id);
          map.set(
            r.id,
            mergeTask(base, {
              ...r,
              progress: r.status === "running" ? base?.progress ?? 0 : undefined,
              phase: r.status === "running" ? r.phase ?? base?.phase : r.phase,
            }),
          );
        }
        return Array.from(map.values()).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
      });
    } catch (e) {
      showError(String(e));
    }
  };

  useEffect(() => {
    let disposed = false;
    let unlistenStatus: UnlistenFn | undefined;
    let unlistenProgress: UnlistenFn | undefined;
    let unlistenDragDrop: UnlistenFn | undefined;
    let timer: number | undefined;

    (async () => {
      try {
        const checks = await invoke<CheckItem[]>("run_system_check");
        if (disposed) return;
        setCheckItems(checks);
        const failCount = checks.filter((c) => c.status === "fail").length;
        if (failCount > 0) {
          setChecksExpanded(true);
          showError(`有 ${failCount} 项自检失败，请检查运行环境`);
        }
        const backend = checks.find((c) => c.name === "Backend");
        if (backend) {
          setBackendText(`后端: ${backend.message}`);
          setBackendStatus(backend.status);
        } else {
          setBackendText("后端: 未知");
          setBackendStatus("warn");
        }
      } catch (e) {
        if (!disposed) {
          setBackendText("后端: 自检失败");
          setBackendStatus("fail");
          showError(String(e));
        }
      }

      await refreshTasks();

      unlistenStatus = await listen<TaskStatusEvent>("task_status", (event) => {
        const p = event.payload;
        setTasks((prev) => {
          const map = new Map(prev.map((t) => [t.id, t]));
          const old = map.get(p.taskId);
          map.set(
            p.taskId,
            mergeTask(old, {
              id: p.taskId,
              status: p.status,
              phase: p.phase,
              errorCode: p.errorCode,
              errorMsg: p.errorMsg,
              progress: p.status === "running" ? old?.progress ?? 0 : undefined,
            }),
          );
          return Array.from(map.values()).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
        });
      });

      unlistenProgress = await listen<TaskProgressEvent>("task_progress", (event) => {
        const p = event.payload;
        setTasks((prev) =>
          prev.map((t) =>
            t.id === p.taskId
              ? {
                  ...t,
                  progress: p.progress,
                  phase: p.phase,
                  status: t.status === "queued" ? "running" : t.status,
                }
              : t,
          ),
        );
      });

      unlistenDragDrop = await getCurrentWindow().onDragDropEvent(async (event) => {
        const payload: DragDropEvent = event.payload;
        if (payload.type === "drop") {
          setDragOver(false);
          try {
            const infos = await invoke<PickedFileInfo[]>("inspect_media_paths", {
              paths: payload.paths ?? [],
            });
            if (infos.length > 0) addFileInfos(infos);
          } catch (e) {
            showError(String(e));
          }
        } else if (payload.type === "over") {
          setDragOver(true);
        } else if (payload.type === "leave") {
          setDragOver(false);
        }
      });

      timer = window.setInterval(() => void refreshTasks(), 5000);
    })();

    return () => {
      disposed = true;
      if (timer) window.clearInterval(timer);
      if (unlistenStatus) unlistenStatus();
      if (unlistenProgress) unlistenProgress();
      if (unlistenDragDrop) unlistenDragDrop();
      if (errorTimerRef.current) window.clearTimeout(errorTimerRef.current);
      if (infoTimerRef.current) window.clearTimeout(infoTimerRef.current);
    };
  }, []);

  const visibleTasks = useMemo(
    () => tasks.filter((t) => !hiddenTaskIds.has(t.id)),
    [tasks, hiddenTaskIds],
  );

  const counts = useMemo(
    () => ({
      queued: visibleTasks.filter((t) => t.status === "queued").length,
      done: visibleTasks.filter((t) => t.status === "succeeded").length,
    }),
    [visibleTasks],
  );

  const handleStartDetect = async () => {
    setErrorMessage("");
    setInfoMessage("");
    const paths = files.map((f) => f.path);
    if (paths.length === 0) {
      showError("当前环境未提供文件绝对路径，无法提交检测任务。");
      return;
    }
    setSubmitting(true);
    try {
      await invoke<string[]>("submit_tasks", { filePaths: paths, model, mode: taskMode });
      setFiles([]);
      showInfo("任务提交成功");
      await refreshTasks();
    } catch (e) {
      showError(String(e));
    } finally {
      setSubmitting(false);
    }
  };

  const handlePickFiles = async () => {
    try {
      const infos = await invoke<PickedFileInfo[]>("pick_media_files");
      if (infos.length > 0) addFileInfos(infos);
    } catch (e) {
      showError(String(e));
    }
  };

  const handleCancel = async (taskId: string) => {
    try {
      await invoke("cancel_task", { taskId });
    } catch (e) {
      showError(String(e));
    }
  };

  const handleRetry = async (taskId: string) => {
    try {
      await invoke("retry_task", { taskId });
      await refreshTasks();
    } catch (e) {
      showError(String(e));
    }
  };

  const handleExport = async () => {
    try {
      const outputDir = await invoke<string | null>("pick_export_dir");
      if (!outputDir) return;
      const output = await invoke<string>("export_excel", { taskIds: [], outputDir });
      showInfo(`导出完成: ${output}`);
    } catch (e) {
      showError(String(e));
    }
  };

  const toggleViolations = async (task: Task) => {
    if (task.violationCnt <= 0) return;
    const open = !expandedViolations[task.id];
    setExpandedViolations((prev) => ({ ...prev, [task.id]: open }));
    if (!open || violationMap[task.id]) return;
    try {
      setLoadingViolationTaskIds((prev) => new Set(prev).add(task.id));
      const list = await invoke<Violation[]>("get_violations", { taskId: task.id });
      setViolationMap((prev) => ({ ...prev, [task.id]: list }));
    } catch (e) {
      showError(String(e));
    } finally {
      setLoadingViolationTaskIds((prev) => {
        const next = new Set(prev);
        next.delete(task.id);
        return next;
      });
    }
  };

  const toggleTranscripts = async (task: Task) => {
    const open = !expandedTranscripts[task.id];
    setExpandedTranscripts((prev) => ({ ...prev, [task.id]: open }));
    if (!open || transcriptMap[task.id]) return;
    try {
      setLoadingTranscriptTaskIds((prev) => new Set(prev).add(task.id));
      const list = await invoke<Transcript[]>("get_transcripts", { taskId: task.id });
      setTranscriptMap((prev) => ({ ...prev, [task.id]: list }));
    } catch (e) {
      showError(String(e));
    } finally {
      setLoadingTranscriptTaskIds((prev) => {
        const next = new Set(prev);
        next.delete(task.id);
        return next;
      });
    }
  };

  const removeLocalTask = (taskId: string) => {
    setHiddenTaskIds((prev) => {
      const next = new Set(prev);
      next.add(taskId);
      return next;
    });
  };

  const failCount = checkItems.filter((c) => c.status === "fail").length;

  return (
    <main className="app">
      <header className="topbar">
        <div className="title-wrap">
          <h1>违规词检测</h1>
          <span className={`backend backend-${backendStatus}`}>{backendText}</span>
        </div>
        <button className="ghost-btn" type="button">
          设置
        </button>
      </header>

      {failCount > 0 && <div className="selfcheck-alert">有 {failCount} 项自检失败，请检查运行环境</div>}

      <section className="selfcheck-wrap">
        <button className="selfcheck-toggle" type="button" onClick={() => setChecksExpanded((v) => !v)}>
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

      <section
        className={`upload-zone ${dragOver ? "drag-over" : ""}`}
        onDragOver={(e) => {
          e.preventDefault();
          setDragOver(true);
        }}
        onDragLeave={() => setDragOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDragOver(false);
          showInfo("请直接把文件拖到窗口内，或使用“选择文件”按钮");
        }}
      >
        <p>拖拽文件到此，或点击选择文件</p>
        <p className="muted">支持: mp4 / mov / avi / mkv / mp3 / wav</p>
        <div className="upload-actions">
          <button type="button" onClick={() => void handlePickFiles()}>
            选择文件
          </button>
          <select value={model} onChange={(e) => setModel(e.target.value as "small" | "large-v3-turbo")}>
            <option value="small">small</option>
            <option value="large-v3-turbo">large-v3-turbo</option>
          </select>
          <select value={taskMode} onChange={(e) => setTaskMode(e.target.value as "detect" | "transcribe")}>
            <option value="detect">违规检测</option>
            <option value="transcribe">仅转写</option>
          </select>
          <button type="button" onClick={handleStartDetect} disabled={submitting || files.length === 0}>
            {submitting ? "提交中..." : taskMode === "transcribe" ? "开始转写" : "开始检测"}
          </button>
        </div>
        {model === "large-v3-turbo" && (
          <p className="muted">
            该模型体积较大，若报 MODEL_NOT_FOUND，请按错误信息中的下载链接下载并放到指定目录。
          </p>
        )}
        <ul className="selected-files">
          {files.map((f) => (
            <li key={f.id}>
              <span>{f.name}</span>
              <span className="muted">{formatSize(f.size)}</span>
            </li>
          ))}
        </ul>
      </section>

      <section className="task-panel">
        <div className="panel-head">
          <h2>任务列表</h2>
          <button
            type="button"
            onClick={() => {
              setHiddenTaskIds(new Set());
              void refreshTasks();
            }}
          >
            刷新
          </button>
        </div>

        <div className={`task-list ${visibleTasks.length > 10 ? "task-list-scroll" : ""}`}>
          {visibleTasks.map((task) => (
            <article key={task.id} className="task-item">
              {(() => {
                const isTranscribeOnly = (task.model ?? "").endsWith(":transcribe");
                return (
                  <>
              <div className="task-main">
                <div className="task-name">{task.fileName || task.filePath || task.id}</div>
                <span className={`badge badge-${task.status}`}>{statusLabel(task.status)}</span>
                <span className="violation-count">违规词: {task.violationCnt ?? 0}</span>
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
                  <button type="button" onClick={() => handleCancel(task.id)}>
                    取消
                  </button>
                )}

                {(task.status === "failed" || task.status === "canceled") && (
                  <button type="button" onClick={() => handleRetry(task.id)}>
                    重试
                  </button>
                )}

                {task.status === "succeeded" && (
                  <button type="button" onClick={() => void toggleTranscripts(task)}>
                    {expandedTranscripts[task.id] ? "收起转写" : "查看转写"}
                  </button>
                )}

                {task.status === "succeeded" && !isTranscribeOnly && (
                  <button
                    type="button"
                    disabled={task.violationCnt <= 0}
                    onClick={() => void toggleViolations(task)}
                  >
                    {expandedViolations[task.id] ? "收起" : "查看"}
                  </button>
                )}

                {(task.status === "failed" || task.status === "succeeded" || task.status === "canceled") && (
                  <button className="icon-btn" type="button" onClick={() => removeLocalTask(task.id)}>
                    ×
                  </button>
                )}

                {task.status === "failed" && task.errorCode && (
                  <span className="error-code">{task.errorCode}</span>
                )}
              </div>
              {task.status === "failed" && task.errorMsg && (
                <div className="task-error-msg muted">{task.errorMsg}</div>
              )}

              {expandedViolations[task.id] && (
                <div className="violation-panel">
                  {loadingViolationTaskIds.has(task.id) ? (
                    <div className="muted">加载中...</div>
                  ) : (
                    <table className="violation-table">
                      <thead>
                        <tr>
                          <th>违规词</th>
                          <th>分类</th>
                          <th>上下文</th>
                          <th>时间戳(ms)</th>
                        </tr>
                      </thead>
                      <tbody>
                        {(violationMap[task.id] ?? []).map((v) => (
                          <tr key={v.id}>
                            <td>{v.word}</td>
                            <td>{v.category || "-"}</td>
                            <td>{v.context}</td>
                            <td>
                              {v.startMs ?? "-"} - {v.endMs ?? "-"}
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
                            <td>{t.startMs}</td>
                            <td>{t.endMs}</td>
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

      <footer className="footer-bar">
        <span>已选文件: {files.length}</span>
        <span>队列中: {counts.queued}</span>
        <span>已完成: {counts.done}</span>
        <button type="button" onClick={handleExport}>
          导出
        </button>
      </footer>

      {errorMessage && (
        <div className={`msg msg-error ${errorVisible ? "show" : ""}`}>
          <span>{errorMessage}</span>
          <button className="close-btn" type="button" onClick={closeError}>
            ×
          </button>
        </div>
      )}

      {infoMessage && (
        <div className={`msg msg-info ${infoVisible ? "show" : ""}`}>
          <span>{infoMessage}</span>
          <button className="close-btn" type="button" onClick={closeInfo}>
            ×
          </button>
        </div>
      )}
    </main>
  );
}
