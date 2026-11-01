export function EmptyState({
  actionLabel,
  description,
  icon,
  onAction,
  title,
}: {
  actionLabel: string;
  description: string;
  icon: string;
  onAction: () => void;
  title: string;
}) {
  return (
    <div className="empty-state">
      <span aria-hidden="true">{icon}</span>
      <h1>{title}</h1>
      <p>{description}</p>
      <button className="primary-button" onClick={onAction} type="button">
        {actionLabel}
      </button>
    </div>
  );
}

export function HistorySkeleton() {
  return (
    <div aria-label="履歴を読み込み中" className="skeleton-list" role="status">
      {[1, 2, 3, 4].map((item) => (
        <div className="skeleton-row" key={item}>
          <i />
          <i />
        </div>
      ))}
    </div>
  );
}

export function EngineStartingState() {
  return (
    <div aria-live="polite" className="empty-state" role="status">
      <span aria-hidden="true">…</span>
      <h1>エンジンを準備しています</h1>
      <p>初回起動時は依存関係の準備に時間がかかります。</p>
    </div>
  );
}
