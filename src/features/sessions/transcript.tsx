/* oxlint-disable no-ternary, no-nested-ternary */
import { memo } from "react";

import { type SessionEntity } from "../../sessionState";
import { type TranscriptSegment } from "../../types";
import { canResumeSession, isLiveInput } from "./policies";
import { formatTimestamp, statusLabels } from "./presentation";

interface TranscriptProps {
  autoFollow: boolean;
  detailQuery: string;
  scrollRef: React.RefObject<HTMLDivElement | null>;
  session: SessionEntity;
  onAutoFollowChange: (value: boolean) => void;
}

function TranscriptContent({
  autoFollow,
  detailQuery,
  onAutoFollowChange,
  scrollRef,
  session,
}: TranscriptProps) {
  const normalizedQuery = detailQuery.trim().toLocaleLowerCase("ja-JP");
  const segments = normalizedQuery
    ? session.segments.filter(({ text }) =>
        text.toLocaleLowerCase("ja-JP").includes(normalizedQuery),
      )
    : session.segments;
  const preparationMessage =
    session.status === "preparing"
      ? isLiveInput(session.inputKind)
        ? "録音中です。モデルを読み込んでいます…"
        : "モデルを読み込んでいます…"
      : isLiveInput(session.inputKind) &&
          (session.status === "pausing" || session.status === "stopping")
        ? "録音を停止しています。文字起こしの完了を待っています…"
        : undefined;

  function handleScroll(): void {
    const element = scrollRef.current;

    if (!element || session.status !== "running") {
      return;
    }

    const isNearBottom = element.scrollHeight - element.scrollTop - element.clientHeight <= 80;

    onAutoFollowChange(isNearBottom);
  }

  return (
    <div className="transcript-scroll" onScroll={handleScroll} ref={scrollRef}>
      <article className="transcript" aria-label="文字起こし本文">
        {preparationMessage && <p role="status">{preparationMessage}</p>}
        {session.errorMessage && (
          <div className="error-banner" role="alert">
            <strong>{statusLabels[session.status]}</strong>
            <p>{session.errorMessage}</p>
            <small>
              {session.status === "failed" && canResumeSession(session)
                ? "保存済みの続きから再試行できます。"
                : session.status === "failed" && isLiveInput(session.inputKind)
                  ? "録音は再開できません。保存済みの内容は閲覧・Exportできます。"
                  : "保存済みの内容は閲覧・Exportできます。"}
            </small>
          </div>
        )}
        {detailQuery && <p className="search-summary">{segments.length}件の一致</p>}
        {segments.length ? (
          segments.map((segment) => (
            <TranscriptSegmentView key={segment.id} query={detailQuery} segment={segment} />
          ))
        ) : preparationMessage && !detailQuery ? null : (
          <div className="empty-transcript">
            <span aria-hidden="true">{detailQuery ? "⌕" : "◌"}</span>
            <p>
              {detailQuery
                ? "一致する発言はありません"
                : session.status === "running"
                  ? "最初の発言を待っています…"
                  : "保存された発言はありません"}
            </p>
          </div>
        )}
      </article>
      {!autoFollow && session.status === "running" && (
        <button
          className="jump-latest"
          onClick={() => {
            onAutoFollowChange(true);

            scrollRef.current?.scrollTo({
              behavior: "auto",
              top: scrollRef.current.scrollHeight,
            });
          }}
          type="button"
        >
          ↓ 最新位置へ
        </button>
      )}
    </div>
  );
}

export const Transcript = memo(TranscriptContent);

const TranscriptSegmentView = memo(
  ({ query, segment }: { query: string; segment: TranscriptSegment }) => (
    <section className="segment" id={`segment-${segment.id}`}>
      <time dateTime={`PT${Math.floor(segment.startMs / 1_000)}S`}>
        {formatTimestamp(segment.startMs)}
      </time>
      <p>{highlightText(segment.text, query)}</p>
    </section>
  ),
);

function highlightText(text: string, query: string): React.ReactNode {
  const normalized = query.trim();

  if (!normalized) {
    return text;
  }

  const index = text.toLocaleLowerCase("ja-JP").indexOf(normalized.toLocaleLowerCase("ja-JP"));

  if (index < 0) {
    return text;
  }

  return (
    <>
      {text.slice(0, index)}
      <mark>{text.slice(index, index + normalized.length)}</mark>
      {text.slice(index + normalized.length)}
    </>
  );
}
