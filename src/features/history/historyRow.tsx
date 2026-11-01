/* oxlint-disable no-ternary */
import { type SessionEntity } from "../../sessionState";
import { formatDate, formatDuration, inputKindLabel } from "../sessions/presentation";
import { StatusBadge } from "../sessions/statusBadge";

interface HistoryRowProps {
  query: string;
  selected: boolean;
  session: SessionEntity;
  onContextMenu: (event: React.MouseEvent<HTMLButtonElement>) => void;
  onSelect: (event: React.MouseEvent<HTMLButtonElement>) => void;
}

export function HistoryRow({ onContextMenu, onSelect, query, selected, session }: HistoryRowProps) {
  const snippet = getSnippet(session, query);

  return (
    <button
      aria-selected={selected}
      className={`history-row ${selected ? "selected" : ""}`}
      data-session-id={session.id}
      onClick={onSelect}
      onContextMenu={onContextMenu}
      role="option"
      type="button"
    >
      <div className="history-row-main">
        <strong>{session.title}</strong>
        <span>{formatDate(session.startedAt)}</span>
      </div>
      <div className="history-row-meta">
        <StatusBadge status={session.status} />
        <span>{inputKindLabel(session.inputKind)}</span>
        <span>{formatDuration(session.durationMs)}</span>
      </div>
      {snippet && <p className="history-snippet">{snippet}</p>}
    </button>
  );
}

function getSnippet(session: SessionEntity, query: string): string | undefined {
  if (!query.trim()) {
    return session.snippet;
  }

  const segment = session.segments.find(({ text }) =>
    text.toLocaleLowerCase("ja-JP").includes(query.trim().toLocaleLowerCase("ja-JP")),
  );

  return segment?.text;
}
