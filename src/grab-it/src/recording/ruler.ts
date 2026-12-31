import { formatTime } from "./edits";

export interface RulerTick {
  ms: number;
  label: string | null;
}

const MAJOR_STEPS_MS = [100, 200, 500, 1000, 2000, 5000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 1_800_000, 3_600_000];
const MIN_LABEL_PX = 68;
const MIN_TICK_PX = 10;
const LABEL_PX = 44;

export function rulerStep(pxPerMs: number): { majorMs: number; minorMs: number } {
  const majorMs = MAJOR_STEPS_MS.find((step) => step * pxPerMs >= MIN_LABEL_PX) ?? MAJOR_STEPS_MS[MAJOR_STEPS_MS.length - 1];
  const parts = [5, 2].find((count) => (majorMs / count) * pxPerMs >= MIN_TICK_PX && Number.isInteger(majorMs / count)) ?? 1;
  return { majorMs, minorMs: majorMs / parts };
}

export function rulerLabel(ms: number, majorMs: number): string {
  const label = formatTime(ms);
  return majorMs < 1000 ? label : label.replace(/\.\d$/, "");
}

export function rulerTicks(view: { startMs: number; endMs: number; width: number }, kept: { startMs: number; endMs: number }, durationMs = Infinity): RulerTick[] {
  const span = view.endMs - view.startMs;
  if (span <= 0 || view.width <= 0) return [];
  const pxPerMs = view.width / span;
  const { majorMs, minorMs } = rulerStep(pxPerMs);
  const lastLabelMs = durationMs - LABEL_PX / pxPerMs;
  const from = Math.max(0, Math.ceil((view.startMs - kept.startMs - majorMs) / minorMs));
  const to = Math.floor((Math.min(view.endMs, kept.endMs) - kept.startMs) / minorMs);
  const ticks: RulerTick[] = [];
  for (let index = from; index <= to; index++) {
    const ms = Math.round(index * minorMs);
    const at = ms + kept.startMs;
    ticks.push({ ms: at, label: ms % majorMs === 0 && at <= lastLabelMs ? rulerLabel(ms, majorMs) : null });
  }
  return ticks;
}

export function frameStep(ms: number, frames: number, fps: number): number {
  const frame = Math.round((ms * fps) / 1000) + frames;
  return Math.max(0, Math.ceil((frame * 1000) / fps));
}

export function rangeLabel(startMs: number, endMs: number): string {
  const label = (ms: number) => (endMs - startMs < 2000 ? formatTime(ms) : rulerLabel(ms, 1000));
  return `${label(startMs)}–${label(endMs)}`;
}
