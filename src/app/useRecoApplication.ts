/* oxlint-disable no-ternary, no-nested-ternary */
import {
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
} from "react";

import { loadAppPreferences, saveAppPreferences } from "../appPreferences";
import { messageFromUnknownError } from "../errorMessage";
import { newestRevisionedValue } from "../eventSequence";
import { type ExportOperation } from "../features/export/model";
import { dayGroup } from "../features/history/presentation";
import { useHistoryQuery } from "../features/history/useHistoryQuery";
import { deletableStatuses } from "../features/sessions/policies";
import { recoBridge } from "../gateways/recoGateway";
import { initialSessionState, type SessionEntity, sessionStateReducer } from "../sessionState";
import {
  type ApplicationEvent,
  type AudioInput,
  type EngineSnapshot,
  type ExportFormat,
  type InputKind,
  type ModelState,
  type QueueSnapshot,
  type SessionStatus,
} from "../types";
import { useApplicationCore } from "../useApplicationCore";

export function useRecoApplication() {
  const [initialPreferences] = useState(loadAppPreferences);
  const [sessionState, dispatchSessions] = useReducer(sessionStateReducer, initialSessionState);
  const [model, setModel] = useState<ModelState>({ selected: null, status: "unselected" });
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [anchorId, setAnchorId] = useState<string>();
  const [query, setQuery] = useState("");
  const [detailQuery, setDetailQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<"all" | SessionStatus>("all");
  const [inputFilter, setInputFilter] = useState<"all" | InputKind>("all");
  const [sortOrder, setSortOrder] = useState<"newest" | "oldest" | "longest">("newest");
  const [isLoading, setIsLoading] = useState(true);
  const [historySnapshot, setHistorySnapshot] = useState<EngineSnapshot>();
  const [fatalError, setFatalError] = useState<string>();
  const [dialog, setDialog] = useState<
    "new" | "rename" | "delete" | "export" | "settings" | "close" | "forceClose" | null
  >(null);
  const [closeRequest, setCloseRequest] = useState<{ error?: string; sessionId?: string }>();
  const [exportFormat, setExportFormat] = useState<ExportFormat>("timestampedTxt");
  const [isWorking, setIsWorking] = useState(false);
  const [isStartingLive, setIsStartingLive] = useState(false);
  const [toast, setToast] = useState<string>();
  const [paneWidth, setPaneWidth] = useState(320);
  const [autoFollow, setAutoFollow] = useState(true);
  const [selectedDeviceId, setSelectedDeviceId] = useState(initialPreferences.defaultInputDeviceId);
  const [selectedLanguage, setSelectedLanguage] = useState(
    initialPreferences.transcriptionLanguage,
  );
  const [audioInputs, setAudioInputs] = useState<AudioInput[]>([]);
  const [exportOperation, setExportOperation] = useState<ExportOperation>();
  const [sessionProgress, setSessionProgress] = useState<Record<string, number>>({});
  const [queue, setQueue] = useState<QueueSnapshot>(emptyQueue);
  const [isQueueWorking, setIsQueueWorking] = useState(false);
  const [isFilterMenuOpen, setIsFilterMenuOpen] = useState(false);
  const [contextMenu, setContextMenu] = useState<{
    session: SessionEntity;
    x: number;
    y: number;
  }>();
  const [renameTarget, setRenameTarget] = useState<SessionEntity>();
  const anchorIndex = useRef<number | undefined>(undefined);
  const transcriptRef = useRef<HTMLDivElement>(null);
  const newButtonRef = useRef<HTMLButtonElement>(null);
  const dialogInvokerRef = useRef<HTMLElement | null>(null);
  const filterMenuRef = useRef<HTMLDivElement>(null);
  const sessions = useMemo(
    () =>
      sessionState.orderedSessionIds
        .map((id) => sessionState.sessionsById[id])
        .filter((session): session is SessionEntity => session !== undefined),
    [sessionState.orderedSessionIds, sessionState.sessionsById],
  );
  const { activeSessionId } = sessionState;

  useEffect(() => {
    saveAppPreferences({
      defaultInputDeviceId: selectedDeviceId,
      transcriptionLanguage: selectedLanguage,
    });
  }, [selectedDeviceId, selectedLanguage]);

  useEffect(() => {
    void recoBridge.listAudioInputs().then((availableInputs) => {
      setAudioInputs(availableInputs);

      if (selectedDeviceId && !availableInputs.some(({ id }) => id === selectedDeviceId)) {
        setSelectedDeviceId("");
      }
    });
  }, [dialog, selectedDeviceId]);

  const history = useHistoryQuery(
    {
      inputKind: inputFilter === "all" ? undefined : inputFilter,
      limit: 50,
      query,
      sort: sortOrder,
      status: statusFilter === "all" ? undefined : statusFilter,
    },
    historySnapshot,
    {
      onError: (append) =>
        setToast(append ? "続きの履歴を読み込めませんでした。" : "履歴を読み込めませんでした。"),
      onPage: (page) => dispatchSessions({ sessions: page.items, type: "historyPageLoaded" }),
    },
  );
  const { isLoading: isHistoryLoading, nextCursor, loadMore: loadMoreHistory } = history;
  const orderedSessions = useMemo(() => {
    const ids = [...history.ids];

    if (
      activeSessionId &&
      !query.trim() &&
      inputFilter === "all" &&
      statusFilter === "all" &&
      !ids.includes(activeSessionId)
    ) {
      ids.unshift(activeSessionId);
    }

    return ids
      .map((id) => sessionState.sessionsById[id])
      .filter((session): session is SessionEntity => session !== undefined);
  }, [activeSessionId, history.ids, inputFilter, query, sessionState.sessionsById, statusFilter]);
  const activeSession = sessions.find(({ id }) => id === activeSessionId);
  const selectedSessions = sessions.filter(({ id }) => selectedIds.has(id));
  const selectedSession = selectedSessions.length === 1 ? selectedSessions[0] : undefined;
  const displayGroups = useMemo(() => {
    if (sortOrder === "longest") {
      return [["長い順", orderedSessions.filter(({ id }) => id !== activeSessionId)]] as [
        string,
        SessionEntity[],
      ][];
    }

    const groups = new Map<string, SessionEntity[]>();

    for (const session of orderedSessions.filter(({ id }) => id !== activeSessionId)) {
      const group = dayGroup(session.startedAt);

      groups.set(group, [...(groups.get(group) ?? []), session]);
    }

    return [...groups.entries()];
  }, [activeSessionId, orderedSessions, sortOrder]);
  const selectableSessions = useMemo(
    () => [
      ...(activeSession && orderedSessions.some(({ id }) => id === activeSession.id)
        ? [activeSession]
        : []),
      ...displayGroups.flatMap(([, groupSessions]) => groupSessions),
    ],
    [activeSession, displayGroups, orderedSessions],
  );

  useApplicationCore(
    {
      onError: () => {
        setIsLoading(false);
        setFatalError("ApplicationCoreとの同期に失敗しました。アプリを再起動してください。");
      },
      onEvent: handleApplicationEvent,
      onSnapshot: handleApplicationSnapshot,
    },
    applicationCoreSubscriptions,
  );

  const selectedAudioInput = selectedDeviceId
    ? audioInputs.find(({ id }) => id === selectedDeviceId)
    : audioInputs.find(({ isDefault }) => isDefault);
  const selectedAudioInputLabel = selectedAudioInput
    ? `${selectedAudioInput.name}${selectedAudioInput.isDefault ? " (システム既定)" : ""}`
    : "入力デバイスなし";

  useEffect(() => {
    if (selectedIds.size === 1) {
      const id = [...selectedIds][0];

      localStorage.setItem("reco.lastSessionId", id);
    }
  }, [selectedIds]);

  useEffect(() => {
    if (!selectedSession || selectedSession.segmentsLoaded) {
      return;
    }

    let alive = true;

    void recoBridge
      .getSession(selectedSession.id)
      .then((detail) => {
        if (!alive) {
          return;
        }

        dispatchSessions({ session: detail, type: "detailLoaded" });
      })
      .catch(() => setToast("文字起こし本文を読み込めませんでした。"));

    return () => {
      alive = false;
    };
  }, [selectedSession?.id, selectedSession?.segmentsLoaded]);

  useEffect(() => {
    if (!autoFollow || selectedSession?.id !== activeSessionId) {
      return;
    }

    transcriptRef.current?.scrollTo({
      behavior: "auto",
      top: transcriptRef.current.scrollHeight,
    });
  }, [activeSessionId, autoFollow, selectedSession?.id, selectedSession?.segments.length]);

  useEffect(() => {
    if (!toast || isStartingLive) {
      return;
    }

    const timeout = window.setTimeout(() => setToast(undefined), 4_000);

    return () => window.clearTimeout(timeout);
  }, [isStartingLive, toast]);

  useEffect(() => {
    function selectVisibleTranscript(event: globalThis.KeyboardEvent): void {
      if (
        !event.metaKey ||
        event.key.toLocaleLowerCase() !== "a" ||
        selectedSessions.length !== 1
      ) {
        return;
      }

      const target = event.target;

      if (
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        (target instanceof HTMLElement && target.isContentEditable)
      ) {
        return;
      }

      const transcript = transcriptRef.current?.querySelector<HTMLElement>(".transcript");

      if (!transcript) {
        return;
      }

      event.preventDefault();
      const range = document.createRange();

      range.selectNodeContents(transcript);
      const selection = window.getSelection();

      selection?.removeAllRanges();
      selection?.addRange(range);
    }

    window.addEventListener("keydown", selectVisibleTranscript);

    return () => window.removeEventListener("keydown", selectVisibleTranscript);
  }, [selectedSessions.length]);

  useEffect(() => {
    function handleShortcut(event: globalThis.KeyboardEvent): void {
      if (
        !event.metaKey ||
        event.altKey ||
        event.ctrlKey ||
        event.repeat ||
        event.isComposing ||
        dialog
      ) {
        return;
      }

      const key = event.key.toLocaleLowerCase();

      if (key === "f") {
        event.preventDefault();
        const input = document.querySelector<HTMLInputElement>(
          event.shiftKey ? ".history-search input" : ".detail-search input",
        );

        input?.focus();
        input?.select();

        return;
      }

      if (key === "backspace" && !event.shiftKey) {
        const target = event.target;
        const isEditable =
          target instanceof HTMLInputElement ||
          target instanceof HTMLTextAreaElement ||
          (target instanceof HTMLElement && target.isContentEditable);

        if (isEditable) {
          return;
        }

        event.preventDefault();

        if (
          !isWorking &&
          selectedSessions.length > 0 &&
          selectedSessions.every(({ status }) => deletableStatuses.includes(status))
        ) {
          openDialog("delete");
        }

        return;
      }

      if (key === "s" && !event.shiftKey) {
        event.preventDefault();

        if (!isWorking && selectedSessions.length > 0) {
          openDialog("export");
        }

        return;
      }

      if (key === "n") {
        event.preventDefault();

        if (model.status !== "ready") {
          return;
        }

        if (event.shiftKey) {
          if (!isWorking && !isQueueWorking) {
            void startSession("file");
          }
        } else if (!isWorking && activeSessionId === undefined && !queue.autoAdvanceEnabled) {
          void startSession("microphone");
        }

        return;
      }

      if (key === "," && !event.shiftKey) {
        event.preventDefault();
        openDialog("settings");
      }
    }

    window.addEventListener("keydown", handleShortcut);

    return () => window.removeEventListener("keydown", handleShortcut);
  }, [
    activeSessionId,
    dialog,
    isQueueWorking,
    isWorking,
    model.status,
    queue.autoAdvanceEnabled,
    selectedSessions,
  ]);

  useEffect(() => {
    if (!contextMenu) {
      return;
    }

    const close = () => setContextMenu(undefined);

    window.addEventListener("click", close);
    window.addEventListener("blur", close);

    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("blur", close);
    };
  }, [contextMenu]);

  useEffect(() => {
    if (!isFilterMenuOpen) {
      return;
    }

    const closeOnPointerDown = (event: PointerEvent) => {
      if (!filterMenuRef.current?.contains(event.target as Node)) {
        setIsFilterMenuOpen(false);
      }
    };
    const closeOnEscape = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") {
        setIsFilterMenuOpen(false);
      }
    };

    window.addEventListener("pointerdown", closeOnPointerDown);
    window.addEventListener("keydown", closeOnEscape);

    return () => {
      window.removeEventListener("pointerdown", closeOnPointerDown);
      window.removeEventListener("keydown", closeOnEscape);
    };
  }, [isFilterMenuOpen]);

  function handleApplicationSnapshot(snapshot: EngineSnapshot): void {
    setQueue((current) => newestRevisionedValue(current, snapshot.queue));

    dispatchSessions({
      activeSessionId: snapshot.activeSessionId,
      sessions: snapshot.sessions,
      type: "bootstrap",
    });

    setModel(snapshot.model);
    setHistorySnapshot(snapshot);
    setIsLoading(false);
    const savedId = localStorage.getItem("reco.lastSessionId");
    const initialId = snapshot.sessions.some(({ id }) => id === savedId)
      ? savedId
      : (snapshot.activeSessionId ?? snapshot.sessions[0]?.id);

    if (initialId && selectedIds.size === 0) {
      setSelectedIds(new Set([initialId]));
    }
  }

  function handleApplicationEvent(message: ApplicationEvent): void {
    switch (message.type) {
      case "session.upserted":
        history.refresh();
        dispatchSessions({ sessions: [message.session], type: "historyPageLoaded" });

        dispatchSessions({
          characterCount: message.session.characterCount,
          durationMs: message.session.durationMs,
          endedAt: message.session.endedAt,
          errorCode: message.session.errorCode,
          errorMessage: message.session.errorMessage,
          rowVersion: message.session.rowVersion,
          segmentCount: message.session.segmentCount,
          sessionId: message.session.id,
          status: message.session.status,
          type: "statusChanged",
        });

        return;
      case "segment.committed":
        if (!sessionState.sessionsById[message.receipt.sessionId]) {
          void recoBridge
            .getSession(message.receipt.sessionId)
            .then((detail) => dispatchSessions({ session: detail, type: "detailLoaded" }))
            .catch(() => undefined);
        }

        dispatchSessions({ receipt: message.receipt, type: "segmentPersisted" });

        return;
      case "session.progress":
        if (message.totalAudioMs) {
          const progress = Math.min(
            1,
            Math.max(0, message.processedAudioMs / message.totalAudioMs),
          );

          setSessionProgress((current) => ({ ...current, [message.sessionId]: progress }));
        }

        return;
      case "sessions.deleted":
        history.refresh();
        dispatchSessions({ sessionIds: message.sessionIds, type: "sessionsDeleted" });

        return;
      case "queue.changed":
        setQueue((current) => newestRevisionedValue(current, message.queue));

        return;
      case "model.changed":
        setModel(message.model);

        return;
      case "export.progress":
        setExportOperation((current) =>
          current
            ? {
                ...current,
                operationId: message.operationId,
                progress: message.totalItems ? message.completedItems / message.totalItems : 0,
                state: "running",
              }
            : current,
        );

        return;
      case "export.finished":
        setExportOperation((current) =>
          current
            ? {
                ...current,
                failedSessionIds: message.failedSessionIds,
                operationId: message.operationId,
                progress: 1,
                state: message.canceled
                  ? "canceled"
                  : message.failedSessionIds.length
                    ? "failed"
                    : "completed",
              }
            : current,
        );

        return;
      case "close.confirmationRequired":
        setCloseRequest({ sessionId: message.sessionId });
        setDialog("close");

        return;
      case "close.forceRequired":
        setCloseRequest({ error: message.error, sessionId: message.sessionId });
        setDialog("forceClose");

        return;
      case "notification.error":
        setToast(message.message);
    }
  }

  function selectSession(session: SessionEntity, additive: boolean, range: boolean): void {
    const index = selectableSessions.findIndex(({ id }) => id === session.id);

    setDetailQuery("");

    if (range && anchorIndex.current !== undefined) {
      const start = Math.min(anchorIndex.current, index);
      const end = Math.max(anchorIndex.current, index);
      const ids = selectableSessions.slice(start, end + 1).map(({ id }) => id);

      setSelectedIds(new Set(ids));
    } else if (additive) {
      setSelectedIds((current) => {
        const next = new Set(current);

        if (next.has(session.id)) {
          next.delete(session.id);
        } else {
          next.add(session.id);
        }

        return next;
      });

      anchorIndex.current = index;
    } else {
      setSelectedIds(new Set([session.id]));
      anchorIndex.current = index;
    }

    setAnchorId(session.id);
    setAutoFollow(true);
  }

  function handleHistoryKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    if (!selectableSessions.length || !["ArrowDown", "ArrowUp"].includes(event.key)) {
      return;
    }

    event.preventDefault();
    const currentId = selectedIds.size === 1 ? [...selectedIds][0] : anchorId;
    const currentIndex = Math.max(
      0,
      selectableSessions.findIndex(({ id }) => id === currentId),
    );
    const offset = event.key === "ArrowDown" ? 1 : -1;
    const nextIndex = Math.min(selectableSessions.length - 1, Math.max(0, currentIndex + offset));
    const next = selectableSessions[nextIndex];

    selectSession(next, event.metaKey, event.shiftKey);
    document.querySelector<HTMLButtonElement>(`[data-session-id="${next.id}"]`)?.focus();
  }

  function resizePane(event: ReactPointerEvent<HTMLDivElement>): void {
    event.currentTarget.setPointerCapture(event.pointerId);
    const startX = event.clientX;
    const startWidth = paneWidth;

    function move(pointerEvent: PointerEvent): void {
      setPaneWidth(Math.max(280, Math.min(420, startWidth + pointerEvent.clientX - startX)));
    }

    function stop(): void {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
    }

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
  }

  function resizePaneWithKeyboard(event: KeyboardEvent<HTMLDivElement>): void {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
      return;
    }

    event.preventDefault();

    setPaneWidth((current) =>
      Math.max(280, Math.min(420, current + (event.key === "ArrowRight" ? 10 : -10))),
    );
  }

  async function startSession(inputKind: InputKind): Promise<void> {
    setIsWorking(true);

    try {
      if (inputKind === "file") {
        const result = await recoBridge.addFiles(selectedLanguage);

        if (result.canceled) {
          return;
        }

        setQueue((current) => newestRevisionedValue(current, result.queue));
        setDialog(null);
        setToast("音声ファイルを処理キューへ追加しました。");

        return;
      }

      setIsStartingLive(true);
      const input: {
        deviceId?: string;
        inputKind: InputKind;
        inputName?: string;
        inputToken?: string;
        language: string | null;
      } = {
        deviceId: selectedDeviceId || undefined,
        inputKind,
        language: selectedLanguage,
      };

      const session = await recoBridge.startSession(input);

      setDialog(null);
      dispatchSessions({ session, type: "sessionStarted" });
      setSelectedIds(new Set([session.id]));
      setToast("録音を開始しました。");
    } catch (error) {
      const message = messageFromUnknownError(error, "文字起こしを開始できませんでした。");

      setToast(message);
    } finally {
      setIsStartingLive(false);
      setIsWorking(false);
    }
  }

  async function pauseActive(sessionId: string): Promise<void> {
    const session = sessions.find(({ id }) => id === sessionId);

    setIsWorking(true);

    try {
      if (session?.inputKind === "file") {
        const snapshot = await recoBridge.pauseQueue();

        setQueue((current) => newestRevisionedValue(current, snapshot));
      }

      await recoBridge.pauseSession(sessionId);
      setToast("処理待ちを完了して一時停止します。");
    } catch {
      setToast("一時停止できませんでした。");
    } finally {
      setIsWorking(false);
    }
  }

  async function completeLiveSession(sessionId: string): Promise<void> {
    setIsWorking(true);

    try {
      await recoBridge.stopSession(sessionId);
      setToast("録音を完了しています。");
    } catch {
      setToast("録音を完了できませんでした。");
    } finally {
      setIsWorking(false);
    }
  }

  async function resumeSession(sessionId: string): Promise<void> {
    setIsWorking(true);

    try {
      await recoBridge.resumeSession(sessionId);
      setToast("文字起こしを再開します。");
    } catch (error) {
      const message = messageFromUnknownError(error, "原因を確認できませんでした。");

      setToast(`再開できませんでした: ${message}`);
    } finally {
      setIsWorking(false);
    }
  }

  async function updateQueue(
    action: () => Promise<QueueSnapshot>,
    failureMessage: string,
  ): Promise<void> {
    setIsQueueWorking(true);

    try {
      const snapshot = await action();

      setQueue((current) => newestRevisionedValue(current, snapshot));
    } catch {
      try {
        const snapshot = await recoBridge.getQueueState();

        setQueue((current) => newestRevisionedValue(current, snapshot));
      } catch {
        // The event stream may still reconcile the canonical queue state.
      }

      setToast(failureMessage);
    } finally {
      setIsQueueWorking(false);
    }
  }

  function reorderQueueItem(itemId: string, offset: -1 | 1): void {
    const index = queue.items.findIndex(({ id }) => id === itemId);
    const nextIndex = index + offset;

    if (index < 0 || nextIndex < 0 || nextIndex >= queue.items.length) {
      return;
    }

    const itemIds = queue.items.map(({ id }) => id);

    [itemIds[index], itemIds[nextIndex]] = [itemIds[nextIndex], itemIds[index]];

    void updateQueue(
      () => recoBridge.reorderQueue(queue.revision, itemIds),
      "キューの順序を変更できませんでした。",
    );
  }

  async function deleteSelected(): Promise<void> {
    const ids = selectedSessions.map(({ id }) => id);

    setIsWorking(true);

    try {
      await recoBridge.deleteSessions(ids);
      const oldSessions = sessions;
      const firstIndex = oldSessions.findIndex(({ id }) => ids.includes(id));
      const remaining = oldSessions.filter(({ id }) => !ids.includes(id));
      const nextIndex = Math.max(0, Math.min(firstIndex, remaining.length - 1));

      dispatchSessions({ sessionIds: ids, type: "sessionsDeleted" });

      if (remaining.length) {
        setSelectedIds(new Set([remaining[nextIndex].id]));
      } else {
        setSelectedIds(new Set());
      }

      setDialog(null);
      setToast(`${ids.length}件を完全に削除しました。`);
    } catch {
      setToast("削除できませんでした。");
    } finally {
      setIsWorking(false);
    }
  }

  async function runExport(sessionIds: string[], format: ExportFormat): Promise<void> {
    setIsWorking(true);
    setDialog(null);
    setExportOperation({ failedSessionIds: [], format, progress: 0, sessionIds, state: "running" });

    try {
      const sessionTitle = sessions.find(({ id }) => id === sessionIds[0])?.title;

      if (!sessionTitle) {
        throw new Error("Export session is unavailable");
      }

      const result = await recoBridge.exportSessions(sessionIds, format, sessionTitle);

      if (result.canceled) {
        setExportOperation(undefined);

        return;
      }

      setExportOperation((current) => {
        const operationId = result.operationId ?? current?.operationId;

        if (
          operationId &&
          current?.operationId === operationId &&
          ["canceled", "completed", "failed"].includes(current.state)
        ) {
          return current;
        }

        return {
          failedSessionIds: result.failedSessionIds ?? [],
          format,
          operationId,
          progress: result.completed ? 1 : (current?.progress ?? 0),
          sessionIds,
          state: result.failedSessionIds?.length
            ? "failed"
            : result.completed
              ? "completed"
              : "running",
        };
      });
    } catch {
      setExportOperation((current) => (current ? { ...current, state: "failed" } : current));
      setToast("書き出しを開始できませんでした。");
    } finally {
      setIsWorking(false);
    }
  }

  async function exportSelected(): Promise<void> {
    await runExport(
      selectedSessions.map(({ id }) => id),
      exportFormat,
    );
  }

  async function copySelected(): Promise<void> {
    setIsWorking(true);

    try {
      await recoBridge.copySessions(
        selectedSessions.map(({ id }) => id),
        exportFormat,
      );

      setDialog(null);
      setToast("コピーしました。");
    } catch {
      setToast("コピーできませんでした。");
    } finally {
      setIsWorking(false);
    }
  }

  async function renameSession(title: string): Promise<void> {
    if (!renameTarget) {
      return;
    }

    setIsWorking(true);

    try {
      const result = await recoBridge.renameSession(renameTarget.id, title);

      dispatchSessions({ ...result, type: "sessionRenamed" });
      setDialog(null);
      setRenameTarget(undefined);
      setToast("名前を変更しました。");
    } catch {
      setToast("名前を変更できませんでした。");
    } finally {
      setIsWorking(false);
    }
  }

  async function cancelExport(): Promise<void> {
    if (!exportOperation?.operationId) {
      return;
    }

    setExportOperation((current) => (current ? { ...current, state: "canceling" } : current));

    try {
      await recoBridge.cancelExport(exportOperation.operationId);
    } catch {
      setExportOperation((current) => (current ? { ...current, state: "running" } : current));
      setToast("Exportを中断できませんでした。");
    }
  }

  async function resolveClose(resolution: "cancel" | "stopAndQuit" | "forceQuit"): Promise<void> {
    setIsWorking(true);

    try {
      await recoBridge.resolveClose(resolution);
      setDialog(null);

      if (resolution === "cancel") {
        setCloseRequest(undefined);
      }
    } catch {
      setToast("終了操作を完了できませんでした。");
    } finally {
      setIsWorking(false);
    }
  }

  function openDialog(value: typeof dialog): void {
    dialogInvokerRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    setDialog(value);
  }

  function openHistoryContextMenu(
    event: React.MouseEvent<HTMLButtonElement>,
    session: SessionEntity,
  ): void {
    event.preventDefault();
    selectSession(session, false, false);

    setContextMenu({
      session,
      x: Math.min(event.clientX, window.innerWidth - 188),
      y: Math.min(event.clientY, window.innerHeight - 140),
    });
  }

  function closeDialog(): void {
    setDialog(null);
    setRenameTarget(undefined);
    window.setTimeout(() => (dialogInvokerRef.current ?? newButtonRef.current)?.focus(), 0);
  }

  const appStyle = { "--history-width": `${paneWidth}px` } as CSSProperties;

  return {
    activeSession,
    activeSessionId,
    appStyle,
    audioInputs,
    autoFollow,
    cancelExport,
    closeDialog,
    closeRequest,
    completeLiveSession,
    contextMenu,
    copySelected,
    deleteSelected,
    detailQuery,
    dialog,
    displayGroups,
    exportFormat,
    exportOperation,
    exportSelected,
    fatalError,
    filterMenuRef,
    handleHistoryKeyDown,
    inputFilter,
    isFilterMenuOpen,
    isHistoryLoading,
    isLoading,
    isQueueWorking,
    isStartingLive,
    isWorking,
    loadMoreHistory,
    model,
    newButtonRef,
    nextCursor,
    openDialog,
    openHistoryContextMenu,
    orderedSessions,
    paneWidth,
    pauseActive,
    query,
    queue,
    renameSession,
    renameTarget,
    reorderQueueItem,
    resizePane,
    resizePaneWithKeyboard,
    resolveClose,
    resumeSession,
    runExport,
    selectSession,
    selectedAudioInputLabel,
    selectedDeviceId,
    selectedIds,
    selectedLanguage,
    selectedSession,
    selectedSessions,
    sessionProgress,
    sessions,
    setAutoFollow,
    setContextMenu,
    setDetailQuery,
    setDialog,
    setExportFormat,
    setExportOperation,
    setInputFilter,
    setIsFilterMenuOpen,
    setModel,
    setQuery,
    setRenameTarget,
    setSelectedDeviceId,
    setSelectedIds,
    setSelectedLanguage,
    setSortOrder,
    setStatusFilter,
    sortOrder,
    startSession,
    statusFilter,
    toast,
    transcriptRef,
    updateQueue,
  };
}

const applicationCoreSubscriptions = {
  getSnapshot: () => recoBridge.getSnapshot(),
  subscribe: (handler: (event: ApplicationEvent) => void) => recoBridge.onApplicationEvent(handler),
};

const emptyQueue: QueueSnapshot = { autoAdvanceEnabled: false, items: [], revision: "0" };
