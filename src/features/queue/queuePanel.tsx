/* oxlint-disable no-ternary */
import { type QueueItem, type QueueSnapshot } from "../../shared/types";

interface QueuePanelProps {
  disabled: boolean;
  hasActiveSession: boolean;
  queue: QueueSnapshot;
  onClear: () => void;
  onMove: (itemId: string, offset: -1 | 1) => void;
  onPause: () => void;
  onRemove: (itemId: string) => void;
  onStart: () => void;
}

export function QueuePanel({
  disabled,
  hasActiveSession,
  onClear,
  onMove,
  onPause,
  onRemove,
  onStart,
  queue,
}: QueuePanelProps) {
  const pendingCount = queue.items.filter(({ status }) => status === "pending").length;

  return (
    <section aria-labelledby="queue-heading" className="queue-panel">
      <div className="queue-heading-row">
        <div>
          <h2 id="queue-heading">処理キュー</h2>
          <span>{queue.items.length}件</span>
        </div>
        <div className="queue-actions">
          {queue.autoAdvanceEnabled ? (
            <button
              aria-label="自動進行を停止"
              className="queue-icon-button"
              disabled={disabled}
              onClick={onPause}
              title="自動進行を停止"
              type="button"
            >
              <svg aria-hidden="true" className="queue-pause-icon" viewBox="0 0 16 16">
                <path d="M5.5 4v8M10.5 4v8" />
              </svg>
            </button>
          ) : (
            <button
              aria-label="キューを開始"
              className="queue-icon-button queue-start-button"
              disabled={disabled || hasActiveSession || pendingCount === 0}
              onClick={onStart}
              title="キューを開始"
              type="button"
            >
              ▶
            </button>
          )}
          <button
            aria-label="キューを全クリア"
            className="queue-icon-button delete-icon-button"
            disabled={disabled || queue.items.length === 0}
            onClick={onClear}
            title="キューを全クリア"
            type="button"
          >
            <svg aria-hidden="true" viewBox="0 0 16 16">
              <path d="M3.5 4.5h9M6 4.5v-2h4v2m1.5 0-.5 9H5l-.5-9M7 7v4m2-4v4" />
            </svg>
          </button>
        </div>
      </div>
      {queue.items.length > 0 && (
        <div className="queue-items" role="list">
          {queue.items.map((item, index) => (
            <QueueRow
              disabled={disabled}
              index={index}
              item={item}
              key={item.id}
              length={queue.items.length}
              onMove={onMove}
              onRemove={onRemove}
            />
          ))}
        </div>
      )}
    </section>
  );
}

function QueueRow({
  disabled,
  index,
  item,
  length,
  onMove,
  onRemove,
}: {
  disabled: boolean;
  index: number;
  item: QueueItem;
  length: number;
  onMove: (itemId: string, offset: -1 | 1) => void;
  onRemove: (itemId: string) => void;
}) {
  return (
    <div className={`queue-row queue-${item.status}`} role="listitem">
      <div className="queue-row-copy">
        <strong title={item.displayName}>{item.displayName}</strong>
        <span>{item.status === "invalid" ? "無効" : "待機中"}</span>
        {item.status === "invalid" && (
          <small>{item.errorMessage ?? "ファイルを削除して、もう一度追加してください。"}</small>
        )}
      </div>
      <div className="queue-row-actions">
        <button
          aria-label={`${item.displayName}を上へ移動`}
          disabled={disabled || index === 0}
          onClick={() => onMove(item.id, -1)}
          type="button"
        >
          ↑
        </button>
        <button
          aria-label={`${item.displayName}を下へ移動`}
          disabled={disabled || index === length - 1}
          onClick={() => onMove(item.id, 1)}
          type="button"
        >
          ↓
        </button>
        <button
          aria-label={`${item.displayName}をキューから削除`}
          disabled={disabled}
          onClick={() => onRemove(item.id)}
          type="button"
        >
          ×
        </button>
      </div>
    </div>
  );
}
