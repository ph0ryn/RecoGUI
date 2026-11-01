/* oxlint-disable no-ternary */
import { type SessionEntity } from "../../sessionState";
import { deletableStatuses } from "./policies";
import { formatDuration, statusLabels } from "./presentation";

export function MultiSelection({
  onClear,
  onDelete,
  onExport,
  sessions,
}: {
  sessions: SessionEntity[];
  onClear: () => void;
  onDelete: () => void;
  onExport: () => void;
}) {
  const states = sessions.reduce<Record<string, number>>(
    (result, session) => ({
      ...result,
      [statusLabels[session.status]]: (result[statusLabels[session.status]] ?? 0) + 1,
    }),
    {},
  );
  const hasActive = sessions.some(({ status }) => !deletableStatuses.includes(status));

  return (
    <div className="multi-selection">
      <button className="text-button" onClick={onClear} type="button">
        ← 選択を解除
      </button>
      <div className="multi-card">
        <span aria-hidden="true" className="multi-icon">
          ✓
        </span>
        <h1>{sessions.length}件を選択中</h1>
        <p>
          合計 {formatDuration(sessions.reduce((total, { durationMs }) => total + durationMs, 0))}
        </p>
        <div className="state-summary">
          {Object.entries(states).map(([label, count]) => (
            <span key={label}>
              {label} {count}
            </span>
          ))}
        </div>
        <div className="multi-actions">
          <button className="primary-button export-button" onClick={onExport} type="button">
            <span aria-hidden="true" className="export-icon">
              ⇧
            </span>
            まとめてExport
          </button>
          <button
            className="danger-secondary"
            disabled={hasActive}
            onClick={onDelete}
            title={hasActive ? "処理中のセッションは削除できません" : undefined}
            type="button"
          >
            完全に削除…
          </button>
        </div>
        {hasActive && (
          <small>処理中のセッションを削除するには、先にStopまたは中断してください。</small>
        )}
      </div>
    </div>
  );
}
