import type { AudioKind } from "./api";
import { clipLength, clipStarts, isGap, type Clip } from "./clips";

export const PEAK_MS = 10;
export const BAR_PX = 2;

export const LANE_KINDS: readonly AudioKind[] = ["microphone", "system", "mixed"];

export type PeaksState = { status: "loading" } | { status: "ready"; peaks: Uint8Array } | { status: "failed"; error: string };

export interface LaneSegment {
  clipId: string;
  source: string;
  audio: number;
  atMs: number;
  lengthMs: number;
  fromMs: number;
  keptStartMs: number;
  keptEndMs: number;
}

export function laneKinds(clips: Clip[], audioOf: (source: string) => readonly AudioKind[] | null): AudioKind[] {
  const present = new Set<AudioKind>();
  for (const clip of clips) {
    if (isGap(clip)) continue;
    for (const kind of audioOf(clip.source) ?? []) present.add(kind);
  }
  return LANE_KINDS.filter((kind) => present.has(kind));
}

export function laneSegments(
  clips: Clip[],
  kind: AudioKind,
  audioOf: (source: string) => readonly AudioKind[] | null,
  joined: boolean,
  durationMs: number,
  kept?: { startMs: number; endMs: number },
): LaneSegment[] {
  if (!joined) {
    const clip = clips[0];
    const audio = clip && !isGap(clip) ? (audioOf(clip.source) ?? []).indexOf(kind) : -1;
    if (!clip || audio < 0 || durationMs <= 0) return [];
    const trim = kept ?? clip;
    return [{ clipId: clip.id, source: clip.source, audio, atMs: 0, lengthMs: durationMs, fromMs: 0, keptStartMs: trim.startMs, keptEndMs: trim.endMs }];
  }
  const starts = clipStarts(clips);
  const segments: LaneSegment[] = [];
  clips.forEach((clip, index) => {
    if (isGap(clip)) return;
    const audio = (audioOf(clip.source) ?? []).indexOf(kind);
    const lengthMs = clipLength(clip);
    if (audio < 0 || lengthMs <= 0) return;
    const atMs = starts[index] ?? 0;
    segments.push({ clipId: clip.id, source: clip.source, audio, atMs, lengthMs, fromMs: clip.startMs, keptStartMs: atMs, keptEndMs: atMs + lengthMs });
  });
  return segments;
}

export function soundSegments(
  sound: readonly { id: string; source: string; startMs: number; endMs: number; atMs: number }[],
  kind: AudioKind,
  audioOf: (source: string) => readonly AudioKind[] | null,
  durationMs: number,
  offsetMs = 0,
  outputEndMs = Infinity,
): LaneSegment[] {
  const keptUntil = offsetMs + outputEndMs;
  const segments: LaneSegment[] = [];
  for (const clip of [...sound].sort((a, b) => a.atMs - b.atMs)) {
    const audio = (audioOf(clip.source) ?? []).indexOf(kind);
    const atMs = offsetMs + clip.atMs;
    const lengthMs = Math.min(clipLength(clip), durationMs - atMs);
    if (audio < 0 || lengthMs <= 0) continue;
    const keptEndMs = Math.max(atMs, Math.min(atMs + lengthMs, keptUntil));
    segments.push({ clipId: clip.id, source: clip.source, audio, atMs, lengthMs, fromMs: clip.startMs, keptStartMs: atMs, keptEndMs });
  }
  return segments;
}

export interface LaneBar {
  x: number;
  height: number;
  dim: boolean;
}

export interface LaneSpan {
  segment: LaneSegment;
  x: number;
  width: number;
  state: PeaksState | undefined;
}

export interface LaneView {
  startMs: number;
  endMs: number;
  width: number;
}

export function layoutLane(segments: LaneSegment[], peaksOf: (segment: LaneSegment) => PeaksState | undefined, view: LaneView): { bars: LaneBar[]; spans: LaneSpan[] } {
  const bars: LaneBar[] = [];
  const spans: LaneSpan[] = [];
  const span = view.endMs - view.startMs;
  if (span <= 0 || view.width <= 0) return { bars, spans };
  const pxPerMs = view.width / span;
  const msAt = (x: number) => view.startMs + x / pxPerMs;
  for (const segment of segments) {
    const end = segment.atMs + segment.lengthMs;
    if (end <= view.startMs || segment.atMs >= view.endMs) continue;
    const left = Math.max(0, (segment.atMs - view.startMs) * pxPerMs);
    const right = Math.min(view.width, (end - view.startMs) * pxPerMs);
    const state = peaksOf(segment);
    spans.push({ segment, x: left, width: right - left, state });
    if (state?.status !== "ready") continue;
    const { peaks } = state;
    const first = Math.floor(left / BAR_PX) * BAR_PX;
    for (let x = first; x < right; x += BAR_PX) {
      const fromMs = Math.max(segment.atMs, msAt(x));
      const toMs = Math.min(end, msAt(x + BAR_PX));
      if (toMs <= fromMs) continue;
      const sourceFrom = segment.fromMs + (fromMs - segment.atMs);
      const sourceTo = segment.fromMs + (toMs - segment.atMs);
      const low = Math.max(0, Math.floor(sourceFrom / PEAK_MS));
      const high = Math.min(peaks.length - 1, Math.max(low, Math.ceil(sourceTo / PEAK_MS) - 1));
      if (low > high) continue;
      let loudest = 0;
      for (let i = low; i <= high; i++) loudest = Math.max(loudest, peaks[i]);
      const middle = (fromMs + toMs) / 2;
      bars.push({ x, height: loudest / 255, dim: middle < segment.keptStartMs || middle > segment.keptEndMs });
    }
  }
  return { bars, spans };
}

export const peaksKey = (source: string, audio: number) => `${audio}:${source}`;
