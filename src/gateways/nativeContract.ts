import type {
  AppEvent,
  AppSnapshot,
  ModelState as ContractModelState,
  QueueSnapshot as ContractQueueSnapshot,
  SessionDetail as ContractSessionDetail,
  SessionSummary as ContractSessionSummary,
  TranscriptSegment as ContractTranscriptSegment,
} from "../generated/bindings";
import type {
  ApplicationEvent,
  EngineSnapshot,
  HistoryQuery,
  InputKind,
  ModelState,
  QueueSnapshot,
  SessionDetail,
  SessionStatus,
  SessionSummary,
  TranscriptSegment,
} from "../shared/types";

function mapSegment(sessionId: string, value: ContractTranscriptSegment): TranscriptSegment {
  return {
    endMs: value.endMs ?? 0,
    id: `${sessionId}:${value.index}`,
    language: value.language,
    sequence: value.index,
    startMs: value.startMs ?? 0,
    text: value.text,
  };
}

function language(value: ContractSessionSummary): string {
  if (value.requestedLanguage) {
    return value.requestedLanguage;
  }

  if (value.detectedLanguages.length === 0) {
    return "自動";
  }

  return `自動 (${value.detectedLanguages.join(", ")})`;
}

export function mapSummary(value: ContractSessionSummary): SessionSummary {
  return {
    characterCount: value.characterCount,
    durationMs: value.durationMs ?? 0,
    endedAt: value.endedAt ?? undefined,
    errorCode: value.error?.code,
    errorMessage: value.error?.message,
    id: value.id,
    inputKind: value.inputKind,
    inputName: value.inputName,
    language: language(value),
    model: value.model.repoId,
    rowVersion: value.rowVersion,
    segmentCount: value.segmentCount,
    snippet: value.snippet ?? undefined,
    startedAt: value.startedAt,
    status: value.status,
    title: value.title,
  };
}

export function mapDetail(value: ContractSessionDetail): SessionDetail {
  return {
    ...mapSummary(value),
    segments: value.segments.map((segment) => mapSegment(value.id, segment)),
    segmentsLoaded: true,
  };
}

export function mapModel(value: ContractModelState): ModelState {
  return {
    errorCode: value.error?.code,
    errorMessage: value.error?.message,
    selected: value.selected,
    status: value.status,
  };
}

export function mapQueue(value: ContractQueueSnapshot): QueueSnapshot {
  return {
    autoAdvanceEnabled: value.autoAdvanceEnabled,
    items: value.items.map((item) => ({
      addedAt: item.addedAt,
      displayName: item.displayName,
      errorCode: item.error?.code,
      errorMessage: item.error?.message,
      id: item.id,
      status: item.status,
      updatedAt: item.updatedAt,
    })),
    revision: value.revision,
  };
}

export function mapSnapshot(value: AppSnapshot): EngineSnapshot {
  const history = value.history.items.map(mapSummary);
  let active: SessionSummary | SessionDetail | undefined = undefined;

  if (value.activeSession !== null) {
    if (value.activeSession.nextSegmentOffset === null) {
      active = mapDetail(value.activeSession);
    } else {
      active = mapSummary(value.activeSession);
    }
  }

  const sessions: (SessionSummary | SessionDetail)[] = [...history];

  if (active) {
    const index = sessions.findIndex(({ id }) => id === active.id);

    if (index === -1) {
      sessions.unshift(active);
    } else {
      sessions[index] = active;
    }
  }

  return {
    activeSessionId: active?.id,
    model: mapModel(value.model),
    nextCursor: value.history.nextCursor ?? undefined,
    queue: mapQueue(value.queue),
    sequence: value.sequence,
    sessions,
  };
}

export function mapEvent(event: AppEvent): ApplicationEvent {
  switch (event.type) {
    case "session.upserted":
      return { sequence: event.sequence, session: mapSummary(event.session), type: event.type };
    case "segment.committed":
      return {
        receipt: {
          characters: event.characterCount,
          mediaDurationMs: event.durationMs ?? 0,
          recognizedSegments: event.recognizedSegmentCount,
          rowVersion: event.rowVersion,
          segment: mapSegment(event.sessionId, event.segment),
          sessionId: event.sessionId,
          totalSegments: event.segmentCount,
        },
        sequence: event.sequence,
        type: event.type,
      };
    case "session.progress":
      return {
        processedAudioMs: event.processedAudioMs ?? 0,
        sequence: event.sequence,
        sessionId: event.sessionId,
        totalAudioMs: event.totalAudioMs ?? undefined,
        type: event.type,
      };
    case "sessions.deleted":
      return { sequence: event.sequence, sessionIds: event.sessionIds, type: event.type };
    case "queue.changed":
      return { queue: mapQueue(event.queue), sequence: event.sequence, type: event.type };
    case "model.changed":
      return { model: mapModel(event.model), sequence: event.sequence, type: event.type };
    case "export.progress":
      return {
        completedItems: event.progress.completedItems,
        operationId: event.progress.operationId,
        sequence: event.sequence,
        totalItems: event.progress.totalItems,
        type: event.type,
      };
    case "export.finished":
      return {
        canceled: event.result.canceled,
        failedSessionIds: event.result.failures.map(({ sessionId }) => sessionId).filter(Boolean),
        operationId: event.result.operationId,
        sequence: event.sequence,
        type: event.type,
      };
    case "close.confirmationRequired":
      return {
        sequence: event.sequence,
        sessionId: event.activeSessionId ?? undefined,
        type: event.type,
      };
    case "close.forceRequired":
      return {
        error: event.error.message,
        sequence: event.sequence,
        sessionId: event.activeSessionId ?? undefined,
        type: event.type,
      };
    case "notification.error":
      return { message: event.error.message, sequence: event.sequence, type: event.type };
  }
}

export function historyInput(query: HistoryQuery) {
  const inputKinds: InputKind[] = [];

  if (query.inputKind) {
    inputKinds.push(query.inputKind);
  }

  const statuses: SessionStatus[] = [];

  if (query.status) {
    statuses.push(query.status);
  }

  return {
    cursor: query.cursor ?? null,
    inputKinds,
    limit: query.limit ?? 50,
    query: query.query?.trim() || null,
    sort: query.sort ?? "newest",
    statuses,
  };
}
