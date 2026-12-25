import { commands } from "../app/bindings";

export function endsFromHash(hash: string): number | null {
  const query = hash.split("?")[1] ?? "";
  const ends = Number(new URLSearchParams(query).get("ends") ?? Number.NaN);
  return Number.isFinite(ends) ? ends : null;
}

export function secondsLeft(ends: number | null, now: number): number {
  if (ends === null) return 1;
  return Math.max(1, Math.ceil((ends - now) / 1000));
}

export function cancelTimer(): Promise<void> {
  return commands.timerBarCancel();
}

export function startTimerNow(): Promise<void> {
  return commands.timerBarStartNow();
}
