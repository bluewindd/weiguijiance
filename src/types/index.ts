export type TaskStatus = "queued" | "running" | "succeeded" | "failed" | "canceled";
export type SubmitMode = "smart_detect" | "force_recheck" | "failed_retry";

export interface LocalFile {
  id: string;
  name: string;
  size: number;
  path: string;
}

export interface Task {
  id: string;
  fileName: string;
  filePath: string;
  fileSize?: number | null;
  fileMtime?: string | null;
  status: TaskStatus;
  violationCnt: number;
  maxViolationSeverity?: number;
  retryCount: number;
  createdAt: string;
  model?: string;
  wordLibVer?: string | null;
  policySignature?: string | null;
  archivedAt?: string | null;
  archiveReason?: string | null;
  progress?: number;
  phase?: string;
  errorCode?: string;
  errorMsg?: string;
}

export interface TaskPage {
  rows: Task[];
  total: number;
}

export interface TaskPerfMetric {
  id: number;
  taskId: string;
  model: string;
  mode: "detect" | "transcribe" | string;
  backend: string;
  backendSource: "cache" | "probe" | string;
  queueWaitMs: number;
  backendProbeMs: number;
  wordLibLoadMs: number;
  extractAudioMs: number;
  asrMs: number;
  matchMs: number;
  dbWriteMs: number;
  totalMs: number;
  audioMs: number;
  createdAt: string;
}

export interface SharedUpdateInfo {
  hasUpdate: boolean;
  currentVersion: string;
  targetVersion?: string;
  installerPath?: string;
  notes?: string;
  manifestPath: string;
}

export interface CheckItem {
  name: string;
  status: "ok" | "warn" | "fail";
  message: string;
}

export interface Violation {
  id: number;
  taskId: string;
  word: string;
  category?: string;
  severity?: number;
  context: string;
  startMs?: number;
  endMs?: number;
}

export interface Transcript {
  id: number;
  taskId: string;
  segIndex: number;
  startMs: number;
  endMs: number;
  text: string;
}

export interface ScanMediaResult {
  files: Array<{
    path: string;
    name: string;
    size: number;
  }>;
  warnings: string[];
  scannedRoots: number;
  visitedDirs: number;
}

export interface AppSettings {
  defaultModel: "small" | "large-v3-turbo";
  defaultMode: "detect" | "transcribe";
  asrEngine?: "whisper-cli" | "faster-whisper";
  throughputPreset?: "stable" | "balanced" | "turbo";
  autoCheckUpdate: boolean;
  skippedUpdateVersion?: string | null;
  pathBatchInput?: string;
  pathScanRecursive?: boolean;
}
