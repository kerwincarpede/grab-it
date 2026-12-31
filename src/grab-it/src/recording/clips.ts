import { MIN_CLIP_MS, TRACKS_VERSION, isWhole, trimOf, versionForEdits, type RecordingEdits } from "./edits";
import type { Zoom } from "./zooms";

export interface Clip {
  id: string;
  source: string;
  startMs: number;
  endMs: number;
  gap?: true;
  link?: string;
}

export const isGap = (clip: Clip) => clip.gap === true;

export const gapOf = (id: string, ms: number): Clip => ({ id, source: "", startMs: 0, endMs: Math.max(1, Math.round(ms)), gap: true });

export const sourceClips = (clips: Clip[]) => clips.filter((clip) => !isGap(clip));

export interface ClipAt {
  index: number;
  clip: Clip;
  sourceMs: number;
}

const isNum = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);
const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

let nextClipId = 0;
export function newClipId(): string {
  nextClipId += 1;
  return `c${Date.now().toString(36)}${nextClipId.toString(36)}`;
}

export function parseClips(value: unknown, version: RecordingEdits["version"] = 2): Clip[] {
  if (!Array.isArray(value)) return [];
  const clips: Clip[] = [];
  const ids = new Set<string>();
  for (const entry of value) {
    if (!entry || typeof entry !== "object") continue;
    const clip = entry as Record<string, unknown>;
    if (typeof clip.id !== "string" || !clip.id || ids.has(clip.id)) continue;
    if ("gapMs" in clip) {
      if (version < 3 || !isNum(clip.gapMs) || clip.gapMs <= 0) continue;
      ids.add(clip.id);
      clips.push(gapOf(clip.id, clip.gapMs));
      continue;
    }
    if (typeof clip.source !== "string" || !isClipSource(clip.source, version)) continue;
    if (!isNum(clip.startMs) || !isNum(clip.endMs) || clip.startMs < 0 || clip.endMs <= clip.startMs) continue;
    ids.add(clip.id);
    const kept: Clip = { id: clip.id, source: clip.source, startMs: Math.round(clip.startMs), endMs: Math.round(clip.endMs) };
    if (version >= TRACKS_VERSION && typeof clip.link === "string" && clip.link) kept.link = clip.link;
    clips.push(kept);
  }
  return sourceClips(clips).length > 0 ? mergeGaps(clips) : [];
}

export function isClipSource(source: string, version: RecordingEdits["version"]): boolean {
  if (version < 4) return source !== "" && source !== ".." && !/[\\/]/.test(source);
  return !source.includes("\0") && /^(?:\d{4}-(?:0[1-9]|1[0-2])\/)?[^/\\]+\.mp4$/i.test(source);
}

export function clipsOf(edits: RecordingEdits, own: string, ownDurationMs: number): Clip[] {
  if (edits.clips && edits.clips.length > 0) return edits.clips;
  const trim = trimOf(edits, ownDurationMs);
  return [{ id: "own", source: own, ...trim }];
}

export function withClips(edits: RecordingEdits, clips: Clip[], own: string, ownDurationMs: number): RecordingEdits {
  const rest = { ...edits };
  delete rest.clips;
  delete rest.trim;
  delete rest.tracks;
  if (clips.length === 1 && clips[0].source === own && !isGap(clips[0])) {
    const { startMs, endMs } = clips[0];
    const trim = { startMs, endMs };
    return { ...rest, version: versionForEdits(null, rest.zooms, { captions: rest.captions }), ...(isWhole(trim, ownDurationMs) ? {} : { trim }) };
  }
  return { ...rest, version: versionForEdits(clips, rest.zooms, { captions: rest.captions }), clips };
}

export const clipLength = (clip: Pick<Clip, "startMs" | "endMs">) => Math.max(0, clip.endMs - clip.startMs);

export function clipStarts(clips: Clip[]): number[] {
  const starts: number[] = [];
  let at = 0;
  for (const clip of clips) {
    starts.push(at);
    at += clipLength(clip);
  }
  return starts;
}

export const sequenceDuration = (clips: Clip[]) => clips.reduce((sum, clip) => sum + clipLength(clip), 0);

export function toSource(clips: Clip[], ms: number): ClipAt | null {
  if (clips.length === 0) return null;
  let start = 0;
  for (let index = 0; index < clips.length; index++) {
    const clip = clips[index];
    const length = clipLength(clip);
    if (ms < start + length || index === clips.length - 1) {
      return { index, clip, sourceMs: clamp(clip.startMs + ms - start, clip.startMs, clip.endMs) };
    }
    start += length;
  }
  return null;
}

export function toSequence(clips: Clip[], index: number, sourceMs: number): number {
  const clip = clips[index] as Clip | undefined;
  if (!clip) return 0;
  return clipStarts(clips)[index] + clamp(sourceMs, clip.startMs, clip.endMs) - clip.startMs;
}

export function keepPlace(next: Clip[], at: ClipAt | null, ms: number, endMs = sequenceDuration(next)): number {
  if (at && !isGap(at.clip)) {
    const starts = clipStarts(next);
    const plays = next.flatMap((clip, index) => {
      if (isGap(clip) || clip.source !== at.clip.source || at.sourceMs < clip.startMs || at.sourceMs > clip.endMs) return [];
      return [{ id: clip.id, ms: starts[index] + at.sourceMs - clip.startMs }];
    });
    const same = plays.find((each) => each.id === at.clip.id);
    if (same) return same.ms;
    if (plays.length > 0) return plays.reduce((best, each) => (Math.abs(each.ms - ms) < Math.abs(best.ms - ms) ? each : best)).ms;
    const index = next.findIndex((clip) => clip.id === at.clip.id);
    if (index >= 0) return toSequence(next, index, at.sourceMs);
  }
  return clamp(ms, 0, endMs);
}

export const zoomOnSource = (zoom: Zoom, source: string, own: string) => (zoom.source ?? own) === source;

export function zoomsIn(zooms: Zoom[], clip: Clip, own: string): Zoom[] {
  return zooms.filter((zoom) => zoomOnSource(zoom, clip.source, own) && zoom.endMs > clip.startMs && zoom.startMs < clip.endMs);
}

export function zoomsWithin(zooms: Zoom[], clip: Clip, own: string): Zoom[] {
  return zoomsIn(zooms, clip, own).map((zoom) => ({ ...zoom, startMs: Math.max(clip.startMs, zoom.startMs), endMs: Math.min(clip.endMs, zoom.endMs) }));
}

export function tagZoom(zoom: Zoom, source: string, own: string): Zoom {
  const rest = { ...zoom };
  delete rest.source;
  return source === own ? rest : { ...rest, source };
}

export function insertClip(clips: Clip[], after: number, clip: Clip): Clip[] {
  const at = clamp(after + 1, 0, clips.length);
  return [...clips.slice(0, at), clip, ...clips.slice(at)];
}

export function moveClip(clips: Clip[], id: string, to: number): Clip[] {
  const from = clips.findIndex((clip) => clip.id === id);
  if (from < 0) return clips;
  const target = clamp(to, 0, clips.length - 1);
  if (target === from) return clips;
  const rest = clips.filter((clip) => clip.id !== id);
  return mergeGaps([...rest.slice(0, target), clips[from], ...rest.slice(target)]);
}

export function movedIndex(next: Clip[], id: string, to: number): number {
  const index = next.findIndex((clip) => clip.id === id);
  if (index >= 0) return index;
  return clamp(to - 1, 0, next.length - 1);
}

export function mergeGaps(clips: Clip[]): Clip[] {
  const merged: Clip[] = [];
  for (const clip of clips) {
    const last = merged[merged.length - 1] as Clip | undefined;
    if (last && isGap(last) && isGap(clip)) merged[merged.length - 1] = gapOf(last.id, clipLength(last) + clipLength(clip));
    else merged.push(clip);
  }
  return merged.length === clips.length && merged.every((clip, index) => clip === clips[index]) ? clips : merged;
}

export function canRemove(clips: Clip[], id: string): boolean {
  const clip = clips.find((each) => each.id === id);
  if (!clip) return false;
  return isGap(clip) || sourceClips(clips).length > 1;
}

export function removeClip(clips: Clip[], id: string): Clip[] {
  if (!canRemove(clips, id)) return clips;
  return mergeGaps(clips.filter((clip) => clip.id !== id));
}

export function leaveGap(clips: Clip[], id: string, gapId: string = newClipId()): Clip[] {
  const clip = clips.find((each) => each.id === id);
  if (!clip || isGap(clip) || !canRemove(clips, id)) return clips;
  return mergeGaps(clips.map((each) => (each.id === id ? gapOf(gapId, clipLength(clip)) : each)));
}

export function canSplit(clips: Clip[], index: number, sourceMs: number): boolean {
  const clip = clips[index] as Clip | undefined;
  if (!clip || isGap(clip)) return false;
  return sourceMs - clip.startMs >= MIN_CLIP_MS && clip.endMs - sourceMs >= MIN_CLIP_MS;
}

export function splitClip(clips: Clip[], index: number, sourceMs: number, secondId: string = newClipId()): Clip[] {
  if (!canSplit(clips, index, sourceMs)) return clips;
  const clip = clips[index];
  const at = Math.round(sourceMs);
  return [...clips.slice(0, index), { ...clip, endMs: at }, { ...clip, id: secondId, startMs: at }, ...clips.slice(index + 1)];
}

export function duplicateClip(clips: Clip[], id: string, copyId: string = newClipId()): Clip[] {
  const index = clips.findIndex((clip) => clip.id === id);
  if (index < 0 || isGap(clips[index])) return clips;
  return insertClip(clips, index, { ...clips[index], id: copyId });
}

export function trimClip(clips: Clip[], id: string, edge: "start" | "end", ms: number, sourceDurationMs: number): Clip[] {
  const duration = Math.max(0, Math.round(sourceDurationMs));
  const shortest = Math.min(MIN_CLIP_MS, duration);
  return clips.map((clip) => {
    if (clip.id !== id) return clip;
    return edge === "start"
      ? { ...clip, startMs: Math.round(clamp(ms, 0, clip.endMs - shortest)) }
      : { ...clip, endMs: Math.round(clamp(ms, clip.startMs + shortest, duration)) };
  });
}

export function fitInside(sourceWidth: number, sourceHeight: number, boxWidth: number, boxHeight: number): { x: number; y: number; width: number; height: number } {
  if (sourceWidth <= 0 || sourceHeight <= 0) return { x: 0, y: 0, width: boxWidth, height: boxHeight };
  const scale = Math.min(boxWidth / sourceWidth, boxHeight / sourceHeight);
  const even = (side: number, most: number) => Math.min(most, Math.max(2, Math.round((side * scale) / 2) * 2));
  const width = even(sourceWidth, boxWidth);
  const height = even(sourceHeight, boxHeight);
  return { x: Math.floor((boxWidth - width) / 2), y: Math.floor((boxHeight - height) / 2), width, height };
}

export function zoomOwners(clips: Clip[], zooms: Zoom[], own: string): Map<string, number> {
  const owners = new Map<string, number>();
  clips.forEach((clip, index) => {
    for (const zoom of zoomsIn(zooms, clip, own)) if (!owners.has(zoom.id)) owners.set(zoom.id, index);
  });
  return owners;
}
