import { useState } from "react";

import { recoBridge } from "../../gateways/recoGateway";
import { newestRevisionedValue } from "../../shared/eventSequence";

import type { QueueSnapshot } from "../../shared/types";
const emptyQueue: QueueSnapshot = { autoAdvanceEnabled: false, items: [], revision: "0" };

export function useQueueController(setToast: (message: string) => void) {
  const [queue, setQueue] = useState<QueueSnapshot>(emptyQueue);
  const [isQueueWorking, setIsQueueWorking] = useState(false);

  function applyQueue(snapshot: QueueSnapshot): void {
    setQueue((current) => newestRevisionedValue(current, snapshot));
  }

  async function updateQueue(
    action: () => Promise<QueueSnapshot>,
    failureMessage: string,
  ): Promise<void> {
    setIsQueueWorking(true);

    try {
      const snapshot = await action();

      applyQueue(snapshot);
    } catch {
      try {
        const snapshot = await recoBridge.getQueueState();

        applyQueue(snapshot);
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

  function clearQueue(): Promise<void> {
    return updateQueue(
      () => recoBridge.clearQueue(queue.revision),
      "キューをクリアできませんでした。",
    );
  }

  function pauseQueue(): Promise<void> {
    return updateQueue(() => recoBridge.pauseQueue(), "キューを停止できませんでした。");
  }

  function removeQueueItem(itemId: string): Promise<void> {
    return updateQueue(
      () => recoBridge.removeQueueItem(itemId, queue.revision),
      "キューから削除できませんでした。",
    );
  }

  function startQueue(language: string | null): Promise<void> {
    return updateQueue(
      () => recoBridge.startQueue(language, queue.revision),
      "キューを開始できませんでした。",
    );
  }

  return {
    applyQueue,
    clearQueue,
    isQueueWorking,
    pauseQueue,
    queue,
    removeQueueItem,
    reorderQueueItem,
    startQueue,
  };
}
