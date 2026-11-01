import { writeText } from "@tauri-apps/plugin-clipboard-manager";

import { commands, events, type LiveSource } from "../generated/bindings";
import { messageFromUnknownError } from "../shared/errorMessage";
import {
  mapSummary,
  mapDetail,
  mapModel,
  mapQueue,
  mapSnapshot,
  mapEvent,
  historyInput,
} from "./nativeContract";

import type {
  ApplicationEvent,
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
  SessionSummary,
} from "../shared/types";
import type { RecoGateway, StartSessionInput } from "./gateway";

async function currentSession(sessionId: string): Promise<SessionSummary> {
  return mapSummary(
    await commands.historyGet({
      expectedRowVersion: null,
      segmentLimit: 1,
      segmentOffset: 0,
      sessionId,
    }),
  );
}

let modelListRequest: Promise<ModelList> | undefined = undefined;

async function nativeCommand<T>(request: Promise<T>): Promise<T> {
  try {
    return await request;
  } catch (error: unknown) {
    if (error instanceof Error) {
      throw error;
    }

    throw new Error(messageFromUnknownError(error, "Native application command failed."));
  }
}

export const nativeGateway: RecoGateway = {
  async addFiles(language: string | null): Promise<{ canceled: boolean; queue: QueueSnapshot }> {
    const result = await commands.queueAddFiles({ language });

    return { canceled: result.canceled, queue: mapQueue(result.queue) };
  },

  async cancelExport(operationId: string): Promise<void> {
    await commands.exportCancel({ operationId });
  },

  async clearQueue(revision: string): Promise<QueueSnapshot> {
    return mapQueue(await commands.queueClear({ expectedRevision: revision }));
  },

  async copySessions(sessionIds: string[], format: ExportFormat): Promise<void> {
    await writeText(await this.renderSessions(sessionIds, format));
  },

  async deleteSessions(sessionIds: string[]): Promise<void> {
    const sessions = await Promise.all(sessionIds.map(currentSession));

    await commands.historyDelete({
      sessions: sessions.map(({ id, rowVersion }) => ({
        expectedRowVersion: rowVersion,
        sessionId: id,
      })),
    });
  },

  async exportSessions(
    sessionIds: string[],
    format: ExportFormat,
    _sessionTitle: string,
  ): Promise<ExportResult> {
    const result = await commands.exportStart({ format, sessionIds });

    return {
      canceled: result.canceled,
      completed: false,
      operationId: result.operationId ?? undefined,
    };
  },

  async getModelState(): Promise<ModelState> {
    return mapModel((await commands.appGetSnapshot()).model);
  },

  async getQueueState(): Promise<QueueSnapshot> {
    return mapQueue(await commands.queueGet());
  },

  async getSession(sessionId: string): Promise<SessionDetail> {
    const first = await commands.historyGet({
      expectedRowVersion: null,
      segmentLimit: 500,
      segmentOffset: 0,
      sessionId,
    });
    const segments = [...first.segments];
    let nextOffset = first.nextSegmentOffset;

    while (nextOffset !== null) {
      const page = await commands.historyGet({
        expectedRowVersion: first.rowVersion,
        segmentLimit: 500,
        segmentOffset: nextOffset,
        sessionId,
      });

      segments.push(...page.segments);
      nextOffset = page.nextSegmentOffset;
    }

    return mapDetail({ ...first, nextSegmentOffset: null, segments });
  },

  async getSnapshot(): Promise<EngineSnapshot> {
    return mapSnapshot(await commands.appGetSnapshot());
  },

  async listAudioInputs(): Promise<AudioInput[]> {
    return commands.audioListInputs();
  },

  async listHistory(query: HistoryQuery = {}): Promise<HistoryPage> {
    const result = await commands.historyQuery(historyInput(query));

    return { items: result.items.map(mapSummary), nextCursor: result.nextCursor ?? undefined };
  },

  async listModels(): Promise<ModelList> {
    if (modelListRequest === undefined) {
      modelListRequest = nativeCommand(commands.modelList())
        .then((result) => ({ models: result.models, state: mapModel(result.state) }))
        .finally(() => {
          modelListRequest = undefined;
        });
    }

    return modelListRequest;
  },

  async onApplicationEvent(handler: (event: ApplicationEvent) => void): Promise<() => void> {
    return events.appEvent.listen(({ payload }) => handler(mapEvent(payload)));
  },

  async pauseQueue(): Promise<QueueSnapshot> {
    return mapQueue(await commands.queuePause());
  },

  async pauseSession(sessionId: string): Promise<void> {
    const session = await currentSession(sessionId);

    await commands.sessionPause({ expectedRowVersion: session.rowVersion, sessionId });
  },

  async removeQueueItem(itemId: string, revision: string): Promise<QueueSnapshot> {
    return mapQueue(await commands.queueRemove({ expectedRevision: revision, itemId }));
  },

  async renameSession(
    sessionId: string,
    title: string,
  ): Promise<{ rowVersion: string; sessionId: string; title: string }> {
    const session = await currentSession(sessionId);
    const renamed = await commands.historyRename({
      expectedRowVersion: session.rowVersion,
      sessionId,
      title,
    });

    return { rowVersion: renamed.rowVersion, sessionId: renamed.id, title: renamed.title };
  },

  async renderSessions(sessionIds: string[], format: ExportFormat): Promise<string> {
    return commands.historyRender({ format, sessionIds });
  },

  async reorderQueue(revision: string, itemIds: string[]): Promise<QueueSnapshot> {
    return mapQueue(await commands.queueReorder({ expectedRevision: revision, itemIds }));
  },

  async resolveClose(resolution: "cancel" | "stopAndQuit" | "forceQuit"): Promise<void> {
    await commands.hostResolveClose(resolution);
  },

  async resumeSession(sessionId: string): Promise<void> {
    const session = await currentSession(sessionId);

    await commands.sessionResume({ expectedRowVersion: session.rowVersion, sessionId });
  },

  async searchHistory(query: HistoryQuery): Promise<HistoryPage> {
    return this.listHistory(query);
  },

  async selectModel(model: ModelReference): Promise<ModelState> {
    return mapModel(await nativeCommand(commands.modelSelect(model)));
  },

  async startQueue(language: string | null, revision: string): Promise<QueueSnapshot> {
    return mapQueue(await commands.queueStart({ expectedRevision: revision, language }));
  },

  async startSession(input: StartSessionInput): Promise<SessionDetail> {
    if (input.inputKind === "file") {
      throw new Error("Files must be added through the queue");
    }

    let source: LiveSource = { type: "systemAudio" };

    if (input.inputKind === "microphone") {
      source = { deviceId: input.deviceId ?? null, type: "microphone" };
    }

    return mapDetail(
      await commands.sessionStart({
        language: input.language,
        source,
        title: input.inputName ?? null,
      }),
    );
  },

  async stopSession(sessionId: string): Promise<void> {
    const session = await currentSession(sessionId);

    await commands.sessionStop({ expectedRowVersion: session.rowVersion, sessionId });
  },
};
