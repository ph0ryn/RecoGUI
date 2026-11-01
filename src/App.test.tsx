// @vitest-environment jsdom
/* oxlint-disable no-ternary, curly, @stylistic/padding-line-between-statements */
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vite-plus/test";

import App from "./App";
import { demoSnapshot } from "./demo/snapshot";

import type { ApplicationEvent } from "./shared/types";

const scrollToMock = vi.fn();
const bridgeMocks = vi.hoisted(() => ({
  addFiles: vi.fn(),
  cancelExport: vi.fn(),
  clearQueue: vi.fn(),
  copySessions: vi.fn(),
  deleteSessions: vi.fn(),
  eventHandler: undefined as ((event: ApplicationEvent) => void) | undefined,
  exportSessions: vi.fn().mockResolvedValue({ canceled: false, completed: true }),
  getModelState: vi.fn(),
  getQueueState: vi.fn(),
  getSession: vi.fn(),
  getSnapshot: vi.fn(),
  listAudioInputs: vi
    .fn()
    .mockResolvedValue([{ channels: 1, id: "7", isDefault: true, name: "テストマイク" }]),
  listHistory: vi.fn(),
  listModels: vi.fn(),
  onApplicationEvent: vi.fn(),
  pauseQueue: vi.fn(),
  pauseSession: vi.fn(),
  removeQueueItem: vi.fn(),
  renameSession: vi.fn(),
  reorderQueue: vi.fn(),
  resolveClose: vi.fn(),
  resumeSession: vi.fn(),
  searchHistory: vi.fn(),
  selectModel: vi.fn(),
  startQueue: vi.fn(),
  startSession: vi.fn(),
  stopSession: vi.fn(),
}));

vi.mock("./gateways/recoGateway", () => ({
  recoBridge: bridgeMocks,
}));

beforeAll(() => {
  const values = new Map<string, string>();
  const storage: Storage = {
    clear: () => values.clear(),
    getItem: (key) => values.get(key) ?? null,
    key: (index) => [...values.keys()][index] ?? null,
    get length() {
      return values.size;
    },
    removeItem: (key) => values.delete(key),
    setItem: (key, value) => values.set(key, value),
  };

  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: storage });
  HTMLDialogElement.prototype.showModal = vi.fn(function showModal(this: HTMLDialogElement) {
    this.open = true;
  });
  HTMLDialogElement.prototype.close = vi.fn(function close(this: HTMLDialogElement) {
    this.open = false;
  });
  Element.prototype.scrollTo = scrollToMock;
});

beforeEach(() => {
  localStorage.clear();
  bridgeMocks.getSession.mockImplementation((sessionId: string) => {
    const session = demoSnapshot.sessions.find(({ id }) => id === sessionId) ?? {
      ...demoSnapshot.sessions[0],
      id: sessionId,
      segments: [],
      segmentsLoaded: true,
      status: "preparing" as const,
      title: "新しい録音",
    };

    return Promise.resolve(structuredClone(session));
  });
  bridgeMocks.getSnapshot.mockResolvedValue(structuredClone(demoSnapshot));
  bridgeMocks.getModelState.mockResolvedValue(structuredClone(demoSnapshot.model));
  bridgeMocks.listModels.mockResolvedValue({
    models: [
      {
        fileName: "Qwen3-ASR-0.6B-Q8_0.gguf",
        lastModified: "2 months ago",
        refs: ["main"],
        repoId: "ggml-org/Qwen3-ASR-0.6B-GGUF",
        revision: "7c70d18cb650655d32eafb952a74a49c6a3caad0",
        size: "2.5G",
        supportedLanguages: ["Japanese", "English"],
      },
      {
        lastModified: "1 month ago",
        refs: [],
        repoId: "owner/another-model",
        revision: "another-revision",
        size: "1.0G",
        supportedLanguages: ["English"],
      },
    ],
    state: structuredClone(demoSnapshot.model),
  });
  bridgeMocks.selectModel.mockResolvedValue(structuredClone(demoSnapshot.model));
  const queue = { autoAdvanceEnabled: false, items: [], revision: "0" };

  bridgeMocks.getQueueState.mockResolvedValue(structuredClone(queue));
  bridgeMocks.addFiles.mockResolvedValue({
    canceled: false,
    queue: { autoAdvanceEnabled: true, items: [], revision: "1" },
  });
  bridgeMocks.startQueue.mockResolvedValue({
    autoAdvanceEnabled: true,
    items: [],
    revision: "2",
  });
  bridgeMocks.pauseQueue.mockResolvedValue(structuredClone(queue));
  bridgeMocks.clearQueue.mockResolvedValue(structuredClone(queue));
  bridgeMocks.removeQueueItem.mockResolvedValue(structuredClone(queue));
  bridgeMocks.reorderQueue.mockResolvedValue(structuredClone(queue));
  bridgeMocks.listHistory.mockResolvedValue({ items: structuredClone(demoSnapshot.sessions) });
  bridgeMocks.searchHistory.mockResolvedValue({ items: structuredClone(demoSnapshot.sessions) });
  bridgeMocks.onApplicationEvent.mockImplementation(
    (handler: (event: ApplicationEvent) => void) => {
      bridgeMocks.eventHandler = handler;

      return Promise.resolve(() => undefined);
    },
  );
  bridgeMocks.deleteSessions.mockClear();
  bridgeMocks.copySessions.mockClear();
  bridgeMocks.exportSessions.mockClear();
  bridgeMocks.pauseSession.mockClear();
  bridgeMocks.pauseQueue.mockClear();
  bridgeMocks.resumeSession.mockClear();
  bridgeMocks.startSession.mockReset();
  bridgeMocks.startSession.mockResolvedValue({
    ...structuredClone(demoSnapshot.sessions[0]),
    id: "new-session",
    status: "running",
    title: "新しい録音",
  });
  bridgeMocks.stopSession.mockClear();
  bridgeMocks.renameSession.mockImplementation((sessionId: string, title: string) =>
    Promise.resolve({ rowVersion: "7", sessionId, title }),
  );
  bridgeMocks.addFiles.mockClear();
  scrollToMock.mockClear();
});

afterEach(() => {
  cleanup();
});

async function renderLoadedApp() {
  render(<App />);
  await screen.findByRole("heading", { name: "新しい録音" });
}

function useInactiveSnapshot() {
  bridgeMocks.getSnapshot.mockResolvedValue({
    ...structuredClone(demoSnapshot),
    activeSessionId: undefined,
    sessions: structuredClone(demoSnapshot.sessions).map((session) =>
      session.id === "session-live" ? { ...session, status: "paused" as const } : session,
    ),
  });
}

describe("RecoGUI", () => {
  it("shows another interface's running transcript without its pause controls", async () => {
    const external = {
      ...structuredClone(demoSnapshot.sessions[0]),
      id: "cli-session",
      inputKind: "file" as const,
      status: "running" as const,
      title: "CLI transcription",
    };
    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      activeSessionId: undefined,
      sessions: [external],
    });
    bridgeMocks.getSession.mockResolvedValue(external);
    render(<App />);
    await screen.findByRole("heading", { name: "CLI transcription" });
    expect(screen.queryByRole("button", { name: "文字起こしを一時停止" })).not.toBeInTheDocument();
  });

  it("does not claim an external session when its transcript detail is loaded", async () => {
    const original = demoSnapshot.sessions[0];

    if (!("segments" in original)) throw new Error("Expected a detail fixture");
    const external = {
      ...structuredClone(original),
      id: "cli-detail-session",
      inputKind: "file" as const,
      status: "running" as const,
      title: "CLI detail transcription",
    };
    const { segments, segmentsLoaded, ...summary } = external;

    expect(segmentsLoaded).toBe(true);

    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      activeSessionId: undefined,
      sessions: [summary],
    });
    bridgeMocks.getSession.mockResolvedValue(external);
    render(<App />);
    await waitFor(() => expect(bridgeMocks.getSession).toHaveBeenCalledWith(external.id));
    await screen.findByText(segments[0].text);
    expect(screen.queryByRole("button", { name: "文字起こしを一時停止" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /新規文字起こし/ })).toBeEnabled();
  });

  it("shows the application while the engine is starting", async () => {
    let resolveSnapshot: (value: typeof demoSnapshot) => void = () => undefined;

    bridgeMocks.getSnapshot.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveSnapshot = resolve;
        }),
    );

    render(<App />);

    expect(screen.getByText("ENGINE STARTING")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "エンジンを準備しています" })).toBeInTheDocument();
    expect(screen.getByText("初回起動時は依存関係の準備に時間がかかります。")).toBeInTheDocument();

    await waitFor(() => expect(bridgeMocks.getSnapshot).toHaveBeenCalled());
    resolveSnapshot(structuredClone(demoSnapshot));

    expect(await screen.findByText("ENGINE READY")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "新しい録音" })).toBeInTheDocument();
  });

  it("focuses transcript and history search with their shortcuts", async () => {
    await renderLoadedApp();

    fireEvent.keyDown(window, { key: "f", metaKey: true });
    expect(screen.getByRole("searchbox", { name: "この文字起こし内を検索" })).toHaveFocus();

    fireEvent.keyDown(window, { key: "f", metaKey: true, shiftKey: true });
    expect(screen.getByRole("searchbox", { name: "履歴を検索" })).toHaveFocus();
  });

  it("opens delete, export, and settings dialogs with shortcuts", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("option", { name: /プロジェクト定例/ }));

    fireEvent.keyDown(window, { key: "Backspace", metaKey: true });
    const deleteDialog = screen.getByRole("dialog", { name: "文字起こしを完全に削除" });

    await user.click(within(deleteDialog).getByRole("button", { name: "閉じる" }));

    fireEvent.keyDown(window, { key: "s", metaKey: true });
    const exportDialog = screen.getByRole("dialog", { name: "文字起こしをExport" });
    expect(within(exportDialog).getByRole("radio", { name: "テキスト" })).toBeChecked();
    expect(
      within(exportDialog).getByRole("radio", { name: "テキスト (タイムスタンプなし)" }),
    ).not.toBeChecked();

    await user.click(within(exportDialog).getByRole("button", { name: "閉じる" }));

    fireEvent.keyDown(window, { key: ",", metaKey: true });
    expect(screen.getByRole("dialog", { name: "設定" })).toBeInTheDocument();
  });

  it("renders typed native command errors without object coercion", async () => {
    bridgeMocks.listModels.mockRejectedValueOnce({
      code: "workerUnavailable",
      message: "音声認識エンジンを起動できませんでした。",
      recoverable: true,
    });

    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "設定を開く" }));

    expect(await screen.findByText("音声認識エンジンを起動できませんでした。")).toBeInTheDocument();
    expect(screen.queryByText("[object Object]")).not.toBeInTheDocument();
  });

  it("starts microphone transcription with Cmd+N", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();

    await user.keyboard("{Meta>}n{/Meta}");
    await waitFor(() =>
      expect(bridgeMocks.startSession).toHaveBeenCalledWith({
        deviceId: undefined,
        inputKind: "microphone",
        language: null,
      }),
    );
  });

  it("keeps startup feedback visible until live recording starts", async () => {
    const user = userEvent.setup();
    useInactiveSnapshot();
    bridgeMocks.startSession.mockImplementation(() => new Promise(() => {}));
    await renderLoadedApp();

    await user.keyboard("{Meta>}n{/Meta}");

    expect(await screen.findByRole("status")).toHaveTextContent("録音を準備しています…");
    await new Promise((resolve) => setTimeout(resolve, 4_100));
    expect(screen.getByRole("status")).toHaveTextContent("録音を準備しています…");
  });

  it.each(["microphone", "systemAudio"] as const)(
    "shows recording and model loading separately for %s",
    async (inputKind) => {
      const user = userEvent.setup();
      useInactiveSnapshot();
      bridgeMocks.startSession.mockResolvedValue({
        ...structuredClone(demoSnapshot.sessions[0]),
        id: "new-session",
        inputKind,
        rowVersion: "1",
        segmentCount: 0,
        segments: [],
        status: "preparing",
        title: "モデル準備中の録音",
      });
      await renderLoadedApp();

      await user.click(screen.getByRole("button", { name: /新規文字起こし/ }));
      await user.click(
        screen.getByRole("button", {
          name: inputKind === "microphone" ? /マイクで録音/ : /デスクトップ音声を録音/,
        }),
      );

      await screen.findByRole("heading", { name: "モデル準備中の録音" });
      expect(screen.getByText("録音中です。モデルを読み込んでいます…")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "録音を完了" })).toBeEnabled();
      expect(screen.queryByText("保存された発言はありません")).not.toBeInTheDocument();

      bridgeMocks.eventHandler?.({
        sequence: "1",
        session: {
          ...structuredClone(demoSnapshot.sessions[0]),
          id: "new-session",
          inputKind,
          rowVersion: "2",
          segmentCount: 0,
          status: "running",
          title: "モデル準備中の録音",
        },
        type: "session.upserted",
      });
      await waitFor(() =>
        expect(screen.queryByText("録音中です。モデルを読み込んでいます…")).not.toBeInTheDocument(),
      );
    },
  );

  it("shows startup feedback inside the recording dialog", async () => {
    const user = userEvent.setup();
    useInactiveSnapshot();
    bridgeMocks.startSession.mockImplementation(() => new Promise(() => {}));
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: /新規文字起こし/ }));
    const dialog = screen.getByRole("dialog", { name: "新規文字起こし" });
    await user.click(within(dialog).getByRole("button", { name: /マイクで録音/ }));
    expect(within(dialog).getByRole("status")).toHaveTextContent("録音を準備しています…");
  });

  it.each(["pausing", "stopping"] as const)(
    "explains transcription drain while live recording is %s",
    async (status) => {
      bridgeMocks.getSnapshot.mockResolvedValue({
        ...structuredClone(demoSnapshot),
        sessions: [{ ...structuredClone(demoSnapshot.sessions[0]), segments: [], status }],
      });
      await renderLoadedApp();
      expect(
        screen.getByText("録音を停止しています。文字起こしの完了を待っています…"),
      ).toBeInTheDocument();
      expect(screen.queryByText("保存された発言はありません")).not.toBeInTheDocument();
    },
  );

  it("offers three sources and starts desktop audio with the systemAudio kind", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: /新規文字起こし/ }));

    const dialog = screen.getByRole("dialog", { name: "新規文字起こし" });

    expect(within(dialog).getByRole("button", { name: /マイクで録音/ })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: /デスクトップ音声を録音/ })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: /音声ファイルを選択/ })).toBeEnabled();

    await user.click(within(dialog).getByRole("button", { name: /デスクトップ音声を録音/ }));

    await waitFor(() =>
      expect(bridgeMocks.startSession).toHaveBeenCalledWith({
        deviceId: undefined,
        inputKind: "systemAudio",
        language: null,
      }),
    );
  });

  it("opens file selection with Cmd+Shift+N while another session is active", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();

    await user.keyboard("{Meta>}{Shift>}n{/Shift}{/Meta}");
    await waitFor(() => expect(bridgeMocks.addFiles).toHaveBeenCalledWith(null));
  });

  it("keeps the selected history session when a live segment arrives", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("option", { name: /プロジェクト定例/ }));
    expect(screen.getByRole("heading", { name: "プロジェクト定例" })).toBeInTheDocument();

    bridgeMocks.eventHandler?.({
      receipt: {
        characters: 242,
        mediaDurationMs: 92_000,
        recognizedSegments: 4,
        rowVersion: "6",
        segment: {
          endMs: 92_000,
          id: "new-segment",
          language: "Japanese",
          sequence: 4,
          startMs: 88_000,
          text: "新しい発言",
        },
        sessionId: "session-live",
        totalSegments: 4,
      },
      sequence: "1",
      type: "segment.committed",
    });

    expect(screen.getByRole("heading", { name: "プロジェクト定例" })).toBeInTheDocument();
    expect(screen.queryByText(/処理中へ戻る/)).not.toBeInTheDocument();
  });

  it("renders a duplicated persisted segment exactly once", async () => {
    await renderLoadedApp();
    const event: ApplicationEvent = {
      receipt: {
        characters: 242,
        mediaDurationMs: 92_000,
        recognizedSegments: 4,
        rowVersion: "6",
        segment: {
          endMs: 92_000,
          id: "session-live:4",
          language: "Japanese",
          sequence: 4,
          startMs: 88_000,
          text: "重複しない確定文",
        },
        sessionId: "session-live",
        totalSegments: 4,
      },
      sequence: "1",
      type: "segment.committed",
    };

    bridgeMocks.eventHandler?.(event);
    bridgeMocks.eventHandler?.(event);

    expect(await screen.findByText("重複しない確定文")).toBeInTheDocument();
    expect(screen.getAllByText("重複しない確定文")).toHaveLength(1);
    expect(screen.getByText("4セグメント")).toBeInTheDocument();
  });

  it("updates transcript search and new segments after an unrelated queue update", async () => {
    await renderLoadedApp();
    bridgeMocks.eventHandler?.({
      queue: { autoAdvanceEnabled: false, items: [], revision: "1" },
      sequence: "1",
      type: "queue.changed",
    });
    fireEvent.change(screen.getByRole("searchbox", { name: "この文字起こし内を検索" }), {
      target: { value: "検索対象" },
    });
    expect(await screen.findByText("一致する発言はありません")).toBeInTheDocument();

    bridgeMocks.eventHandler?.({
      receipt: {
        characters: 242,
        mediaDurationMs: 92_000,
        recognizedSegments: 4,
        rowVersion: "6",
        segment: {
          endMs: 92_000,
          id: "search-segment",
          language: "Japanese",
          sequence: 4,
          startMs: 88_000,
          text: "検索対象の新しい発言",
        },
        sessionId: "session-live",
        totalSegments: 4,
      },
      sequence: "2",
      type: "segment.committed",
    });

    expect(await screen.findByText("検索対象", { selector: "mark" })).toBeInTheDocument();
    expect(screen.getByText("1件の一致")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("searchbox", { name: "この文字起こし内を検索" }), {
      target: { value: "" },
    });
    expect(await screen.findByText("検索対象の新しい発言")).toBeInTheDocument();
    expect(document.querySelectorAll(".transcript .segment")).toHaveLength(4);
  });

  it("shows file transcription progress in the session metadata", async () => {
    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      sessions: structuredClone(demoSnapshot.sessions).map((session) =>
        session.id === "session-live"
          ? { ...session, inputKind: "file" as const, inputName: "lecture.wav" }
          : session,
      ),
    });
    await renderLoadedApp();

    bridgeMocks.eventHandler?.({
      processedAudioMs: 15_000,
      sequence: "1",
      sessionId: "session-live",
      totalAudioMs: 60_000,
      type: "session.progress",
    });

    expect(await screen.findByText("25%")).toBeInTheDocument();
  });

  it("pauses the active session", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "文字起こしを一時停止" }));
    await waitFor(() => expect(bridgeMocks.pauseSession).toHaveBeenCalledWith("session-live"));
  });

  it("completes the active microphone session", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "録音を完了" }));

    await waitFor(() => expect(bridgeMocks.stopSession).toHaveBeenCalledWith("session-live"));
  });

  it("completes a paused microphone session without resuming it", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "録音を完了" }));

    await waitFor(() => expect(bridgeMocks.stopSession).toHaveBeenCalledWith("session-live"));
    expect(bridgeMocks.resumeSession).not.toHaveBeenCalled();
  });

  it("does not show the complete button for an active file session", async () => {
    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      sessions: structuredClone(demoSnapshot.sessions).map((session) =>
        session.id === "session-live"
          ? { ...session, inputKind: "file" as const, inputName: "lecture.wav" }
          : session,
      ),
    });

    await renderLoadedApp();

    expect(screen.queryByRole("button", { name: "録音を完了" })).not.toBeInTheDocument();
  });

  it("shows pause for a running queued file owned by the GUI", async () => {
    const user = userEvent.setup();

    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      activeSessionId: "session-live",
      sessions: structuredClone(demoSnapshot.sessions).map((session) =>
        session.id === "session-live"
          ? { ...session, inputKind: "file" as const, inputName: "lecture.wav" }
          : session,
      ),
    });
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "文字起こしを一時停止" }));

    await waitFor(() => expect(bridgeMocks.pauseQueue).toHaveBeenCalledOnce());
    expect(bridgeMocks.pauseSession).toHaveBeenCalledWith("session-live");
  });

  it("owns a queued file announced by the local event stream after the initial snapshot", async () => {
    const user = userEvent.setup();
    const snapshot = structuredClone(demoSnapshot);

    snapshot.activeSessionId = undefined;
    snapshot.sessions = snapshot.sessions.map((session) =>
      session.id === "session-live"
        ? { ...session, inputKind: "file" as const, status: "paused" as const }
        : session,
    );
    bridgeMocks.getSnapshot.mockResolvedValue(snapshot);
    await renderLoadedApp();
    expect(screen.queryByRole("button", { name: "文字起こしを一時停止" })).not.toBeInTheDocument();

    const session = {
      ...snapshot.sessions[0],
      inputKind: "file" as const,
      rowVersion: "20",
      status: "running" as const,
    };

    Reflect.deleteProperty(session, "segments");
    Reflect.deleteProperty(session, "segmentsLoaded");
    bridgeMocks.eventHandler?.({ sequence: "1", session, type: "session.upserted" });

    await user.click(await screen.findByRole("button", { name: "文字起こしを一時停止" }));
    await waitFor(() => expect(bridgeMocks.pauseSession).toHaveBeenCalledWith("session-live"));
    expect(bridgeMocks.pauseQueue).toHaveBeenCalledOnce();
  });

  it("resumes a paused session when no other session is active", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "文字起こしを再開" }));
    await waitFor(() => expect(bridgeMocks.resumeSession).toHaveBeenCalledWith("session-live"));
  });

  it("retries a failed file session from its saved checkpoint", async () => {
    const user = userEvent.setup();

    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      activeSessionId: undefined,
      sessions: structuredClone(demoSnapshot.sessions).map((session) =>
        session.id === "session-live"
          ? {
              ...session,
              errorCode: "transcription_failed",
              errorMessage: "Broken pipe",
              inputKind: "file" as const,
              inputName: "recording.wav",
              status: "failed" as const,
            }
          : session,
      ),
    });
    await renderLoadedApp();

    expect(screen.getByText("保存済みの続きから再試行できます。")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "文字起こしを再試行" }));

    await waitFor(() => expect(bridgeMocks.resumeSession).toHaveBeenCalledWith("session-live"));
  });

  it("does not offer resume or retry for a failed live session", async () => {
    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      activeSessionId: undefined,
      sessions: structuredClone(demoSnapshot.sessions).map((session) =>
        session.id === "session-live"
          ? {
              ...session,
              errorCode: "audio_stream_lost",
              errorMessage: "Audio stream disconnected",
              inputKind: "systemAudio" as const,
              inputName: "デスクトップ音声",
              status: "failed" as const,
            }
          : session,
      ),
    });
    await renderLoadedApp();

    expect(screen.getByText("Audio stream disconnected")).toBeInTheDocument();
    expect(
      screen.getByText("録音は再開できません。保存済みの内容は閲覧・Exportできます。"),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "文字起こしを再開" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "文字起こしを再試行" })).not.toBeInTheDocument();
  });

  it("keeps a resume failure paused and displays its persisted error", async () => {
    useInactiveSnapshot();
    await renderLoadedApp();

    bridgeMocks.eventHandler?.({
      sequence: "1",
      session: {
        ...structuredClone(demoSnapshot.sessions[0]),
        errorCode: "model_unavailable",
        errorMessage: "The session model revision is unavailable",
        rowVersion: "99",
        status: "paused",
      },
      type: "session.upserted",
    });

    expect(
      await screen.findByText("The session model revision is unavailable"),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "文字起こしを再開" })).toBeInTheDocument();
  });

  it("submits a single idle file without showing an empty queue", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: /新規文字起こし/ }));
    await user.click(screen.getByRole("button", { name: /音声ファイルを選択/ }));

    await waitFor(() => expect(bridgeMocks.addFiles).toHaveBeenCalledWith(null));
    expect(bridgeMocks.startSession).not.toHaveBeenCalledWith(
      expect.objectContaining({ inputKind: "file" }),
    );
    expect(screen.queryByRole("region", { name: "処理キュー" })).not.toBeInTheDocument();
  });

  it("keeps file selection available while a session is active", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: /新規文字起こし/ }));

    expect(screen.getByRole("button", { name: /マイクで録音/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /音声ファイルを選択/ })).toBeEnabled();
  });

  it("reconciles the queue from queue.changed events", async () => {
    await renderLoadedApp();

    bridgeMocks.eventHandler?.({
      queue: {
        autoAdvanceEnabled: false,
        items: [
          {
            addedAt: "2026-07-21T00:00:00.000Z",
            displayName: "missing.wav",
            errorMessage: "ファイルが見つかりません",
            id: "queue-invalid",
            status: "invalid",
            updatedAt: "2026-07-21T00:00:00.000Z",
          },
        ],
        revision: "3",
      },
      sequence: "1",
      type: "queue.changed",
    });

    expect(await screen.findByText("missing.wav")).toBeInTheDocument();
    expect(screen.getByText("ファイルが見つかりません")).toBeInTheDocument();
  });

  it("requires confirmation before permanently deleting a completed session", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("option", { name: /プロジェクト定例/ }));
    await user.click(screen.getByRole("button", { name: "完全に削除" }));

    expect(screen.getByText(/この操作は取り消せません/)).toBeInTheDocument();
    expect(bridgeMocks.deleteSessions).not.toHaveBeenCalled();
    const dialog = within(screen.getByRole("dialog"));
    const closeButton = dialog.getByRole("button", { name: "閉じる" });
    const cancelButton = dialog.getByRole("button", { name: "キャンセル" });
    const deleteButton = dialog.getByRole("button", { name: "完全に削除" });

    expect(cancelButton).toHaveFocus();
    closeButton.focus();
    await user.keyboard("{ArrowRight}");
    expect(cancelButton).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(deleteButton).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(bridgeMocks.deleteSessions).toHaveBeenCalledWith(["session-1"]));
  });

  it("allows a paused session to be permanently deleted", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    bridgeMocks.getSession.mockResolvedValue({
      ...structuredClone(demoSnapshot.sessions[0]),
      status: "paused",
    });
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "完全に削除" }));
    await user.click(
      within(screen.getByRole("dialog")).getByRole("button", { name: "完全に削除" }),
    );

    await waitFor(() => expect(bridgeMocks.deleteSessions).toHaveBeenCalledWith(["session-live"]));
  });

  it("renames a session from the history context menu", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    const row = screen.getByRole("option", { name: /プロジェクト定例/ });

    fireEvent.contextMenu(row, { clientX: 120, clientY: 180 });
    await user.click(screen.getByRole("menuitem", { name: "名前を変更…" }));
    const input = screen.getByRole("textbox", { name: "名前" });

    await user.clear(input);
    await user.type(input, "週次レビュー");
    await user.click(screen.getByRole("button", { name: "変更" }));

    await waitFor(() =>
      expect(bridgeMocks.renameSession).toHaveBeenCalledWith("session-1", "週次レビュー"),
    );
    expect(await screen.findByRole("heading", { name: "週次レビュー" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /週次レビュー/ })).toBeInTheDocument();
  });

  it("exports a selected session in the chosen format", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("option", { name: /プロジェクト定例/ }));
    await user.click(screen.getByRole("button", { name: /Export/ }));
    await user.click(screen.getByRole("radio", { name: /JSON/ }));
    await user.click(screen.getByRole("button", { name: "保存先を選択…" }));

    await waitFor(() =>
      expect(bridgeMocks.exportSessions).toHaveBeenCalledWith(
        ["session-1"],
        "json",
        "プロジェクト定例",
      ),
    );
  });

  it("preserves a fast export completion that arrives before the start response", async () => {
    interface ExportStartResponse {
      canceled: boolean;
      completed: boolean;
      failedSessionIds: string[];
      operationId: string;
    }
    let resolveExport: (value: ExportStartResponse) => void = () => undefined;
    const response = new Promise<ExportStartResponse>((resolve) => {
      resolveExport = resolve;
    });

    bridgeMocks.exportSessions.mockImplementationOnce(() => response);
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("option", { name: /プロジェクト定例/ }));
    await user.click(screen.getByRole("button", { name: /Export/ }));
    await user.click(screen.getByRole("button", { name: "保存先を選択…" }));
    await waitFor(() => expect(bridgeMocks.exportSessions).toHaveBeenCalled());
    bridgeMocks.eventHandler?.({
      canceled: false,
      failedSessionIds: [],
      operationId: "export-fast",
      sequence: "1",
      type: "export.finished",
    });
    expect(await screen.findByText("Exportが完了しました")).toBeInTheDocument();

    resolveExport({
      canceled: false,
      completed: false,
      failedSessionIds: [],
      operationId: "export-fast",
    });

    await waitFor(() => expect(screen.getByText("Exportが完了しました")).toBeInTheDocument());
    expect(screen.queryByText("Exportしています")).not.toBeInTheDocument();
  });

  it("copies a selected session in the chosen format", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("option", { name: /プロジェクト定例/ }));
    await user.click(screen.getByRole("button", { name: /Export/ }));
    await user.click(screen.getByRole("radio", { name: /Markdown/ }));
    await user.click(screen.getByRole("button", { name: "コピー" }));

    await waitFor(() =>
      expect(bridgeMocks.copySessions).toHaveBeenCalledWith(["session-1"], "markdown"),
    );
    expect(await screen.findByText("コピーしました。")).toBeInTheDocument();
  });

  it("supports arrow-key selection and restores focus after a dialog", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();
    const history = screen.getByRole("listbox");

    fireEvent.keyDown(history, { key: "ArrowDown" });
    expect(await screen.findByRole("heading", { name: "プロジェクト定例" })).toBeInTheDocument();

    const newButton = screen.getByRole("button", { name: /新規文字起こし/ });

    await user.click(newButton);
    await user.click(screen.getByRole("button", { name: "閉じる" }));
    await waitFor(() => expect(newButton).toHaveFocus());
  });

  it("pauses live auto-follow when the transcript is scrolled away from the bottom", async () => {
    await renderLoadedApp();
    const transcript = document.querySelector<HTMLDivElement>(".transcript-scroll");

    expect(transcript).not.toBeNull();
    Object.defineProperties(transcript, {
      clientHeight: { configurable: true, value: 400 },
      scrollHeight: { configurable: true, value: 1_000 },
      scrollTop: { configurable: true, value: 100, writable: true },
    });
    fireEvent.scroll(transcript!);

    expect(await screen.findByRole("button", { name: "↓ 最新位置へ" })).toBeInTheDocument();
  });

  it("follows new segments only while the transcript is pinned to the bottom", async () => {
    await renderLoadedApp();
    const transcript = document.querySelector<HTMLDivElement>(".transcript-scroll");

    expect(transcript).not.toBeNull();
    Object.defineProperties(transcript, {
      clientHeight: { configurable: true, value: 400 },
      scrollHeight: { configurable: true, value: 1_000 },
      scrollTop: { configurable: true, value: 600, writable: true },
    });
    fireEvent.scroll(transcript!);
    scrollToMock.mockClear();

    bridgeMocks.eventHandler?.({
      receipt: {
        characters: 250,
        mediaDurationMs: 100_000,
        recognizedSegments: 4,
        rowVersion: "6",
        segment: {
          endMs: 100_000,
          id: "followed-segment",
          language: "Japanese",
          sequence: 4,
          startMs: 95_000,
          text: "末尾では追従する発言",
        },
        sessionId: "session-live",
        totalSegments: 4,
      },
      sequence: "1",
      type: "segment.committed",
    });

    await waitFor(() =>
      expect(scrollToMock).toHaveBeenCalledWith({ behavior: "auto", top: 1_000 }),
    );

    transcript!.scrollTop = 100;
    fireEvent.scroll(transcript!);
    scrollToMock.mockClear();
    bridgeMocks.eventHandler?.({
      receipt: {
        characters: 260,
        mediaDurationMs: 110_000,
        recognizedSegments: 5,
        rowVersion: "7",
        segment: {
          endMs: 110_000,
          id: "unfollowed-segment",
          language: "Japanese",
          sequence: 5,
          startMs: 105_000,
          text: "上では位置を保つ発言",
        },
        sessionId: "session-live",
        totalSegments: 5,
      },
      sequence: "2",
      type: "segment.committed",
    });

    expect(await screen.findByText("上では位置を保つ発言")).toBeInTheDocument();
    expect(scrollToMock).not.toHaveBeenCalled();
  });

  it("debounces full-text history search through the backend", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.type(screen.getByRole("searchbox", { name: "履歴を検索" }), "検索語");

    await waitFor(() =>
      expect(bridgeMocks.searchHistory).toHaveBeenLastCalledWith(
        expect.objectContaining({ query: "検索語" }),
      ),
    );
  });

  it("uses backend search membership even when the match is in an unloaded segment", async () => {
    const user = userEvent.setup();
    const hit = {
      ...structuredClone(demoSnapshot.sessions[1]),
      id: "backend-hit",
      snippet: "Unrelated first segment",
      title: "Backend search result",
    };

    Reflect.deleteProperty(hit, "segments");
    Reflect.deleteProperty(hit, "segmentsLoaded");
    bridgeMocks.searchHistory.mockResolvedValue({ items: [hit] });
    await renderLoadedApp();
    await user.type(screen.getByRole("searchbox", { name: "履歴を検索" }), "later-body-match");
    expect(
      await screen.findByRole("option", { name: /Backend search result/ }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: /プロジェクト定例/ })).not.toBeInTheDocument();
  });

  it("requests global sorting and preserves longest order across day groups", async () => {
    const user = userEvent.setup();
    const items = [
      { durationMs: 100_000, id: "long-a", startedAt: "2026-07-20T02:00:00Z" },
      { durationMs: 50_000, id: "long-b", startedAt: "2026-07-19T02:00:00Z" },
      { durationMs: 10_000, id: "long-c", startedAt: "2026-07-20T01:00:00Z" },
    ].map((item) => ({ ...structuredClone(demoSnapshot.sessions[1]), ...item, title: item.id }));

    bridgeMocks.listHistory.mockImplementation((input: { sort?: string }) =>
      Promise.resolve({
        items: input.sort === "longest" ? items : structuredClone(demoSnapshot.sessions),
      }),
    );
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "履歴のフィルタと並び替え" }));
    await user.selectOptions(screen.getByRole("combobox", { name: "並べ替え" }), "longest");
    await screen.findByRole("option", { name: /long-a/ });
    const ids = Array.from(document.querySelectorAll("[data-session-id]")).map((row) =>
      row.getAttribute("data-session-id"),
    );

    expect(ids.filter((id) => id?.startsWith("long-"))).toEqual(["long-a", "long-b", "long-c"]);
    expect(bridgeMocks.listHistory).toHaveBeenLastCalledWith(
      expect.objectContaining({ sort: "longest" }),
    );
  });

  it("ignores a previous query's delayed page and keeps the new query cursor", async () => {
    const user = userEvent.setup();
    let resolveOldPage: (page: {
      items: typeof demoSnapshot.sessions;
      nextCursor?: string;
    }) => void = () => undefined;

    bridgeMocks.listHistory.mockImplementation((input: { cursor?: string }) => {
      if (input.cursor)
        return new Promise((resolve) => {
          resolveOldPage = resolve;
        });
      return Promise.resolve({
        items: structuredClone(demoSnapshot.sessions),
        nextCursor: "old-cursor",
      });
    });
    const hit = {
      ...structuredClone(demoSnapshot.sessions[1]),
      id: "fresh-hit",
      title: "Fresh search",
    };
    bridgeMocks.searchHistory.mockResolvedValue({ items: [hit], nextCursor: "fresh-cursor" });
    await renderLoadedApp();
    await user.click(await screen.findByRole("button", { name: "さらに読み込む" }));
    await user.type(screen.getByRole("searchbox", { name: "履歴を検索" }), "Fresh");
    expect(screen.queryByRole("button", { name: "さらに読み込む" })).not.toBeInTheDocument();
    await screen.findByRole("option", { name: /Fresh search/ });
    resolveOldPage({
      items: [{ ...hit, id: "stale-hit", title: "Fresh stale result" }],
      nextCursor: "stale-cursor",
    });
    await waitFor(() =>
      expect(screen.queryByRole("option", { name: /Fresh stale result/ })).not.toBeInTheDocument(),
    );
    await user.click(await screen.findByRole("button", { name: "さらに読み込む" }));
    expect(bridgeMocks.searchHistory).toHaveBeenLastCalledWith(
      expect.objectContaining({ cursor: "fresh-cursor" }),
    );
  });

  it("refreshes the current search instead of using a focus snapshot's default cursor", async () => {
    bridgeMocks.getSnapshot.mockClear();
    const user = userEvent.setup();
    const hit = {
      ...structuredClone(demoSnapshot.sessions[1]),
      id: "search-hit",
      title: "Focus search",
    };

    bridgeMocks.searchHistory.mockResolvedValue({ items: [hit], nextCursor: "search-cursor" });
    await renderLoadedApp();
    await user.type(screen.getByRole("searchbox", { name: "履歴を検索" }), "Focus");
    await screen.findByRole("option", { name: /Focus search/ });
    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      nextCursor: "default-cursor",
    });
    fireEvent.focus(window);
    await waitFor(() => expect(bridgeMocks.getSnapshot).toHaveBeenCalledTimes(2));
    await user.click(await screen.findByRole("button", { name: "さらに読み込む" }));
    expect(bridgeMocks.searchHistory).toHaveBeenLastCalledWith(
      expect.objectContaining({ cursor: "search-cursor" }),
    );
  });

  it("opens history filters from the toolbar and keeps the selected filter", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    expect(screen.queryByRole("combobox", { name: "状態で絞り込み" })).not.toBeInTheDocument();

    const filterButton = screen.getByRole("button", { name: "履歴のフィルタと並び替え" });

    await user.click(filterButton);
    const inputFilter = screen.getByRole("combobox", { name: "入力元で絞り込み" });

    expect(within(inputFilter).getByRole("option", { name: "マイク" })).toHaveValue("microphone");
    expect(within(inputFilter).getByRole("option", { name: "デスクトップ音声" })).toHaveValue(
      "systemAudio",
    );
    expect(within(inputFilter).getByRole("option", { name: "ファイル" })).toHaveValue("file");
    await user.selectOptions(screen.getByRole("combobox", { name: "状態で絞り込み" }), "completed");
    await user.selectOptions(inputFilter, "systemAudio");
    expect(filterButton).toHaveClass("active");
    await waitFor(() =>
      expect(bridgeMocks.listHistory).toHaveBeenLastCalledWith(
        expect.objectContaining({ inputKind: "systemAudio", status: "completed" }),
      ),
    );

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("combobox", { name: "状態で絞り込み" })).not.toBeInTheDocument();

    await user.click(filterButton);
    expect(screen.getByRole("combobox", { name: "状態で絞り込み" })).toHaveValue("completed");
    expect(screen.getByRole("combobox", { name: "入力元で絞り込み" })).toHaveValue("systemAudio");
  });

  it("labels desktop audio distinctly in history", async () => {
    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      sessions: structuredClone(demoSnapshot.sessions).map((session) =>
        session.id === "session-2"
          ? { ...session, inputKind: "systemAudio" as const, inputName: "デスクトップ音声" }
          : session,
      ),
    });
    await renderLoadedApp();

    const row = document.querySelector('[data-session-id="session-2"]');

    expect(row).not.toBeNull();
    expect(within(row as HTMLElement).getByText("デスクトップ音声")).toBeInTheDocument();
  });

  it("persists the microphone and language selections when starting", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "設定を開く" }));
    await user.selectOptions(screen.getByRole("combobox", { name: "使用するマイク" }), "7");
    await user.selectOptions(screen.getByRole("combobox", { name: "入力音声の言語" }), "English");
    await user.click(screen.getByRole("button", { name: "完了" }));
    await user.click(screen.getByRole("button", { name: /新規文字起こし/ }));
    await user.click(screen.getByRole("button", { name: /マイクで録音/ }));

    await waitFor(() =>
      expect(bridgeMocks.startSession).toHaveBeenCalledWith(
        expect.objectContaining({ deviceId: "7", inputKind: "microphone", language: "English" }),
      ),
    );
    expect(JSON.parse(localStorage.getItem("reco.appPreferences") ?? "{}")).toEqual(
      expect.objectContaining({ defaultInputDeviceId: "7", transcriptionLanguage: "English" }),
    );
  });

  it("shows only the selected microphone device name in the sidebar", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    await renderLoadedApp();
    await screen.findByText("テストマイク (システム既定)");
    expect(document.querySelector(".input-status")).toHaveTextContent(
      "テストマイク (システム既定)",
    );
    expect(screen.queryByText("INPUT")).not.toBeInTheDocument();
    expect(screen.queryByText("DEFAULT MICROPHONE")).not.toBeInTheDocument();
    expect(screen.queryByText("SELECTED MICROPHONE")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "設定を開く" }));
    await user.selectOptions(screen.getByRole("combobox", { name: "使用するマイク" }), "7");
    await user.click(screen.getByRole("button", { name: "完了" }));

    expect(document.querySelector(".input-status")).toHaveTextContent(
      "テストマイク (システム既定)",
    );
  });

  it("lists every cached model revision and selects one without compatibility filtering", async () => {
    const user = userEvent.setup();

    useInactiveSnapshot();
    bridgeMocks.selectModel.mockResolvedValue({
      selected: { repoId: "owner/another-model", revision: "another-revision" },
      status: "ready",
    });

    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "設定を開く" }));
    const selector = await screen.findByRole("combobox", { name: "使用するモデル" });
    const languageSelector = screen.getByRole("combobox", { name: "入力音声の言語" });
    const settingsSelectors: Element[] = Array.from(
      screen.getByRole("dialog", { name: "設定" }).querySelectorAll("select"),
    );

    expect(within(selector).getAllByRole("option")).toHaveLength(3);
    expect(within(selector).getByRole("option", { name: "モデルを選択…" })).toBeDisabled();
    expect(settingsSelectors.indexOf(selector)).toBeLessThan(
      settingsSelectors.indexOf(languageSelector),
    );
    await user.selectOptions(selector, "owner/another-model\nanother-revision\n");
    await waitFor(() =>
      expect(bridgeMocks.selectModel).toHaveBeenCalledWith({
        repoId: "owner/another-model",
        revision: "another-revision",
      }),
    );
  });

  it("selects the GGUF filename when a revision contains multiple quantizations", async () => {
    const user = userEvent.setup();
    useInactiveSnapshot();
    const reference = { repoId: "ggml-org/Qwen3-ASR-0.6B-GGUF", revision: "same-revision" };
    bridgeMocks.listModels.mockResolvedValue({
      models: ["Q8_0", "bf16"].map((quantization) => ({
        ...reference,
        fileName: `Qwen3-ASR-0.6B-${quantization}.gguf`,
        lastModified: "2026-10-02T00:00:00Z",
        refs: ["main"],
        size: "1.0GB",
        supportedLanguages: ["Japanese"],
      })),
      state: { selected: null, status: "unselected" },
    });
    bridgeMocks.selectModel.mockResolvedValue({
      selected: { ...reference, fileName: "Qwen3-ASR-0.6B-bf16.gguf" },
      status: "ready",
    });
    await renderLoadedApp();
    await user.click(screen.getByRole("button", { name: "設定を開く" }));
    const selector = await screen.findByRole("combobox", { name: "使用するモデル" });
    expect(
      within(selector).getByRole("option", { name: /Qwen3-ASR-0.6B-Q8_0.gguf/ }),
    ).toBeInTheDocument();
    const target = within(selector).getByRole("option", { name: /Qwen3-ASR-0.6B-bf16.gguf/ });
    await user.selectOptions(selector, target);
    await waitFor(() =>
      expect(bridgeMocks.selectModel).toHaveBeenCalledWith({
        ...reference,
        fileName: "Qwen3-ASR-0.6B-bf16.gguf",
      }),
    );
  });

  it("requires a second explicit confirmation before force quitting", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    bridgeMocks.eventHandler?.({
      sequence: "1",
      sessionId: "session-live",
      type: "close.confirmationRequired",
    });
    expect(
      await screen.findByRole("heading", { name: "録音を停止して終了しますか？" }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "停止して終了" }));
    expect(bridgeMocks.resolveClose).toHaveBeenCalledWith("stopAndQuit");

    bridgeMocks.eventHandler?.({
      error: "停止がタイムアウトしました",
      sequence: "2",
      sessionId: "session-live",
      type: "close.forceRequired",
    });
    expect(
      await screen.findByRole("heading", { name: "正常に停止できませんでした" }),
    ).toBeInTheDocument();
    expect(bridgeMocks.resolveClose).not.toHaveBeenCalledWith("forceQuit");
    await user.click(screen.getByRole("button", { name: "強制終了" }));
    expect(bridgeMocks.resolveClose).toHaveBeenCalledWith("forceQuit");
  });

  it("loads the next history page with the backend cursor", async () => {
    bridgeMocks.getSnapshot.mockResolvedValue({
      ...structuredClone(demoSnapshot),
      nextCursor: "cursor-1",
    });
    bridgeMocks.listHistory.mockResolvedValueOnce({
      items: structuredClone(demoSnapshot.sessions),
      nextCursor: "cursor-1",
    });
    bridgeMocks.listHistory.mockResolvedValue({ items: [], nextCursor: undefined });
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(await screen.findByRole("button", { name: "さらに読み込む" }));

    expect(bridgeMocks.listHistory).toHaveBeenCalledWith(
      expect.objectContaining({ cursor: "cursor-1" }),
    );
  });

  it("consumes export progress and offers retry for failed sessions", async () => {
    const user = userEvent.setup();

    await renderLoadedApp();
    await user.click(screen.getByRole("option", { name: /プロジェクト定例/ }));
    await user.click(screen.getByRole("button", { name: /Export/ }));
    await user.click(screen.getByRole("button", { name: "保存先を選択…" }));
    bridgeMocks.eventHandler?.({
      completedItems: 1,
      operationId: "export-1",
      sequence: "1",
      totalItems: 2,
      type: "export.progress",
    });

    expect(await screen.findByRole("progressbar", { name: "Exportの進捗" })).toHaveValue(0.5);
    bridgeMocks.eventHandler?.({
      canceled: false,
      failedSessionIds: ["session-1"],
      operationId: "export-1",
      sequence: "2",
      type: "export.finished",
    });

    expect(await screen.findByRole("button", { name: "失敗した1件を再試行" })).toBeInTheDocument();
  });
});
