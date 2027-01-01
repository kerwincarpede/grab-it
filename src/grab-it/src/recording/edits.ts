import type { Backdrop } from "../editor/model";
import { parseBackdrop } from "../editor/sidecar";
import { parseCaptions, serializeCaptions, type Captions } from "./captions";
import { isClipSource, isGap, parseClips, type Clip } from "./clips";
import { parseTracks, serializeTracks, type Track } from "./tracks";
import { hasVolumes } from "./volume";
import { parseZooms, type Zoom } from "./zooms";

export interface Trim {
  startMs: number;
  endMs: number;
}

export const CAPTIONS_VERSION = 5;
export const TRACKS_VERSION = 6;
export const VOLUME_VERSION = 7;
export const EDITS_VERSION = VOLUME_VERSION;

export interface RecordingEdits {
  version: 1 | 2 | 3 | 4 | typeof CAPTIONS_VERSION | typeof TRACKS_VERSION | typeof VOLUME_VERSION;
  trim?: Trim | null;
  clips?: Clip[];
  tracks?: Track[];
  backdrop?: Backdrop | null;
  zooms?: Zoom[];
  removeNoise?: boolean;
  captions?: Captions;
}


export const MIN_CLIP_MS = 500;

export class EditsError extends Error {}

const isNum = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);

export function emptyEdits(): RecordingEdits {
  return { version: 1 };
}

export function parseEdits(value: unknown): RecordingEdits {
  if (value === null || value === undefined) return emptyEdits();
  if (typeof value !== "object") throw new EditsError("the edits are not an object");
  const doc = value as Record<string, unknown>;
  const raw = doc.version;
  if (typeof raw !== "number" || !Number.isInteger(raw) || raw < 1 || raw > EDITS_VERSION) throw new EditsError(`unsupported edits version ${String(raw)}`);
  const version = raw as RecordingEdits["version"];
  const edits = emptyEdits();
  const timeline = version >= TRACKS_VERSION ? parseTracks(doc.tracks, version) : null;
  if (timeline) {
    edits.clips = timeline.main;
    edits.tracks = timeline.tracks;
  } else if (version >= 2) {
    const clips = parseClips(doc.clips, version);
    if (clips.length > 0) edits.clips = clips;
  }
  const trim = doc.trim as Record<string, unknown> | null | undefined;
  if (!timeline && trim && typeof trim === "object" && isNum(trim.startMs) && isNum(trim.endMs) && trim.startMs >= 0 && trim.endMs > trim.startMs) {
    edits.trim = { startMs: Math.round(trim.startMs), endMs: Math.round(trim.endMs) };
  }
  const backdrop = parseBackdrop(doc.backdrop);
  if (backdrop) edits.backdrop = backdrop;
  const zooms = parseZooms(doc.zooms).filter((zoom) => !zoom.source || isClipSource(zoom.source, version));
  if (zooms.length > 0) edits.zooms = zooms;
  if (typeof doc.removeNoise === "boolean") edits.removeNoise = doc.removeNoise;
  const captions = parseCaptions(doc.captions);
  if (captions) edits.captions = { ...captions, cues: captions.cues.filter((cue) => !cue.source || isClipSource(cue.source, version)) };
  edits.version = versionForEdits(edits.clips ?? null, edits.zooms, { tracks: edits.tracks, captions: edits.captions });
  return edits;
}

export function versionForEdits(clips: Clip[] | null, zooms: Zoom[] = [], { tracks, captions }: { tracks?: Track[]; captions?: Captions } = {}): RecordingEdits["version"] {
  if (tracks && tracks.length > 0) return hasVolumes(tracks) ? VOLUME_VERSION : TRACKS_VERSION;
  if (captions && captions.cues.length > 0) return CAPTIONS_VERSION;
  if (clips?.some((clip) => clip.source.includes("/")) || zooms.some((zoom) => zoom.source?.includes("/"))) return 4;
  if (clips?.some(isGap)) return 3;
  return clips ? 2 : 1;
}

export interface SavedGap {
  id: string;
  gapMs: number;
}

export type SidecarEdits = Omit<RecordingEdits, "clips" | "tracks"> & { clips?: (Clip | SavedGap)[]; tracks?: unknown[] };

export function serializeEdits(edits: RecordingEdits): SidecarEdits {
  const clips = edits.clips && edits.clips.length > 0 ? edits.clips : null;
  const tracks = clips && edits.tracks && edits.tracks.length > 0 ? edits.tracks : undefined;
  return {
    version: versionForEdits(clips, edits.zooms, { tracks, captions: edits.captions }),
    ...(tracks && clips ? { tracks: serializeTracks({ main: clips, tracks }) } : {}),
    ...(clips && !tracks
      ? {
          clips: clips.map((clip) =>
            clip.gap
              ? { id: clip.id, gapMs: Math.round(clip.endMs - clip.startMs) }
              : { id: clip.id, source: clip.source, startMs: Math.round(clip.startMs), endMs: Math.round(clip.endMs) },
          ),
        }
      : {}),
    ...(!clips && edits.trim ? { trim: { startMs: Math.round(edits.trim.startMs), endMs: Math.round(edits.trim.endMs) } } : {}),
    ...(edits.backdrop ? { backdrop: edits.backdrop } : {}),
    ...(edits.zooms && edits.zooms.length > 0
      ? {
          zooms: edits.zooms.map((zoom) => ({
            id: zoom.id,
            ...(zoom.source ? { source: zoom.source } : {}),
            startMs: Math.round(zoom.startMs),
            endMs: Math.round(zoom.endMs),
            scale: zoom.scale,
            focus: zoom.focus.kind === "area" ? { kind: "area" as const, x: zoom.focus.x, y: zoom.focus.y } : { kind: "cursor" as const },
          })),
        }
      : {}),
    ...(edits.removeNoise !== undefined ? { removeNoise: edits.removeNoise } : {}),
    ...(serializeCaptions(edits.captions) ? { captions: serializeCaptions(edits.captions) } : {}),
  };
}

export function clampTrim(trim: Trim, durationMs: number): Trim {
  const duration = Math.max(0, Math.round(durationMs));
  const shortest = Math.min(MIN_CLIP_MS, duration);
  const startMs = Math.round(Math.min(Math.max(0, trim.startMs), duration - shortest));
  const endMs = Math.round(Math.min(duration, Math.max(trim.endMs, startMs + shortest)));
  return { startMs, endMs };
}

export function trimOf(edits: RecordingEdits, durationMs: number): Trim {
  return clampTrim(edits.trim ?? { startMs: 0, endMs: durationMs }, durationMs);
}

export function isWhole(trim: Trim, durationMs: number): boolean {
  return durationMs > 0 && trim.startMs <= 0 && trim.endMs >= Math.round(durationMs);
}

export function formatTime(ms: number): string {
  const tenths = Math.max(0, Math.floor(ms / 100));
  const seconds = Math.floor(tenths / 10);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}.${tenths % 10}`;
}

export function formatClock(ms: number): string {
  const hundredths = Math.max(0, Math.floor(ms / 10 + 1e-6));
  const seconds = Math.floor(hundredths / 100);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}.${String(hundredths % 100).padStart(2, "0")}`;
}
