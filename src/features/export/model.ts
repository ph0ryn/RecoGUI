import { type ExportFormat } from "../../shared/types";

export interface ExportOperation {
  failedSessionIds: string[];
  format: ExportFormat;
  operationId?: string;
  progress: number;
  sessionIds: string[];
  state: "running" | "canceling" | "completed" | "failed" | "canceled";
}

export const exportLabels: Record<ExportFormat, string> = {
  json: "JSON (構造化データ)",
  markdown: "Markdown",
  srt: "SRT字幕",
  timestampedTxt: "テキスト",
  txt: "テキスト (タイムスタンプなし)",
  vtt: "WebVTT字幕",
};

export const exportFormats: ExportFormat[] = [
  "timestampedTxt",
  "txt",
  "markdown",
  "json",
  "srt",
  "vtt",
];
