/* oxlint-disable no-ternary */
import { type InputKind, type SessionStatus } from "../../shared/types";

export const statusLabels: Record<SessionStatus, string> = {
  abandoned: "異常終了",
  completed: "完了",
  failed: "失敗",
  paused: "一時停止",
  pausing: "一時停止処理中",
  preparing: "準備中",
  running: "処理中",
  stopped: "中断",
  stopping: "停止処理中",
};

export function inputKindLabel(inputKind: InputKind): string {
  const labels: Record<InputKind, string> = {
    file: "ファイル",
    microphone: "マイク",
    systemAudio: "デスクトップ音声",
  };

  return labels[inputKind];
}

export function formatDuration(milliseconds: number): string {
  const totalSeconds = Math.max(0, Math.round(milliseconds / 1_000));
  const hours = Math.floor(totalSeconds / 3_600);
  const minutes = Math.floor((totalSeconds % 3_600) / 60);
  const seconds = totalSeconds % 60;

  return hours > 0
    ? `${hours}:${minutes.toString().padStart(2, "0")}:${seconds.toString().padStart(2, "0")}`
    : `${minutes}:${seconds.toString().padStart(2, "0")}`;
}

export function formatTimestamp(milliseconds: number): string {
  const minutes = Math.floor(milliseconds / 60_000);
  const seconds = Math.floor((milliseconds % 60_000) / 1_000);

  return `${minutes.toString().padStart(2, "0")}:${seconds.toString().padStart(2, "0")}`;
}

export function formatDate(isoDate: string): string {
  return new Intl.DateTimeFormat("ja-JP", {
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    month: "short",
  }).format(new Date(isoDate));
}

export const liveStartupMessage = "録音を準備しています…";
