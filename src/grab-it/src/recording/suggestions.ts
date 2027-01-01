import type { PauseSound } from "../app/bindings";
import { MIN_CLIP_MS } from "./edits";
import { clipLength, clipStarts, isGap, mergeGaps, newClipId, type Clip } from "./clips";
import { cutSpan, isRefusal, type Timeline } from "./tracks";
import type { CursorPath } from "./zooms";

export interface Span {
  startMs: number;
  endMs: number;
}

export type { PauseSound };

export type CutReason = "pause" | "idle";

export interface CutProposal {
  id: string;
  clipId: string;
  source: string;
  startMs: number;
  endMs: number;
  reason: CutReason;
}

export interface CutTuning {
  minCutMs: number;
  padMs: number;
}

export interface TuningRange {
  min: number;
  max: number;
  step: number;
  initial: number;
}

export const NOISE_DB_RANGE: TuningRange = { min: -60, max: -20, step: 1, initial: -40 };
export const MIN_CUT_RANGE: TuningRange = { min: 500, max: 5000, step: 100, initial: 1200 };
export const PAD_RANGE: TuningRange = { min: 0, max: 500, step: 50, initial: 250 };
export const INITIAL_TUNING: CutTuning = { minCutMs: MIN_CUT_RANGE.initial, padMs: PAD_RANGE.initial };
export const MIN_IDLE_MS = 2000;
export const STILL_DRIFT = 0.01;

const isNum = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);

export function cleanSpans(spans: readonly Span[]): Span[] {
  const sorted = spans
    .filter((span) => isNum(span.startMs) && isNum(span.endMs) && span.startMs >= 0 && span.endMs > span.startMs)
    .map((span) => ({ startMs: Math.round(span.startMs), endMs: Math.round(span.endMs) }))
    .sort((a, b) => a.startMs - b.startMs);
  const merged: Span[] = [];
  for (const span of sorted) {
    const last = merged[merged.length - 1] as Span | undefined;
    if (last && span.startMs <= last.endMs) last.endMs = Math.max(last.endMs, span.endMs);
    else merged.push({ ...span });
  }
  return merged;
}

export function stillSpans(cursor: CursorPath | null, minMs: number = MIN_IDLE_MS): Span[] | null {
  if (!cursor || cursor.fps <= 0 || cursor.points.length === 0) return null;
  const frameMs = 1000 / cursor.fps;
  const spans: Span[] = [];
  let from = 0;
  const close = (to: number) => {
    const span = { startMs: Math.round(from * frameMs), endMs: Math.round(to * frameMs) };
    if (span.endMs - span.startMs >= minMs) spans.push(span);
  };
  for (let index = 1; index < cursor.points.length; index++) {
    const [x, y] = cursor.points[index];
    const [ax, ay] = cursor.points[from];
    if (Math.hypot(x - ax, y - ay) > STILL_DRIFT) {
      close(index - 1);
      from = index;
    }
  }
  close(cursor.points.length - 1);
  return spans;
}

export function intersect(a: readonly Span[], b: readonly Span[]): Span[] {
  const out: Span[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    const startMs = Math.max(a[i].startMs, b[j].startMs);
    const endMs = Math.min(a[i].endMs, b[j].endMs);
    if (endMs > startMs) out.push({ startMs, endMs });
    if (a[i].endMs < b[j].endMs) i++;
    else j++;
  }
  return out;
}

export function proposeCuts(clips: readonly Clip[], source: string, sound: PauseSound, pauses: readonly Span[], cursor: CursorPath | null, tuning: CutTuning): CutProposal[] {
  const { minCutMs, padMs } = tuning;
  const audible = sound === "microphone" || sound === "mixed";
  const still = stillSpans(cursor, audible ? minCutMs : MIN_IDLE_MS);
  let candidates: Span[];
  let reason: CutReason;
  if (audible) {
    candidates = still ? intersect(cleanSpans(pauses), cleanSpans(still)) : cleanSpans(pauses);
    reason = "pause";
  } else {
    candidates = still ?? [];
    reason = "idle";
  }
  const proposals: CutProposal[] = [];
  for (const clip of clips) {
    if (isGap(clip) || clip.source !== source) continue;
    let last: CutProposal | null = null;
    for (const span of candidates) {
      let startMs = Math.max(span.startMs + padMs, clip.startMs);
      let endMs = Math.min(span.endMs - padMs, clip.endMs);
      if (startMs > clip.startMs && startMs - clip.startMs < MIN_CLIP_MS) continue;
      if (endMs < clip.endMs && clip.endMs - endMs < MIN_CLIP_MS) continue;
      if (startMs === clip.startMs && endMs === clip.endMs) continue;
      startMs = Math.round(startMs);
      endMs = Math.round(endMs);
      if (endMs - startMs < minCutMs) continue;
      if (last && startMs - last.endMs < MIN_CLIP_MS) {
        if (endMs - startMs <= last.endMs - last.startMs) continue;
        proposals.pop();
      }
      last = { id: `${clip.id}:${startMs}`, clipId: clip.id, source, startMs, endMs, reason };
      proposals.push(last);
    }
  }
  return proposals;
}

export interface ShownCut extends CutProposal {
  chosen: boolean;
}

type CutPlace = Span & { source: string; clipId: string };

const holds = (clip: Clip, cut: CutPlace) => !isGap(clip) && clip.source === cut.source && cut.endMs > cut.startMs && cut.startMs >= clip.startMs && cut.endMs <= clip.endMs;

const clipIndexOf = (clips: readonly Clip[], cut: CutPlace, ids: ReadonlySet<string> = new Set([cut.clipId])) =>
  clips.findIndex((clip) => ids.has(clip.id) && holds(clip, cut));

export function isValidCut(clips: readonly Clip[], cut: CutPlace): boolean {
  return clipIndexOf(clips, cut) >= 0;
}

export function applyCuts(clips: readonly Clip[], cuts: readonly CutProposal[], makeId: () => string = newClipId): Clip[] {
  let next = [...clips];
  const parts = new Map<string, Set<string>>();
  const sorted = [...cuts].sort((a, b) => a.startMs - b.startMs);
  for (const cut of sorted) {
    const ids = parts.get(cut.clipId) ?? new Set([cut.clipId]);
    const index = clipIndexOf(next, cut, ids);
    if (index < 0) continue;
    const clip = next[index];
    const kept: Clip[] = [];
    if (cut.startMs > clip.startMs) kept.push({ ...clip, endMs: cut.startMs });
    if (cut.endMs < clip.endMs) kept.push({ ...clip, id: kept.length > 0 ? makeId() : clip.id, startMs: cut.endMs });
    const replaced = [...next.slice(0, index), ...kept, ...next.slice(index + 1)];
    if (!replaced.some((each) => !isGap(each))) continue;
    for (const part of kept) ids.add(part.id);
    parts.set(cut.clipId, ids);
    next = replaced;
  }
  return mergeGaps(next);
}

export type SkipReason = "overlap" | "locked";

export function applyTimelineCuts(timeline: Timeline, cuts: readonly CutProposal[], makeId: () => string = newClipId): { timeline: Timeline; skipped: ReadonlyMap<string, SkipReason> } {
  let next = timeline;
  const skipped = new Map<string, SkipReason>();
  const placed = cuts.map((cut) => ({ cut, at: cutSequenceMs(timeline.main, cut) })).filter((each) => each.at !== null) as { cut: CutProposal; at: number }[];
  for (const { cut } of placed.sort((a, b) => b.at - a.at)) {
    const at = cutSequenceMs(next.main, cut);
    if (at === null) continue;
    const result = cutSpan(next, at, at + clipLength(cut), makeId);
    if (!isRefusal(result)) next = result;
    else if (result.overlap) skipped.set(cut.id, "overlap");
    else if (result.locked) skipped.set(cut.id, "locked");
  }
  return { timeline: next, skipped };
}

export function cutSequenceMs(clips: readonly Clip[], cut: CutPlace): number | null {
  const index = clipIndexOf(clips, cut);
  return index < 0 ? null : clipStarts([...clips])[index] + cut.startMs - clips[index].startMs;
}

export function inTimelineOrder(clips: readonly Clip[], cuts: readonly CutProposal[]): CutProposal[] {
  return cuts
    .map((cut) => ({ cut, at: cutSequenceMs(clips, cut) ?? Infinity }))
    .sort((a, b) => a.at - b.at)
    .map(({ cut }) => cut);
}

export const cutsLength = (cuts: readonly Span[]) => cuts.reduce((sum, cut) => sum + clipLength(cut), 0);

export function soundLabel(sound: PauseSound): string | null {
  switch (sound) {
    case "system":
      return "System sound only: cuts follow the pointer.";
    case "silent":
      return "Silent recording: cuts follow the pointer.";
    default:
      return null;
  }
}

export function reasonLabel(reason: CutReason): string {
  return reason === "pause" ? "Quiet pause with the pointer still" : "Pointer idle";
}
