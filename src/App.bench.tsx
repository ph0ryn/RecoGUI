// @vitest-environment jsdom
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { afterAll, beforeAll, expect, test, vi } from "vite-plus/test";

import App from "./App";
import { demoSnapshot } from "./demo/snapshot";

import type { ApplicationEvent } from "./shared/types";

const bridge = vi.hoisted(() => ({
  eventHandler: undefined as ((event: ApplicationEvent) => void) | undefined,
  getSnapshot: vi.fn(),
  listAudioInputs: vi.fn().mockResolvedValue([]),
  listHistory: vi.fn(),
  onApplicationEvent: vi.fn(),
}));

vi.mock("./gateways/recoGateway", () => ({ recoBridge: bridge }));

let sequence = 0;
let appendedSegments = 0;

function emitEvent(event: ApplicationEvent): void {
  if (!bridge.eventHandler) {
    throw new Error("benchmark event subscription is missing");
  }

  bridge.eventHandler(event);
}

beforeAll(async () => {
  const storage = new Map<string, string>();

  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: {
      getItem: (key: string) => storage.get(key) ?? null,
      removeItem: (key: string) => storage.delete(key),
      setItem: (key: string, value: string) => storage.set(key, value),
    },
  });

  Element.prototype.scrollTo = vi.fn();
  const snapshot = structuredClone(demoSnapshot);
  const session = snapshot.sessions[0];

  if (!("segments" in session)) {
    throw new Error("benchmark requires a transcript detail");
  }

  session.segments = Array.from({ length: 5_000 }, (_, index) => ({
    endMs: (index + 1) * 1_000,
    id: `segment-${index}`,
    language: "Japanese",
    sequence: index,
    startMs: index * 1_000,
    text: `発言${index}：モデルを変えずに文字起こしの性能を調べています。`,
  }));

  session.segmentCount = session.segments.length;
  snapshot.sessions = [session];
  bridge.getSnapshot.mockResolvedValue(snapshot);
  bridge.listHistory.mockResolvedValue({ items: [session] });

  bridge.onApplicationEvent.mockImplementation((handler: (event: ApplicationEvent) => void) => {
    bridge.eventHandler = handler;

    return Promise.resolve(() => undefined);
  });

  render(<App />);

  await waitFor(() => {
    if (document.querySelectorAll(".segment").length !== 5_000) {
      throw new Error("transcript is not loaded");
    }
  });

  await act(async () => {
    await new Promise((resolve) => window.setTimeout(resolve, 350));
  });
});

afterAll(() => {
  expect(document.querySelectorAll(".transcript .segment")).toHaveLength(5_000 + appendedSegments);
  cleanup();
});

test("queue update while displaying 5,000 transcript segments", async ({ bench }) => {
  await bench("queue update while displaying 5,000 transcript segments", () => {
    sequence += 1;

    act(() => {
      emitEvent({
        queue: { autoAdvanceEnabled: false, items: [], revision: String(sequence) },
        sequence: String(sequence),
        type: "queue.changed",
      });
    });
  }).run({ iterations: 30, time: 0, warmupIterations: 5, warmupTime: 0 });
});

test("append a live segment to a 5,000-segment transcript", async ({ bench }) => {
  await bench("append a live segment to a 5,000-segment transcript", () => {
    sequence += 1;
    appendedSegments += 1;
    const index = 5_000 + appendedSegments - 1;

    act(() => {
      emitEvent({
        receipt: {
          characters: index * 30,
          mediaDurationMs: (index + 1) * 1_000,
          recognizedSegments: index + 1,
          rowVersion: String(sequence + 5),
          segment: {
            endMs: (index + 1) * 1_000,
            id: `segment-${index}`,
            language: "Japanese",
            sequence: index,
            startMs: index * 1_000,
            text: `発言${index}：新しい発言を追加しています。`,
          },
          sessionId: "session-live",
          totalSegments: index + 1,
        },
        sequence: String(sequence),
        type: "segment.committed",
      });
    });
  }).run({ iterations: 30, time: 0, warmupIterations: 5, warmupTime: 0 });
});
