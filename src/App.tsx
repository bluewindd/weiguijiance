import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { DragDropEvent } from "@tauri-apps/api/webview";
import type {
  AppSettings,
  CheckItem,
  LocalFile,
  ScanMediaResult,
  SharedUpdateInfo,
  SubmitMode,
  Task,
  TaskPage,
  TaskPerfMetric,
  TaskStatus,
  Transcript,
  Violation,
} from "./types";
import { PerformancePanel } from "./components/PerformancePanel";
import { SelfCheckPanel } from "./components/SelfCheckPanel";
import { TaskCenterPanel } from "./components/TaskCenterPanel";
import { SettingsModal } from "./components/SettingsModal";
import { UpdateBanner } from "./components/UpdateBanner";
import { UpdateCenterPanel } from "./components/UpdateCenterPanel";
import { WorkspaceTabs } from "./components/WorkspaceTabs";
import { WorkspaceUploadPanel } from "./components/WorkspaceUploadPanel";
import "./App.css";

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

type SubmitTasksResult = {
  taskIds: string[];
  queuedCount: number;
  reusedCount: number;
  pendingExistingCount: number;
  submitMode: string;
  wordLibVersion: string;
};

const ACCEPTED_EXTS = new Set(["mp4", "mov", "avi", "mkv", "mp3", "wav"]);
const DEFAULT_SETTINGS: AppSettings = {
  defaultModel: "small",
  defaultMode: "detect",
  asrEngine: "whisper-cli",
  throughputPreset: "balanced",
  autoCheckUpdate: true,
  skippedUpdateVersion: null,
  pathBatchInput: "",
  pathScanRecursive: true,
};
const PENDING_UPDATE_TARGET_KEY = "vd_pending_update_target";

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

function severityFilterToMin(filter: "all" | "s2" | "s3" | "s5"): number | undefined {
  switch (filter) {
    case "s2":
      return 2;
    case "s3":
      return 3;
    case "s5":
      return 5;
    default:
      return undefined;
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
  const [severityFilter, setSeverityFilter] = useState<"all" | "s2" | "s3" | "s5">("all");
  const [keyword, setKeyword] = useState("");
  const [includeArchived, setIncludeArchived] = useState(false);
  const [perfMetrics, setPerfMetrics] = useState<TaskPerfMetric[]>([]);
  const [model, setModel] = useState<"small" | "large-v3-turbo">("small");
  const [taskMode, setTaskMode] = useState<"detect" | "transcribe">("detect");
  const [submitMode, setSubmitMode] = useState<SubmitMode>("smart_detect");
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
  const [selectedTaskIds, setSelectedTaskIds] = useState<Set<string>>(new Set());
  const [activeWorkspace, setActiveWorkspace] = useState<"workspace" | "tasks" | "system">("workspace");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [appSettings, setAppSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [pendingSettings, setPendingSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [updateInfo, setUpdateInfo] = useState<SharedUpdateInfo | null>(null);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateError, setUpdateError] = useState("");
  const [pathBatchInput, setPathBatchInput] = useState("");
  const [pathScanRecursive, setPathScanRecursive] = useState(true);
  const [scanningPathBatch, setScanningPathBatch] = useState(false);
  const [scanWarnings, setScanWarnings] = useState<string[]>([]);

  const errorTimerRef = useRef<number | null>(null);
  const infoTimerRef = useRef<number | null>(null);
  const statusFilterRef = useRef(statusFilter);
  const severityFilterRef = useRef(severityFilter);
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

  const loadAppSettings = async (): Promise<AppSettings> => {
    try {
      const loaded = await invoke<AppSettings>("get_app_settings");
      const normalized: AppSettings = {
        defaultModel: loaded.defaultModel === "large-v3-turbo" ? "large-v3-turbo" : "small",
        defaultMode: loaded.defaultMode === "transcribe" ? "transcribe" : "detect",
        asrEngine: loaded.asrEngine === "faster-whisper" ? "faster-whisper" : "whisper-cli",
        throughputPreset:
          loaded.throughputPreset === "stable" || loaded.throughputPreset === "turbo"
            ? loaded.throughputPreset
            : "balanced",
        autoCheckUpdate: loaded.autoCheckUpdate !== false,
        skippedUpdateVersion: loaded.skippedUpdateVersion ?? null,
        pathBatchInput: loaded.pathBatchInput ?? "",
        pathScanRecursive: loaded.pathScanRecursive !== false,
      };
      setAppSettings(normalized);
      setPendingSettings(normalized);
      setModel(normalized.defaultModel);
      setTaskMode(normalized.defaultMode);
      setPathBatchInput(normalized.pathBatchInput ?? "");
      setPathScanRecursive(normalized.pathScanRecursive !== false);
      return normalized;
    } catch {
      setAppSettings(DEFAULT_SETTINGS);
      setPendingSettings(DEFAULT_SETTINGS);
      setPathBatchInput(DEFAULT_SETTINGS.pathBatchInput ?? "");
      setPathScanRecursive(DEFAULT_SETTINGS.pathScanRecursive !== false);
      return DEFAULT_SETTINGS;
    }
  };

  const persistAppSettings = async (next: AppSettings) => {
    const saved = await invoke<AppSettings>("save_app_settings", { settings: next });
    setAppSettings(saved);
    setPendingSettings(saved);
    setModel(saved.defaultModel);
    setTaskMode(saved.defaultMode);
    setPathBatchInput(saved.pathBatchInput ?? "");
    setPathScanRecursive(saved.pathScanRecursive !== false);
    return saved;
  };

  const runUpdateCheck = async (opts?: { silent?: boolean; skipVersion?: string | null }) => {
    try {
      setUpdateChecking(true);
      setUpdateError("");
      const update = await invoke<SharedUpdateInfo>("check_shared_update");
      const pendingTarget = window.localStorage.getItem(PENDING_UPDATE_TARGET_KEY);
      if (pendingTarget && update.currentVersion === pendingTarget) {
        window.localStorage.removeItem(PENDING_UPDATE_TARGET_KEY);
        showInfo(`升级完成，当前版本 ${pendingTarget}`);
      }
      if (!update.hasUpdate) {
        setUpdateInfo(update);
        if (!opts?.silent) showInfo("当前已是最新版本");
        return update;
      }
      if (opts?.skipVersion && update.targetVersion === opts.skipVersion) {
        setUpdateInfo({ ...update, hasUpdate: false });
        if (!opts?.silent) showInfo(`已跳过版本 ${opts.skipVersion}`);
        return update;
      }
      setUpdateInfo(update);
      if (!opts?.silent) showInfo(`检测到新版本 ${update.targetVersion}`);
      return update;
    } catch (e) {
      const msg = String(e);
      setUpdateError(msg);
      if (!opts?.silent) showError(msg);
      return null;
    } finally {
      setUpdateChecking(false);
    }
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
        severityMin: severityFilterToMin(severityFilterRef.current),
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
    severityFilterRef.current = severityFilter;
    if (!filtersReadyRef.current) return;
    void refreshTasks();
  }, [severityFilter]);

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

      const settings = await loadAppSettings();
      if (settings.autoCheckUpdate) {
        await runUpdateCheck({ silent: true, skipVersion: settings.skippedUpdateVersion ?? null });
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
    setSelectedTaskIds((prev) => {
      if (prev.size === 0) return prev;
      const visible = new Set(visibleTasks.map((t) => t.id));
      const next = new Set<string>();
      prev.forEach((id) => {
        if (visible.has(id)) next.add(id);
      });
      if (next.size === prev.size) return prev;
      return next;
    });
  }, [visibleTasks]);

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
      const result = await invoke<SubmitTasksResult>("submit_tasks", {
        filePaths: paths,
        model,
        mode: taskMode,
        submitMode,
      });
      setFiles([]);
      showInfo(
        `任务处理完成：模式 ${result.submitMode}｜新排队 ${result.queuedCount}，复用历史 ${result.reusedCount}，已有在途 ${result.pendingExistingCount}｜词库 ${result.wordLibVersion || "-"}`,
      );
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

  const handleScanPathBatch = async () => {
    const paths = pathBatchInput
      .split(/\r?\n/)
      .map((v) => v.trim())
      .filter((v) => v.length > 0);
    if (paths.length === 0) {
      showInfo("请先输入至少一个路径（每行一个）");
      return;
    }
    setScanningPathBatch(true);
    setScanWarnings([]);
    try {
      const result = await invoke<ScanMediaResult>("scan_media_paths", { paths, recursive: pathScanRecursive });
      if (result.files.length > 0) {
        addFileInfos(result.files);
      }
      setScanWarnings(result.warnings ?? []);
      const snapshot: AppSettings = {
        ...appSettings,
        pathBatchInput,
        pathScanRecursive,
      };
      void persistAppSettings(snapshot);
      if (result.files.length === 0 && (result.warnings?.length ?? 0) === 0) {
        showInfo("扫描完成，但未发现可导入的媒体文件");
      } else {
        showInfo(
          `扫描完成：新增 ${result.files.length} 个文件，扫描目录 ${result.visitedDirs} 个${
            result.warnings.length > 0 ? `，警告 ${result.warnings.length} 条` : ""
          }`,
        );
      }
    } catch (e) {
      showError(String(e));
    } finally {
      setScanningPathBatch(false);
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

  const handleExport = async (taskIds: string[] = []) => {
    try {
      const outputDir = await invoke<string | null>("pick_export_dir");
      if (!outputDir) return;
      const output = await invoke<string>("export_excel", { taskIds, outputDir });
      showInfo(`导出完成: ${output}`);
    } catch (e) {
      showError(String(e));
    }
  };

  const toggleSelectTask = (taskId: string) => {
    setSelectedTaskIds((prev) => {
      const next = new Set(prev);
      if (next.has(taskId)) {
        next.delete(taskId);
      } else {
        next.add(taskId);
      }
      return next;
    });
  };

  const handleSelectAllVisible = () => {
    setSelectedTaskIds(new Set(visibleTasks.map((t) => t.id)));
  };

  const handleClearSelected = () => {
    setSelectedTaskIds(new Set());
  };

  const handleExportSelected = async () => {
    const ids = Array.from(selectedTaskIds);
    if (ids.length === 0) {
      showInfo("请先选择任务");
      return;
    }
    await handleExport(ids);
  };

  const handleExportVisible = async () => {
    const ids = visibleTasks.map((t) => t.id);
    if (ids.length === 0) {
      showInfo("当前筛选结果为空，无法导出");
      return;
    }
    await handleExport(ids);
  };

  const handleRetrySelected = async () => {
    const retryTargets = visibleTasks.filter(
      (t) => selectedTaskIds.has(t.id) && (t.status === "failed" || t.status === "canceled"),
    );
    if (retryTargets.length === 0) {
      showInfo("所选任务中没有可重试项");
      return;
    }
    try {
      await Promise.all(retryTargets.map((t) => invoke("retry_task", { taskId: t.id })));
      showInfo(`已提交 ${retryTargets.length} 条任务重试`);
      await refreshTasks();
    } catch (e) {
      showError(String(e));
    }
  };

  const handleArchiveSelected = async () => {
    const ids = visibleTasks
      .filter((t) => selectedTaskIds.has(t.id) && (t.status === "succeeded" || t.status === "failed" || t.status === "canceled"))
      .map((t) => t.id);
    if (ids.length === 0) {
      showInfo("所选任务中没有可归档项");
      return;
    }
    try {
      const res = await invoke<{ affected: number }>("archive_tasks", { taskIds: ids, reason: "manual-selected" });
      showInfo(`已归档 ${res.affected} 条任务`);
      setSelectedTaskIds(new Set());
      await refreshTasks();
    } catch (e) {
      showError(String(e));
    }
  };

  const handlePathBatchInputChange = (value: string) => {
    setPathBatchInput(value);
    setPendingSettings((prev) => ({ ...prev, pathBatchInput: value }));
  };

  const handlePathScanRecursiveChange = (value: boolean) => {
    setPathScanRecursive(value);
    setPendingSettings((prev) => ({ ...prev, pathScanRecursive: value }));
  };

  const handleSaveSettings = async () => {
    try {
      const payload: AppSettings = {
        ...pendingSettings,
        pathBatchInput,
        pathScanRecursive,
      };
      const saved = await persistAppSettings(payload);
      showInfo("设置已保存");
      if (saved.autoCheckUpdate) {
        await runUpdateCheck({ silent: true, skipVersion: saved.skippedUpdateVersion ?? null });
      } else {
        setUpdateInfo(null);
      }
    } catch (e) {
      showError(String(e));
    }
  };

  const handleRefreshWordLibrary = async () => {
    try {
      const result = await invoke<{ version: string; source: string; wordCount: number }>("refresh_word_library");
      showInfo(`词库已刷新：${result.source} / 版本 ${result.version} / ${result.wordCount} 词`);
    } catch (e) {
      showError(String(e));
    }
  };

  const handleInstallUpdate = async () => {
    if (!updateInfo?.installerPath) {
      showError("未找到可安装更新包");
      return;
    }
    try {
      if (updateInfo.targetVersion) {
        window.localStorage.setItem(PENDING_UPDATE_TARGET_KEY, updateInfo.targetVersion);
      }
      await invoke("install_shared_update", { installerPath: updateInfo.installerPath });
      showInfo("正在安装更新，程序即将自动退出");
    } catch (e) {
      showError(String(e));
    }
  };

  const handleSkipUpdateVersion = async () => {
    if (!updateInfo?.targetVersion) return;
    const next = { ...pendingSettings, skippedUpdateVersion: updateInfo.targetVersion };
    setPendingSettings(next);
    try {
      await persistAppSettings(next);
      showInfo(`已跳过版本 ${updateInfo.targetVersion}`);
      setUpdateInfo((prev) => (prev ? { ...prev, hasUpdate: false } : prev));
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
  const hasPendingUpdate = useMemo(() => {
    if (!updateInfo?.hasUpdate) return false;
    if (!updateInfo.targetVersion) return false;
    return updateInfo.targetVersion !== (appSettings.skippedUpdateVersion ?? null);
  }, [appSettings.skippedUpdateVersion, updateInfo]);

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
        <button className="ghost-btn" type="button" onClick={() => void handleRefreshWordLibrary()}>
          刷新词库
        </button>
        <button className="ghost-btn" type="button" onClick={() => setSettingsOpen(true)}>
          设置
        </button>
      </header>

      <WorkspaceTabs active={activeWorkspace} onChange={setActiveWorkspace} />
      <UpdateBanner
        updateInfo={updateInfo}
        visible={hasPendingUpdate}
        onInstall={() => void handleInstallUpdate()}
        onSkipVersion={() => void handleSkipUpdateVersion()}
        onLater={() => setSettingsOpen(true)}
      />

      {failCount > 0 && activeWorkspace !== "tasks" && (
        <div className="selfcheck-alert">有 {failCount} 项自检失败，请检查运行环境</div>
      )}

      {activeWorkspace !== "tasks" && (
        <SelfCheckPanel
          checkItems={checkItems}
          checksExpanded={checksExpanded}
          onToggle={() => setChecksExpanded((v) => !v)}
        />
      )}

      {activeWorkspace === "workspace" && (
        <WorkspaceUploadPanel
          dragOver={dragOver}
          model={model}
          asrEngine={appSettings.asrEngine}
          taskMode={taskMode}
          submitMode={submitMode}
          submitting={submitting}
          files={files}
          onDragOverChange={setDragOver}
          onDropHint={() => showInfo("请直接把文件拖到窗口内，或使用“选择文件”按钮")}
          onPickFiles={() => void handlePickFiles()}
          onStart={() => void handleStartDetect()}
          onSubmitModeChange={setSubmitMode}
          pathBatchInput={pathBatchInput}
          pathScanRecursive={pathScanRecursive}
          scanningPaths={scanningPathBatch}
          scanWarnings={scanWarnings}
          onPathBatchInputChange={handlePathBatchInputChange}
          onPathScanRecursiveChange={handlePathScanRecursiveChange}
          onScanPathBatch={() => void handleScanPathBatch()}
          onOpenSettings={() => setSettingsOpen(true)}
          formatSize={formatSize}
        />
      )}

      {activeWorkspace === "tasks" && (
        <TaskCenterPanel
          visibleTasks={visibleTasks}
          totalTasks={totalTasks}
          selectedTaskIds={selectedTaskIds}
          includeArchived={includeArchived}
          statusFilter={statusFilter}
          severityFilter={severityFilter}
          keyword={keyword}
          expandedViolations={expandedViolations}
          violationMap={violationMap}
          loadingViolationTaskIds={loadingViolationTaskIds}
          expandedTranscripts={expandedTranscripts}
          transcriptMap={transcriptMap}
          loadingTranscriptTaskIds={loadingTranscriptTaskIds}
          onSelectAllVisible={handleSelectAllVisible}
          onClearSelected={handleClearSelected}
          onExportSelected={() => void handleExportSelected()}
          onRetrySelected={() => void handleRetrySelected()}
          onArchiveSelected={() => void handleArchiveSelected()}
          onRefresh={() => void refreshTasks()}
          onArchiveCompleted={() => void handleArchiveCompleted()}
          onArchiveVisibleTerminal={() => void handleArchiveVisibleTerminal()}
          onRestoreArchived={() => void handleRestoreArchived()}
          onStatusFilterChange={setStatusFilter}
          onSeverityFilterChange={setSeverityFilter}
          onKeywordChange={setKeyword}
          onIncludeArchivedChange={setIncludeArchived}
          onToggleSelectTask={toggleSelectTask}
          onCancelTask={handleCancel}
          onRetryTask={handleRetry}
          onToggleTranscripts={(task) => void toggleTranscripts(task)}
          onToggleViolations={(task) => void toggleViolations(task)}
          onArchiveOneTask={(taskId) => void archiveOneTask(taskId)}
          statusLabel={statusLabel}
          formatMsTime={formatMsTime}
        />
      )}

      {activeWorkspace === "system" && (
        <>
          <UpdateCenterPanel
            updateChecking={updateChecking}
            updateError={updateError}
            updateInfo={updateInfo}
            hasPendingUpdate={hasPendingUpdate}
            onCheckUpdate={() => void runUpdateCheck({ skipVersion: appSettings.skippedUpdateVersion ?? null })}
          />

          <PerformancePanel perfSummary={perfSummary} onRefresh={() => void refreshPerfMetrics()} />
        </>
      )}

      <SettingsModal
        open={settingsOpen}
        pendingSettings={pendingSettings}
        onClose={() => setSettingsOpen(false)}
        onSave={() => void handleSaveSettings()}
        onCheckUpdate={() => void runUpdateCheck({ skipVersion: pendingSettings.skippedUpdateVersion ?? null })}
        onChange={setPendingSettings}
      />

      <footer className="footer-bar">
        <span>已选文件: {files.length}</span>
        <span>已选任务: {selectedTaskIds.size}</span>
        <span>队列中: {counts.queued}</span>
        <span>已完成: {counts.done}</span>
        <button type="button" onClick={() => void handleExportVisible()}>
          导出当前筛选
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
