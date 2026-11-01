/* oxlint-disable no-ternary, no-nested-ternary */
import { type SessionEntity } from "../../sessionState";
import { canResumeSession, deletableStatuses, isLiveInput, pausableStatuses } from "./policies";

interface SessionHeaderProps {
  detailQuery: string;
  disabled: boolean;
  hasActiveSession: boolean;
  isActiveSession: boolean;
  session: SessionEntity;
  onDelete: () => void;
  onExport: () => void;
  onPause: () => void;
  onQueryChange: (value: string) => void;
  onResume: () => void;
  onStop: () => void;
  progress?: number;
  queueIsRunning: boolean;
}

export function SessionHeader({
  detailQuery,
  disabled,
  hasActiveSession,
  isActiveSession,
  onDelete,
  onExport,
  onPause,
  onQueryChange,
  onResume,
  onStop,
  progress,
  queueIsRunning,
  session,
}: SessionHeaderProps) {
  const liveSessionCanStop =
    isLiveInput(session.inputKind) &&
    (isActiveSession || session.status === "paused") &&
    ["preparing", "running", "pausing", "paused", "stopping"].includes(session.status);
  const resumable = canResumeSession(session);
  const pausable = isActiveSession && pausableStatuses.includes(session.status);

  return (
    <header className="session-header">
      <div className="session-title-row">
        <div>
          <h1>{session.title}</h1>
        </div>
        <div className="header-actions">
          {(pausable || resumable) && (
            <>
              {resumable ? (
                <button
                  aria-label={
                    session.status === "failed" ? "文字起こしを再試行" : "文字起こしを再開"
                  }
                  className="icon-button pause-resume-button session-control-button"
                  disabled={disabled || hasActiveSession || queueIsRunning}
                  onClick={onResume}
                  title={
                    session.status === "failed" ? "保存済みの続きから再試行" : "文字起こしを再開"
                  }
                  type="button"
                >
                  <svg aria-hidden="true" viewBox="0 0 16 16">
                    <path d="m5 3.5 7 4.5-7 4.5z" />
                  </svg>
                </button>
              ) : (
                <button
                  aria-label="文字起こしを一時停止"
                  className="icon-button pause-resume-button session-control-button"
                  disabled={disabled || session.status === "pausing"}
                  onClick={onPause}
                  title="文字起こしを一時停止"
                  type="button"
                >
                  <svg aria-hidden="true" viewBox="0 0 16 16">
                    <path d="M5.5 4v8M10.5 4v8" />
                  </svg>
                </button>
              )}
            </>
          )}
          {liveSessionCanStop && (
            <button
              aria-label="録音を完了"
              className="icon-button session-control-button stop-session-button"
              disabled={disabled || session.status === "pausing" || session.status === "stopping"}
              onClick={onStop}
              title="録音を完了"
              type="button"
            >
              <svg aria-hidden="true" viewBox="0 0 16 16">
                <path d="M4 4h8v8H4z" />
              </svg>
            </button>
          )}
          {(pausable || resumable || liveSessionCanStop) && (
            <span aria-hidden="true" className="header-action-spacer" />
          )}
          <button className="secondary-button export-button" onClick={onExport} type="button">
            <span aria-hidden="true" className="export-icon">
              ⇧
            </span>
            Export
          </button>
          <button
            aria-label="完全に削除"
            className="icon-button delete-icon-button"
            disabled={!deletableStatuses.includes(session.status)}
            onClick={onDelete}
            title="完全に削除"
            type="button"
          >
            <svg aria-hidden="true" viewBox="0 0 16 16">
              <path d="M3.5 4.5h9M6 4.5v-2h4v2m1.5 0-.5 9H5l-.5-9M7 7v4m2-4v4" />
            </svg>
          </button>
        </div>
      </div>
      <div className="session-metadata">
        <span>{session.language}</span>
        <span>{session.model}</span>
        <span>{session.segmentCount}セグメント</span>
        {session.inputKind === "file" && progress !== undefined && (
          <span>
            {session.status === "completed" ? 100 : Math.min(99, Math.round(progress * 100))}%
          </span>
        )}
      </div>
      <label className="detail-search">
        <span aria-hidden="true">
          <svg viewBox="0 0 16 16">
            <circle cx="6.75" cy="6.75" r="3.75" />
            <path d="m9.5 9.5 3.5 3.5" />
          </svg>
        </span>
        <span className="sr-only">この文字起こし内を検索</span>
        <input
          onChange={(event) => onQueryChange(event.target.value)}
          placeholder="本文を検索"
          type="search"
          value={detailQuery}
        />
      </label>
    </header>
  );
}
