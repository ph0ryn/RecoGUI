/* oxlint-disable no-ternary, no-nested-ternary */
import { useState } from "react";

import { recoBridge } from "../../gateways/recoGateway";

import type { ApplicationEvent, ExportFormat } from "../../shared/types";
import type { SessionEntity } from "../sessions/state";
import type { ExportOperation } from "./model";
interface ExportControllerOptions {
  sessions: SessionEntity[];
  selectedSessions: SessionEntity[];
  setIsWorking: (working: boolean) => void;
  setToast: (message: string) => void;
  hideDialog: () => void;
}

export function useExportController({
  sessions,
  selectedSessions,
  setIsWorking,
  setToast,
  hideDialog,
}: ExportControllerOptions) {
  const [exportFormat, setExportFormat] = useState<ExportFormat>("timestampedTxt");
  const [exportOperation, setExportOperation] = useState<ExportOperation>();

  async function runExport(sessionIds: string[], format: ExportFormat): Promise<void> {
    setIsWorking(true);
    hideDialog();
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

      hideDialog();
      setToast("コピーしました。");
    } catch {
      setToast("コピーできませんでした。");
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

  function dismissExport(): void {
    setExportOperation(undefined);
  }

  function handleExportEvent(
    message: Extract<ApplicationEvent, { type: "export.progress" | "export.finished" }>,
  ): void {
    switch (message.type) {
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
    }
  }

  return {
    cancelExport,
    copySelected,
    dismissExport,
    exportFormat,
    exportOperation,
    exportSelected,
    handleExportEvent,
    runExport,
    setExportFormat,
  };
}
