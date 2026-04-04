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
  progress?: number;
  phase?: string;
  errorCode?: string;
  errorMsg?: string;
}

export interface CheckItem {
  name: string;
  status: "ok" | "warn" | "fail";
  message: string;
}
