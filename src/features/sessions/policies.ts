import { type SessionEntity } from "../../sessionState";
import { type InputKind, type SessionStatus } from "../../types";

const terminalStatuses: SessionStatus[] = ["completed", "stopped", "failed", "abandoned"];

export const deletableStatuses: SessionStatus[] = [...terminalStatuses, "paused"];

export const pausableStatuses: SessionStatus[] = ["preparing", "running", "pausing"];

export function isLiveInput(inputKind: InputKind): boolean {
  return inputKind === "microphone" || inputKind === "systemAudio";
}

export function canResumeSession(session: SessionEntity): boolean {
  return (
    session.status === "paused" || (session.inputKind === "file" && session.status === "failed")
  );
}
