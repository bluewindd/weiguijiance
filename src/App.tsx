import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { DragDropEvent } from "@tauri-apps/api/webview";
import type { CheckItem, SharedUpdateInfo, Task, TaskPage, TaskPerfMetric, TaskStatus } from "./types";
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

function formatMsTime(ms?: number): string {
  if (ms === undefined || Number.isNaN(ms)) return "-";
  const v = Math.max(0, Math.floor(ms));
  const h = Math.floor(v / 3600000);
  const m = Math.floor((v % 3600000) / 60000);
  const s = Math.floor((v % 60000) / 1000);
  const milli = v % 1000;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}.${String(
    milli,
  ).padStart(3, "0")}`;
}

export default function App() {
  const [files, setFiles] = useState<LocalFile[]>([]);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [totalTasks, setTotalTasks] = useState(0);
  const [statusFilter, setStatusFilter] = useState<"all" | TaskStatus>("all");
  const [keyword, setKeyword] = useState("");
  const [includeArchived, setIncludeArchived] = useState(false);
  const [perfMetrics, setPerfMetrics] = useState<TaskPerfMetric[]>([]);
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
  const [expandedViolations, setExpandedViolations] = useState<Record<string, boolean>>({});
  const [violationMap, setViolationMap] = useState<Record<string, Violation[]>>({});
  const [loadingViolationTaskIds, setLoadingViolationTaskIds] = useState<Set<string>>(new Set());
  const [expandedTranscripts, setExpandedTranscripts] = useState<Record<string, boolean>>({});
  const [transcriptMap, setTranscriptMap] = useState<Record<string, Transcript[]>>({});
  const [loadingTranscriptTaskIds, setLoadingTranscriptTaskIds] = useState<Set<string>>(new Set());

  const errorTimerRef = useRef<number | null>(null);
  const infoTimerRef = useRef<number | null>(null);
  const statusFilterRef = useRef(statusFilter);
  const keywordRef = useRef(keyword);
  const includeArchivedRef = useRef(includeArchived);
  const filtersReadyRef = useRef(false);
  const refreshDebounceRef = useRef<number | null>(null);
  const tasksRequestIdRef = useRef(0);
  const perfRequestIdRef = useRef(0);
  const hasActiveTaskRef = useRef(false);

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
    const requestId = ++tasksRequestIdRef.current;
    try {
      const status = statusFilterRef.current;
      const page = await invoke<TaskPage>("get_tasks", {
        limit: 300,
        offset: 0,
        statuses: status === "all" ? undefined : [status],
        keyword: keywordRef.current.trim() || undefined,
        includeArchived: includeArchivedRef.current,
      });
      if (requestId !== tasksRequestIdRef.current) return;
      setTasks(
        page.rows.map((row) =>
          mergeTask(undefined, {
            ...row,
            progress: row.status === "running" ? row.progress ?? 0 : undefined,
          }),
        ),
      );
      setTotalTasks(page.total);
    } catch (e) {
      showError(String(e));
    }
  };

  const refreshPerfMetrics = async () => {
    const requestId = ++perfRequestIdRef.current;
    try {
      const rows = await invoke<TaskPerfMetric[]>("get_perf_metrics", { limit: 20 });
      if (requestId !== perfRequestIdRef.current) return;
      setPerfMetrics(rows);
    } catch {
      // 性能看板失败不阻塞主流程
    }
  };

  const scheduleRefreshTasks = (delayMs = 500) => {
    if (refreshDebounceRef.current) window.clearTimeout(refreshDebounceRef.current);
    refreshDebounceRef.current = window.setTimeout(() => {
      void refreshTasks();
      refreshDebounceRef.current = null;
    }, delayMs);
  };

  useEffect(() => {
    statusFilterRef.current = statusFilter;
    if (!filtersReadyRef.current) return;
    void refreshTasks();
  }, [statusFilter]);

  useEffect(() => {
    includeArchivedRef.current = includeArchived;
    if (!filtersReadyRef.current) return;
    void refreshTasks();
  }, [includeArchived]);

  useEffect(() => {
    keywordRef.current = keyword;
    if (!filtersReadyRef.current) return;
    const timer = window.setTimeout(() => void refreshTasks(), 250);
    return () => window.clearTimeout(timer);
  }, [keyword]);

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

      try {
        const update = await invoke<SharedUpdateInfo>("check_shared_update");
        if (update.hasUpdate && update.installerPath) {
          const ok = window.confirm(
            `检测到新版本 ${update.targetVersion}（当前 ${update.currentVersion}）。\n是否现在安装更新？\n${update.notes ? `\n更新说明：${update.notes}` : ""}`,
          );
          if (ok) {
            await invoke("install_shared_update", { installerPath: update.installerPath });
            showInfo("正在安装更新，程序即将自动退出");
            return;
          }
        }
      } catch {
        // 共享目录不可用时忽略
      }

      await refreshTasks();
      await refreshPerfMetrics();
      filtersReadyRef.current = true;

      unlistenStatus = await listen<TaskStatusEvent>("task_status", (event) => {
        const p = event.payload;
        setTasks((prev) =>
          prev.map((t) =>
            t.id === p.taskId
              ? mergeTask(t, {
                  status: p.status,
                  phase: p.phase,
                  errorCode: p.errorCode,
                  errorMsg: p.errorMsg,
                  progress: p.status === "running" ? t.progress ?? 0 : undefined,
                })
              : t,
          ),
        );
        scheduleRefreshTasks(450);
        if (p.status === "succeeded" || p.status === "failed") {
          void refreshPerfMetrics();
        }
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

      timer = window.setInterval(() => {
        scheduleRefreshTasks(0);
        if (hasActiveTaskRef.current) {
          void refreshPerfMetrics();
        }
      }, 5000);
    })();

    return () => {
      disposed = true;
      if (timer) window.clearInterval(timer);
      if (unlistenStatus) unlistenStatus();
      if (unlistenProgress) unlistenProgress();
      if (unlistenDragDrop) unlistenDragDrop();
      if (refreshDebounceRef.current) window.clearTimeout(refreshDebounceRef.current);
      if (errorTimerRef.current) window.clearTimeout(errorTimerRef.current);
      if (infoTimerRef.current) window.clearTimeout(infoTimerRef.current);
    };
  }, []);

  const visibleTasks = useMemo(() => tasks, [tasks]);

  useEffect(() => {
    hasActiveTaskRef.current = tasks.some((t) => t.status === "queued" || t.status === "running");
  }, [tasks]);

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

  const archiveOneTask = async (taskId: string) => {
    try {
      const res = await invoke<{ affected: number }>("archive_tasks", { taskIds: [taskId] });
      if (res.affected > 0) showInfo("任务已清理到历史");
      await refreshTasks();
    } catch (e) {
      showError(String(e));
    }
  };

  const handleArchiveCompleted = async () => {
    try {
      const res = await invoke<{ affected: number }>("archive_completed_tasks", {});
      showInfo(`已清理 ${res.affected} 条终态任务`);
      await refreshTasks();
    } catch (e) {
      showError(String(e));
    }
  };

  const handleArchiveVisibleTerminal = async () => {
    const ids = visibleTasks
      .filter((t) => t.status === "succeeded" || t.status === "failed" || t.status === "canceled")
      .map((t) => t.id);
    if (ids.length === 0) {
      showInfo("当前筛选结果中没有可清理任务");
      return;
    }
    try {
      const res = await invoke<{ affected: number }>("archive_tasks", { taskIds: ids, reason: "manual-filtered" });
      showInfo(`已清理 ${res.affected} 条任务`);
      await refreshTasks();
    } catch (e) {
      showError(String(e));
    }
  };

  const handleRestoreArchived = async () => {
    try {
      const res = await invoke<{ affected: number }>("restore_archived_tasks");
      showInfo(`已恢复 ${res.affected} 条历史任务`);
      await refreshTasks();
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

  const failCount = checkItems.filter((c) => c.status === "fail").length;
  const perfSummary = useMemo(() => {
    if (perfMetrics.length === 0) return null;
    const avg = (arr: number[]) => Math.round(arr.reduce((a, b) => a + b, 0) / arr.length);
    const avgTotal = avg(perfMetrics.map((m) => m.totalMs));
    const avgAsr = avg(perfMetrics.map((m) => m.asrMs));
    const avgRtf = (() => {
      const ratios = perfMetrics
        .filter((m) => m.audioMs > 0)
        .map((m) => Number((m.asrMs / m.audioMs).toFixed(2)));
      return ratios.length ? (ratios.reduce((a, b) => a + b, 0) / ratios.length).toFixed(2) : "-";
    })();
    const latest = perfMetrics[0];
    return { avgTotal, avgAsr, avgRtf, latestBackend: latest.backend, latestBackendSource: latest.backendSource };
  }, [perfMetrics]);

  return (
    <main className="app">
      <header className="topbar">
        <div className="title-wrap">
          <h1>元盟商贸 · 违规词检测</h1>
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
            <option value="small">small（推荐·速度优先）</option>
            <option value="large-v3-turbo">large-v3-turbo（高精度·较慢）</option>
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
          <h2>任务列表（{visibleTasks.length}/{totalTasks}）</h2>
          <div className="panel-actions">
            <button type="button" onClick={() => void refreshTasks()}>
              刷新
            </button>
            <button type="button" onClick={() => void handleArchiveCompleted()}>
              清理已完成
            </button>
            <button type="button" onClick={() => void handleArchiveVisibleTerminal()}>
              清理当前筛选
            </button>
            {includeArchived && (
              <button type="button" onClick={() => void handleRestoreArchived()}>
                恢复历史
              </button>
            )}
          </div>
        </div>

        <div className="task-filters">
          <select
            value={statusFilter}
            onChange={(e) => setStatusFilter(e.target.value as "all" | TaskStatus)}
          >
            <option value="all">全部状态</option>
            <option value="queued">队列中</option>
            <option value="running">进行中</option>
            <option value="succeeded">已完成</option>
            <option value="failed">失败</option>
            <option value="canceled">已取消</option>
          </select>
          <input
            className="task-search"
            value={keyword}
            placeholder="按文件名搜索"
            onChange={(e) => setKeyword(e.target.value)}
          />
          <label className="archived-switch">
            <input
              type="checkbox"
              checked={includeArchived}
              onChange={(e) => setIncludeArchived(e.target.checked)}
            />
            显示历史（已清理）
          </label>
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
                {task.archivedAt && <span className="badge badge-archived">历史</span>}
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
                  <button className="icon-btn" type="button" onClick={() => void archiveOneTask(task.id)}>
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
                          <th>时间戳</th>
                        </tr>
                      </thead>
                      <tbody>
                        {(violationMap[task.id] ?? []).map((v) => (
                          <tr key={v.id}>
                            <td>{v.word}</td>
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

      <section className="task-panel">
        <div className="panel-head">
          <h2>性能看板（最近20条）</h2>
          <button type="button" onClick={() => void refreshPerfMetrics()}>
            刷新
          </button>
        </div>
        {perfSummary ? (
          <div className="perf-summary">
            <span>平均总耗时: {(perfSummary.avgTotal / 1000).toFixed(1)}s</span>
            <span>平均ASR耗时: {(perfSummary.avgAsr / 1000).toFixed(1)}s</span>
            <span>平均RTF(ASR/音频): {perfSummary.avgRtf}</span>
            <span>最近任务后端: {perfSummary.latestBackend}（{perfSummary.latestBackendSource}）</span>
          </div>
        ) : (
          <div className="muted">暂无性能样本</div>
        )}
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
