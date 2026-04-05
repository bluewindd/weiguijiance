export type TaskStatus = "queued" | "running" | "succeeded" | "failed" | "canceled";

export interface Task {
  id: string;
  fileName: string;
  filePath: string;
  status: TaskStatus;
  violationCnt: number;
  retryCount: number;
  createdAt: string;
  model?: string;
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
