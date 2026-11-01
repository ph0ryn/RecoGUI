import type {
  ApplicationEvent,
  AudioInput,
  EngineSnapshot,
  ExportFormat,
  ExportResult,
  HistoryPage,
  HistoryQuery,
  InputKind,
  ModelList,
  ModelReference,
  ModelState,
  QueueSnapshot,
  SessionDetail,
} from "../shared/types";

export interface StartSessionInput {
  deviceId?: string;
  inputKind: InputKind;
  inputName?: string;
  language: string | null;
}

/** The application-facing boundary; transport details belong to its adapters. */
export interface RecoGateway {
  addFiles: (language: string | null) => Promise<{ canceled: boolean; queue: QueueSnapshot }>;
  cancelExport: (operationId: string) => Promise<void>;
  clearQueue: (revision: string) => Promise<QueueSnapshot>;
  copySessions: (sessionIds: string[], format: ExportFormat) => Promise<void>;
  deleteSessions: (sessionIds: string[]) => Promise<void>;
  exportSessions: (
    sessionIds: string[],
    format: ExportFormat,
    sessionTitle: string,
  ) => Promise<ExportResult>;
  getModelState: () => Promise<ModelState>;
  getQueueState: () => Promise<QueueSnapshot>;
  getSession: (sessionId: string) => Promise<SessionDetail>;
  getSnapshot: () => Promise<EngineSnapshot>;
  listAudioInputs: () => Promise<AudioInput[]>;
  listHistory: (query?: HistoryQuery) => Promise<HistoryPage>;
  listModels: () => Promise<ModelList>;
  onApplicationEvent: (handler: (event: ApplicationEvent) => void) => Promise<() => void>;
  pauseQueue: () => Promise<QueueSnapshot>;
  pauseSession: (sessionId: string) => Promise<void>;
  removeQueueItem: (itemId: string, revision: string) => Promise<QueueSnapshot>;
  renameSession: (
    sessionId: string,
    title: string,
  ) => Promise<{ rowVersion: string; sessionId: string; title: string }>;
  renderSessions: (sessionIds: string[], format: ExportFormat) => Promise<string>;
  reorderQueue: (revision: string, itemIds: string[]) => Promise<QueueSnapshot>;
  resolveClose: (resolution: "cancel" | "stopAndQuit" | "forceQuit") => Promise<void>;
  resumeSession: (sessionId: string) => Promise<void>;
  searchHistory: (query: HistoryQuery) => Promise<HistoryPage>;
  selectModel: (model: ModelReference) => Promise<ModelState>;
  startQueue: (language: string | null, revision: string) => Promise<QueueSnapshot>;
  startSession: (input: StartSessionInput) => Promise<SessionDetail>;
  stopSession: (sessionId: string) => Promise<void>;
}
