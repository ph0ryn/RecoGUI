/* oxlint-disable no-ternary, no-nested-ternary */
import { useRecoApplication } from "./app/useRecoApplication";
import { NewSessionDialog } from "./features/capture/newSessionDialog";
import { ExportDialog, ExportOperationPanel } from "./features/export/exportDialog";
import { HistoryRow } from "./features/history/historyRow";
import { CloseConfirmationDialog, ForceCloseDialog } from "./features/lifecycle/closeDialogs";
import { QueuePanel } from "./features/queue/queuePanel";
import { MultiSelection } from "./features/sessions/multiSelection";
import { DeleteDialog, RenameDialog } from "./features/sessions/mutationDialogs";
import { deletableStatuses } from "./features/sessions/policies";
import { liveStartupMessage, statusLabels } from "./features/sessions/presentation";
import { SessionHeader } from "./features/sessions/sessionHeader";
import { Transcript } from "./features/sessions/transcript";
import { SettingsDialog } from "./features/settings/settingsDialog";
import { recoBridge } from "./gateways/recoGateway";
import { handleWindowDrag } from "./gateways/windowDrag";
import { EmptyState, EngineStartingState, HistorySkeleton } from "./shared/emptyStates";
import "./App.css";

function App() {
  const {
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
  } = useRecoApplication();

  return (
    <main className="app-shell" style={appStyle}>
      <header className="topbar" data-tauri-drag-region onMouseDown={handleWindowDrag}>
        <div className="topbar-left" data-tauri-drag-region>
          <div className="brand-row">
            <span aria-hidden="true" className="brand-mark">
              <i />
              <i />
              <i />
            </span>
            <strong>RECO</strong>
          </div>
          <div className="machine-state">
            <i aria-hidden="true" />
            {fatalError ? "ENGINE OFFLINE" : isLoading ? "ENGINE STARTING" : "ENGINE READY"}
          </div>
        </div>
      </header>
      <aside aria-label="文字起こし履歴" className="history-pane">
        {queue.items.length > 0 && (
          <QueuePanel
            disabled={isQueueWorking}
            hasActiveSession={activeSessionId !== undefined}
            queue={queue}
            onClear={() =>
              void updateQueue(
                () => recoBridge.clearQueue(queue.revision),
                "キューをクリアできませんでした。",
              )
            }
            onMove={(itemId, offset) => reorderQueueItem(itemId, offset)}
            onPause={() =>
              void updateQueue(() => recoBridge.pauseQueue(), "キューを停止できませんでした。")
            }
            onRemove={(itemId) =>
              void updateQueue(
                () => recoBridge.removeQueueItem(itemId, queue.revision),
                "キューから削除できませんでした。",
              )
            }
            onStart={() =>
              void updateQueue(
                () => recoBridge.startQueue(selectedLanguage, queue.revision),
                "キューを開始できませんでした。",
              )
            }
          />
        )}
        <div className="history-toolbar">
          <div className="history-search-row">
            <label className="history-search">
              <span className="sr-only">履歴を検索</span>
              <span aria-hidden="true" className="history-search-icon">
                <svg viewBox="0 0 16 16">
                  <circle cx="6.75" cy="6.75" r="3.75" />
                  <path d="m9.5 9.5 3.5 3.5" />
                </svg>
              </span>
              <input
                onChange={(event) => setQuery(event.target.value)}
                placeholder="履歴を検索"
                type="search"
                value={query}
              />
              {query && (
                <button aria-label="検索をクリア" onClick={() => setQuery("")} type="button">
                  ×
                </button>
              )}
            </label>
            <div className="filter-menu-wrap" ref={filterMenuRef}>
              <button
                aria-expanded={isFilterMenuOpen}
                aria-label="履歴のフィルタと並び替え"
                className={`icon-button filter-button${
                  statusFilter !== "all" || inputFilter !== "all" || sortOrder !== "newest"
                    ? " active"
                    : ""
                }`}
                onClick={() => setIsFilterMenuOpen((open) => !open)}
                title="フィルタと並び替え"
                type="button"
              >
                <svg aria-hidden="true" viewBox="0 0 16 16">
                  <path d="M2 3h12L9.5 8v4l-3 1V8L2 3Z" />
                  <path d="M11 10h3M11 13h3" />
                </svg>
              </button>
              {isFilterMenuOpen && (
                <div aria-label="履歴のフィルタと並び替え" className="filter-popover" role="group">
                  <label>
                    <span>状態</span>
                    <select
                      aria-label="状態で絞り込み"
                      onChange={(event) =>
                        setStatusFilter(event.target.value as typeof statusFilter)
                      }
                      value={statusFilter}
                    >
                      <option value="all">すべての状態</option>
                      {Object.entries(statusLabels).map(([value, label]) => (
                        <option key={value} value={value}>
                          {label}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    <span>入力</span>
                    <select
                      aria-label="入力元で絞り込み"
                      onChange={(event) => setInputFilter(event.target.value as typeof inputFilter)}
                      value={inputFilter}
                    >
                      <option value="all">すべての入力</option>
                      <option value="microphone">マイク</option>
                      <option value="systemAudio">デスクトップ音声</option>
                      <option value="file">ファイル</option>
                    </select>
                  </label>
                  <label>
                    <span>並び順</span>
                    <select
                      aria-label="並べ替え"
                      onChange={(event) => setSortOrder(event.target.value as typeof sortOrder)}
                      value={sortOrder}
                    >
                      <option value="newest">新しい順</option>
                      <option value="oldest">古い順</option>
                      <option value="longest">長い順</option>
                    </select>
                  </label>
                </div>
              )}
            </div>
            <button
              aria-label="設定を開く"
              className="icon-button settings-button"
              onClick={() => openDialog("settings")}
              title="設定"
              type="button"
            >
              ⚙
            </button>
          </div>
        </div>

        <div
          className="history-list"
          onKeyDown={handleHistoryKeyDown}
          role="listbox"
          aria-multiselectable="true"
        >
          {isLoading && <HistorySkeleton />}
          {!isLoading &&
            activeSession &&
            orderedSessions.some(({ id }) => id === activeSession.id) && (
              <section aria-labelledby="active-heading" className="history-group active-group">
                <h2 id="active-heading">処理中</h2>
                <HistoryRow
                  query={query}
                  selected={selectedIds.has(activeSession.id)}
                  session={activeSession}
                  onContextMenu={(event) => openHistoryContextMenu(event, activeSession)}
                  onSelect={(event) => selectSession(activeSession, event.metaKey, event.shiftKey)}
                />
              </section>
            )}
          {!isLoading &&
            displayGroups.map(([group, items]) => (
              <section aria-labelledby={`group-${group}`} className="history-group" key={group}>
                <h2 id={`group-${group}`}>{group}</h2>
                {items.map((session) => (
                  <HistoryRow
                    key={session.id}
                    query={query}
                    selected={selectedIds.has(session.id)}
                    session={session}
                    onContextMenu={(event) => openHistoryContextMenu(event, session)}
                    onSelect={(event) => selectSession(session, event.metaKey, event.shiftKey)}
                  />
                ))}
              </section>
            ))}
          {!isLoading && orderedSessions.length === 0 && (
            <div className="empty-list">
              <span aria-hidden="true">⌕</span>
              <p>{sessions.length ? "条件に一致する履歴はありません" : "履歴はまだありません"}</p>
              <small>
                {sessions.length
                  ? "検索条件を変更してください。"
                  : "新規文字起こしから始めましょう。"}
              </small>
            </div>
          )}
          {!isLoading && nextCursor && (
            <button
              className="load-more-button"
              disabled={isHistoryLoading}
              onClick={() => void loadMoreHistory()}
              type="button"
            >
              {isHistoryLoading ? "読み込み中…" : "さらに読み込む"}
            </button>
          )}
        </div>
        <button
          aria-label="新規文字起こし"
          className="record-button"
          disabled={isWorking || isQueueWorking}
          onClick={() => openDialog("new")}
          ref={newButtonRef}
          title="新規文字起こし"
          type="button"
        />
        <div className="input-status">
          <svg aria-hidden="true" viewBox="0 0 16 16">
            <rect height="8" rx="2.5" width="5" x="5.5" y="1.5" />
            <path d="M3.5 7.5v1a4.5 4.5 0 0 0 9 0v-1M8 13v2M5.5 15h5" />
          </svg>
          <strong>{selectedAudioInputLabel}</strong>
        </div>
      </aside>

      <div
        aria-label="履歴ペインの幅を変更"
        aria-orientation="vertical"
        aria-valuemax={420}
        aria-valuemin={280}
        aria-valuenow={paneWidth}
        className="pane-resizer"
        onKeyDown={resizePaneWithKeyboard}
        onPointerDown={resizePane}
        role="separator"
        tabIndex={0}
      />

      <section aria-label="選択した文字起こし" className="session-pane">
        {fatalError ? (
          <EmptyState
            icon="!"
            title="エンジンに接続できません"
            description={fatalError}
            actionLabel="再読み込み"
            onAction={() => window.location.reload()}
          />
        ) : isLoading ? (
          <EngineStartingState />
        ) : selectedSessions.length > 1 ? (
          <MultiSelection
            sessions={selectedSessions}
            onClear={() => setSelectedIds(new Set())}
            onDelete={() => openDialog("delete")}
            onExport={() => openDialog("export")}
          />
        ) : selectedSession ? (
          <>
            <SessionHeader
              detailQuery={detailQuery}
              disabled={isWorking}
              hasActiveSession={activeSessionId !== undefined}
              isActiveSession={selectedSession.id === activeSessionId}
              onDelete={() => openDialog("delete")}
              onExport={() => openDialog("export")}
              onPause={() => void pauseActive(selectedSession.id)}
              onQueryChange={setDetailQuery}
              onResume={() => void resumeSession(selectedSession.id)}
              onStop={() => void completeLiveSession(selectedSession.id)}
              queueIsRunning={queue.autoAdvanceEnabled}
              progress={sessionProgress[selectedSession.id]}
              session={selectedSession}
            />
            <Transcript
              autoFollow={autoFollow}
              detailQuery={detailQuery}
              onAutoFollowChange={setAutoFollow}
              scrollRef={transcriptRef}
              session={selectedSession}
            />
          </>
        ) : (
          <EmptyState
            actionLabel="新規文字起こし"
            description="マイクやデスクトップ音声を録音するか、音声ファイルを選んでください。"
            icon="◎"
            onAction={() => openDialog("new")}
            title="文字起こしを始めましょう"
          />
        )}
      </section>

      {dialog === "new" && (
        <NewSessionDialog
          fileDisabled={isWorking || isQueueWorking}
          starting={isStartingLive}
          microphoneDisabled={
            isWorking || activeSessionId !== undefined || queue.autoAdvanceEnabled
          }
          systemAudioDisabled={
            isWorking || activeSessionId !== undefined || queue.autoAdvanceEnabled
          }
          model={model}
          onClose={closeDialog}
          onOpenSettings={() => setDialog("settings")}
          onStart={(kind) => void startSession(kind)}
        />
      )}
      {dialog === "delete" && (
        <DeleteDialog
          disabled={isWorking}
          sessions={selectedSessions}
          onClose={closeDialog}
          onConfirm={() => void deleteSelected()}
        />
      )}
      {dialog === "rename" && renameTarget && (
        <RenameDialog
          disabled={isWorking}
          onClose={closeDialog}
          onConfirm={(title) => void renameSession(title)}
          session={renameTarget}
        />
      )}
      {dialog === "export" && (
        <ExportDialog
          disabled={isWorking}
          format={exportFormat}
          onClose={closeDialog}
          onCopy={() => void copySelected()}
          onConfirm={() => void exportSelected()}
          onFormatChange={setExportFormat}
          sessions={selectedSessions}
        />
      )}
      {dialog === "settings" && (
        <SettingsDialog
          audioInputs={audioInputs}
          deviceId={selectedDeviceId}
          disabled={activeSessionId !== undefined || queue.autoAdvanceEnabled}
          language={selectedLanguage}
          model={model}
          onClose={closeDialog}
          onDeviceChange={(deviceId) => {
            setSelectedDeviceId(deviceId);
          }}
          onLanguageChange={setSelectedLanguage}
          onModelChange={setModel}
        />
      )}
      {dialog === "close" && closeRequest?.sessionId && (
        <CloseConfirmationDialog
          disabled={isWorking}
          onCancel={() => void resolveClose("cancel")}
          onStopAndQuit={() => void resolveClose("stopAndQuit")}
        />
      )}
      {dialog === "forceClose" && (
        <ForceCloseDialog
          disabled={isWorking}
          error={closeRequest?.error}
          onCancel={() => void resolveClose("cancel")}
          onForceQuit={() => void resolveClose("forceQuit")}
        />
      )}
      {exportOperation && (
        <ExportOperationPanel
          operation={exportOperation}
          onCancel={() => void cancelExport()}
          onClose={() => setExportOperation(undefined)}
          onRetry={() => void runExport(exportOperation.failedSessionIds, exportOperation.format)}
        />
      )}
      {contextMenu && (
        <div
          aria-label={`${contextMenu.session.title}の操作`}
          className="history-context-menu"
          onClick={(event) => event.stopPropagation()}
          role="menu"
          style={{ left: contextMenu.x, top: contextMenu.y }}
        >
          <button
            onClick={() => {
              setRenameTarget(contextMenu.session);
              setContextMenu(undefined);
              openDialog("rename");
            }}
            role="menuitem"
            type="button"
          >
            名前を変更…
          </button>
          <button
            onClick={() => {
              setContextMenu(undefined);
              openDialog("export");
            }}
            role="menuitem"
            type="button"
          >
            Export…
          </button>
          <button
            className="context-danger"
            disabled={!deletableStatuses.includes(contextMenu.session.status)}
            onClick={() => {
              setContextMenu(undefined);
              openDialog("delete");
            }}
            role="menuitem"
            type="button"
          >
            完全に削除…
          </button>
        </div>
      )}
      {(isStartingLive || toast) && (
        <div aria-live="polite" className="toast" role="status">
          {isStartingLive ? liveStartupMessage : toast}
        </div>
      )}
      <div aria-atomic="true" aria-live="polite" className="sr-only">
        {activeSession ? `${activeSession.segmentCount}件の発言を保存しました` : ""}
      </div>
    </main>
  );
}

export default App;
