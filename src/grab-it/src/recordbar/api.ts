import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands, type BarExtra, type BarLayout, type BarStatus_Serialize, type MutedInput, type Phase } from "../app/bindings";

export const RECORD_BAR_EVENT = "record-bar-status";

export type BarPhase = Phase;

export type BarStatus = BarStatus_Serialize;

export type { MutedInput };

export type { BarExtra, BarLayout };

export function recordedMs(status: BarStatus, now: number): number {
  if (status.startedAt === null) return 0;
  const until = status.pausedAt ?? now;
  return Math.max(0, until - status.startedAt - status.pausedMs);
}

export function countdownLeft(status: BarStatus, now: number): number {
  if (status.countdownEndsAt === null) return 0;
  return Math.max(1, Math.ceil((status.countdownEndsAt - now) / 1000));
}

const PAST_THE_SECOND_MS = 10;

export function untilNextSecond(status: BarStatus, now: number): number | null {
  if (status.phase === "countdown" && status.countdownEndsAt !== null) {
    const left = status.countdownEndsAt - now;
    return left > 0 ? (left % 1000 || 1000) + PAST_THE_SECOND_MS : null;
  }
  if (status.phase !== "recording" || status.pausedAt !== null || status.startedAt === null) return null;
  return 1000 - (recordedMs(status, now) % 1000) + PAST_THE_SECOND_MS;
}

export function isSolid(hash: string): boolean {
  return new URLSearchParams(hash.split("?")[1] ?? "").get("solid") === "1";
}

export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, "0");
  return `${hours > 0 ? `${hours}:` : ""}${String(minutes).padStart(2, "0")}:${seconds}`;
}

export function barStatus(): Promise<BarStatus | null> {
  return commands.recordBarStatus();
}

export function onBarStatus(handler: (status: BarStatus) => void): Promise<UnlistenFn> {
  return listen<BarStatus>(RECORD_BAR_EVENT, (event) => handler(event.payload));
}

export function microphoneLevel(): Promise<number | null> {
  return commands.recordBarLevel();
}

export function stopRecording(): Promise<void> {
  return commands.recordStop();
}

export function startNow(): Promise<void> {
  return commands.recordStartNow();
}

export function pauseRecording(paused: boolean): Promise<void> {
  return commands.recordPause(paused);
}

export function muteInput(input: MutedInput, muted: boolean): Promise<void> {
  return commands.recordMute(input, muted);
}

export function showWebcam(shown: boolean): Promise<void> {
  return commands.recordWebcam(shown);
}

export function restartRecording(): Promise<void> {
  return commands.recordRestart();
}

export function discardRecording(): Promise<void> {
  return commands.recordDiscard();
}

export function fitBar(width: number, height: number, extra: BarExtra | null): Promise<BarLayout> {
  return commands.recordBarFit(width, height, extra);
}

export function resetBarPosition(): Promise<void> {
  return commands.recordBarReset();
}
