import { DialogActions, DialogFrame } from "../../shared/dialog";
import { type ExportFormat } from "../../shared/types";
/* oxlint-disable no-ternary, no-nested-ternary */
import { type SessionEntity } from "../sessions/state";
import { exportFormats, exportLabels, type ExportOperation } from "./model";

export function ExportDialog({
  disabled,
  format,
  onClose,
  onCopy,
  onConfirm,
  onFormatChange,
  sessions,
}: {
  disabled: boolean;
  format: ExportFormat;
  sessions: SessionEntity[];
  onClose: () => void;
  onCopy: () => void;
  onConfirm: () => void;
  onFormatChange: (format: ExportFormat) => void;
}) {
  return (
    <DialogFrame
      onClose={onClose}
      title={sessions.length > 1 ? `${sessions.length}件をまとめてExport` : "文字起こしをExport"}
      titleId="export-title"
    >
      <fieldset className="format-list">
        <legend>形式</legend>
        {exportFormats.map((value) => (
          <label key={value}>
            <input
              checked={format === value}
              name="format"
              onChange={() => onFormatChange(value)}
              type="radio"
            />
            <span>
              <strong>{exportLabels[value]}</strong>
              <small>
                {value === "json"
                  ? "設定と診断情報を含みます"
                  : value === "srt" || value === "vtt"
                    ? "タイムスタンプ付き字幕"
                    : ""}
              </small>
            </span>
          </label>
        ))}
      </fieldset>
      {sessions.length > 1 && (
        <p className="info-note">各セッションのファイルとmanifestをZIPにまとめます。</p>
      )}
      <DialogActions>
        <button className="primary-button" disabled={disabled} onClick={onCopy} type="button">
          コピー
        </button>
        <button className="primary-button" disabled={disabled} onClick={onConfirm} type="button">
          保存先を選択…
        </button>
      </DialogActions>
    </DialogFrame>
  );
}

export function ExportOperationPanel({
  onCancel,
  onClose,
  onRetry,
  operation,
}: {
  operation: ExportOperation;
  onCancel: () => void;
  onClose: () => void;
  onRetry: () => void;
}) {
  const isRunning = operation.state === "running" || operation.state === "canceling";
  const title =
    operation.state === "completed"
      ? "Exportが完了しました"
      : operation.state === "canceled"
        ? "Exportを中断しました"
        : operation.state === "failed"
          ? "一部をExportできませんでした"
          : operation.state === "canceling"
            ? "Exportを中断しています"
            : "Exportしています";

  return (
    <aside aria-live="polite" className="export-operation" role="status">
      <div>
        <strong>{title}</strong>
        <span>
          {operation.sessionIds.length}件 · {exportLabels[operation.format]}
        </span>
      </div>
      {isRunning && (
        <progress aria-label="Exportの進捗" max={1} value={operation.progress || undefined} />
      )}
      <div className="export-operation-actions">
        {operation.state === "running" && (
          <button
            disabled={!operation.operationId}
            onClick={onCancel}
            title={operation.operationId ? undefined : "Exportの開始を待っています"}
            type="button"
          >
            中断
          </button>
        )}
        {operation.state === "failed" && operation.failedSessionIds.length > 0 && (
          <button onClick={onRetry} type="button">
            失敗した{operation.failedSessionIds.length}件を再試行
          </button>
        )}
        {!isRunning && (
          <button aria-label="Export通知を閉じる" onClick={onClose} type="button">
            閉じる
          </button>
        )}
      </div>
    </aside>
  );
}
