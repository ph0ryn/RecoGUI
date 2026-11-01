import { demoSnapshot } from "../demo/snapshot";

import type {
  AudioInput,
  EngineSnapshot,
  ExportFormat,
  ExportResult,
  HistoryPage,
  HistoryQuery,
  ModelList,
  ModelReference,
  ModelState,
  QueueSnapshot,
  SessionDetail,
} from "../shared/types";
import type { RecoGateway, StartSessionInput } from "./gateway";

const demoQueueSnapshot: QueueSnapshot = {
  autoAdvanceEnabled: false,
  items: [],
  revision: "0",
};

export const demoGateway: RecoGateway = {
  async addFiles(): Promise<{ canceled: boolean; queue: QueueSnapshot }> {
    demoQueueSnapshot.items.push({
      addedAt: new Date().toISOString(),
      displayName: "選択した音声.wav",
      id: crypto.randomUUID(),
      status: "pending",
      updatedAt: new Date().toISOString(),
    });

    demoQueueSnapshot.revision = incrementDemoRevision(demoQueueSnapshot.revision);

    return { canceled: false, queue: structuredClone(demoQueueSnapshot) };
  },

  async cancelExport(): Promise<void> {
    return undefined;
  },

  async clearQueue(): Promise<QueueSnapshot> {
    demoQueueSnapshot.items = [];
    demoQueueSnapshot.revision = incrementDemoRevision(demoQueueSnapshot.revision);

    return structuredClone(demoQueueSnapshot);
  },

  async copySessions(sessionIds: string[], format: ExportFormat): Promise<void> {
    await navigator.clipboard.writeText(await this.renderSessions(sessionIds, format));
  },

  async deleteSessions(): Promise<void> {
    return undefined;
  },

  async exportSessions(): Promise<ExportResult> {
    return { canceled: false, completed: true, operationId: crypto.randomUUID() };
  },

  async getModelState(): Promise<ModelState> {
    return structuredClone(demoSnapshot.model);
  },

  async getQueueState(): Promise<QueueSnapshot> {
    return structuredClone(demoQueueSnapshot);
  },

  async getSession(sessionId: string): Promise<SessionDetail> {
    const session = demoSnapshot.sessions.find(({ id }) => id === sessionId);

    if (!session || !("segments" in session)) {
      throw new Error(`Unknown session: ${sessionId}`);
    }

    return structuredClone(session);
  },

  async getSnapshot(): Promise<EngineSnapshot> {
    return { ...structuredClone(demoSnapshot), sequence: "0" };
  },

  async listAudioInputs(): Promise<AudioInput[]> {
    return [
      { channels: 1, id: "default", isDefault: true, name: "MacBookのマイク" },
      { channels: 2, id: "external", isDefault: false, name: "外部マイク" },
    ];
  },

  async listHistory(query: HistoryQuery = {}): Promise<HistoryPage> {
    const term = query.query?.trim().toLocaleLowerCase("ja-JP") ?? "";
    const items = structuredClone(demoSnapshot.sessions).filter((session) => {
      if (query.status && session.status !== query.status) {
        return false;
      }

      if (query.inputKind && session.inputKind !== query.inputKind) {
        return false;
      }

      const text = [session.title, session.snippet];

      if ("segments" in session) {
        text.push(...session.segments.map((segment) => segment.text));
      }

      return text.join("\n").toLocaleLowerCase("ja-JP").includes(term);
    });

    items.sort((left, right) => {
      if (query.sort === "longest" && left.durationMs !== right.durationMs) {
        return right.durationMs - left.durationMs;
      }

      const order =
        left.startedAt.localeCompare(right.startedAt) || left.id.localeCompare(right.id);

      if (query.sort === "oldest") {
        return order;
      }

      return -order;
    });

    const offset = Number(query.cursor ?? "0");
    const limit = query.limit ?? 50;

    if (!Number.isSafeInteger(offset) || offset < 0 || !Number.isSafeInteger(limit) || limit < 1) {
      throw new Error("Invalid demo history page");
    }

    const page: HistoryPage = { items: items.slice(offset, offset + limit) };

    if (offset + limit < items.length) {
      page.nextCursor = String(offset + limit);
    }

    return page;
  },

  async listModels(): Promise<ModelList> {
    return { models: [], state: structuredClone(demoSnapshot.model) };
  },

  async onApplicationEvent(): Promise<() => void> {
    return () => undefined;
  },

  async pauseQueue(): Promise<QueueSnapshot> {
    demoQueueSnapshot.autoAdvanceEnabled = false;

    return structuredClone(demoQueueSnapshot);
  },

  async pauseSession(): Promise<void> {
    return undefined;
  },

  async removeQueueItem(): Promise<QueueSnapshot> {
    return structuredClone(demoQueueSnapshot);
  },

  async renameSession(
    sessionId: string,
    title: string,
  ): Promise<{ rowVersion: string; sessionId: string; title: string }> {
    return { rowVersion: "1", sessionId, title: title.trim() };
  },

  async renderSessions(): Promise<string> {
    return "";
  },

  async reorderQueue(): Promise<QueueSnapshot> {
    return structuredClone(demoQueueSnapshot);
  },

  async resolveClose(): Promise<void> {
    return undefined;
  },

  async resumeSession(): Promise<void> {
    return undefined;
  },

  async searchHistory(query: HistoryQuery): Promise<HistoryPage> {
    return this.listHistory(query);
  },

  async selectModel(model: ModelReference): Promise<ModelState> {
    return { selected: model, status: "ready" };
  },

  async startQueue(): Promise<QueueSnapshot> {
    return structuredClone(demoQueueSnapshot);
  },

  async startSession(input: StartSessionInput): Promise<SessionDetail> {
    if (input.inputKind === "file") {
      throw new Error("Files must be added through the queue");
    }

    throw new Error("Live recording requires the Tauri runtime");
  },

  async stopSession(): Promise<void> {
    return undefined;
  },
};

function incrementDemoRevision(value: string): string {
  return (BigInt(value) + 1n).toString();
}
