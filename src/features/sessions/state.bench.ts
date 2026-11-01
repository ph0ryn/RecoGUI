import { describe, test } from "vite-plus/test";

import { initialSessionState, sessionStateReducer, type SessionState } from "./state";

import type { PersistedSegmentReceipt, SessionDetail, TranscriptSegment } from "../../shared/types";

function segment(sequence: number): TranscriptSegment {
  return {
    endMs: (sequence + 1) * 1_000,
    id: `session-1:${sequence}`,
    language: "Japanese",
    sequence,
    startMs: sequence * 1_000,
    text: `segment-${sequence}`,
  };
}

function receipt(sequence: number): PersistedSegmentReceipt {
  return {
    characters: sequence + 1,
    mediaDurationMs: (sequence + 1) * 1_000,
    recognizedSegments: sequence + 1,
    rowVersion: String(sequence + 1),
    segment: segment(sequence),
    sessionId: "session-1",
    totalSegments: sequence + 1,
  };
}

interface ReducerProbe {
  initialState: SessionState;
  receipts: PersistedSegmentReceipt[];
  segmentCount: number;
}

function createProbe(segmentCount: number): ReducerProbe {
  const session: SessionDetail = {
    characterCount: 0,
    durationMs: 0,
    id: "session-1",
    inputKind: "file",
    inputName: "audio.wav",
    language: "ja",
    model: "model",
    rowVersion: "0",
    segmentCount: 0,
    segments: [],
    segmentsLoaded: true,
    startedAt: "2026-07-21T00:00:00.000Z",
    status: "running",
    title: "Audio",
  };
  const initialState = sessionStateReducer(initialSessionState, {
    sessions: [session],
    type: "bootstrap",
  });

  return {
    initialState,
    receipts: Array.from({ length: segmentCount }, (_, sequence) => receipt(sequence)),
    segmentCount,
  };
}

function reduceProbe(probe: ReducerProbe): SessionState {
  let state = probe.initialState;

  for (const receipt of probe.receipts) {
    state = sessionStateReducer(state, { receipt, type: "segmentPersisted" });
  }

  return state;
}

function assertProbeOutput(probe: ReducerProbe, state: SessionState): void {
  const session = state.sessionsById["session-1"];

  if (
    session === undefined ||
    session.segments.length !== probe.segmentCount ||
    session.segments[session.segments.length - 1]?.sequence !== probe.segmentCount - 1
  ) {
    throw new Error(`Unexpected reducer output at ${probe.segmentCount} segments`);
  }
}

describe("sessionStateReducer performance probe", () => {
  for (const probe of [1_000, 5_000, 10_000].map(createProbe)) {
    assertProbeOutput(probe, reduceProbe(probe));

    test(`segmentPersisted sequential append (${probe.segmentCount})`, async ({ bench }) => {
      await bench(`segmentPersisted sequential append (${probe.segmentCount})`, () => {
        reduceProbe(probe);
      }).run({
        iterations: 3,
        time: 0,
        warmupIterations: 0,
        warmupTime: 0,
      });
    });
  }
});
