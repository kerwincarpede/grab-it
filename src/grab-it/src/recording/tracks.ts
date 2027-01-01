import { canRemove, clipLength, clipStarts, isClipSource, isGap, leaveGap, mergeGaps, newClipId, parseClips, sourceClips, withClips, type Clip } from "./clips";
import { MIN_CLIP_MS, TRACKS_VERSION, VOLUME_VERSION, versionForEdits, type RecordingEdits } from "./edits";
import { gainOf, parseSound, soundFields, withSound, type Sound } from "./volume";

export type TrackKind = "video" | "audio";

export interface PlacedClip extends Sound {
  id: string;
  source: string;
  startMs: number;
  endMs: number;
  atMs: number;
  link?: string;
  hiddenMs?: number;
}

export interface Track extends Sound {
  id: string;
  name: string;
  kind: TrackKind;
  locked?: boolean;
  clips: PlacedClip[];
  hidden?: PlacedClip[];
}

export interface Timeline {
  main: Clip[];
  tracks: Track[];
}

export const MAIN_TRACK_ID = "video-1";
export const FIRST_AUDIO_ID = "audio-1";

export { TRACKS_VERSION };

const isNum = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);

export const isMain = (track: Pick<Track, "id">) => track.id === MAIN_TRACK_ID;
export const mainTrack = (timeline: Timeline) => timeline.tracks.find(isMain) as Track;
export const placedEnd = (clip: PlacedClip) => clip.atMs + clipLength(clip);

export const defaultLink = (id: string) => `link-${id}`;
export const defaultSoundId = (id: string) => `${id}-sound`;

export function defaultTimeline(main: Clip[], hasAudio: (source: string) => boolean): Timeline {
  const starts = clipStarts(main);
  const linked: Clip[] = [];
  const sound: PlacedClip[] = [];
  main.forEach((clip, index) => {
    if (isGap(clip) || !hasAudio(clip.source)) {
      const rest = { ...clip };
      delete rest.link;
      linked.push(rest);
      return;
    }
    const link = defaultLink(clip.id);
    linked.push({ ...clip, link });
    sound.push({ id: defaultSoundId(clip.id), source: clip.source, startMs: clip.startMs, endMs: clip.endMs, atMs: starts[index], link });
  });
  return {
    main: linked,
    tracks: [
      { id: MAIN_TRACK_ID, name: "Video 1", kind: "video", clips: [] },
      { id: FIRST_AUDIO_ID, name: "Audio 1", kind: "audio", clips: sound },
    ],
  };
}

export function timelineOf(edits: RecordingEdits, main: Clip[], hasAudio: (source: string) => boolean): Timeline {
  if (edits.tracks && edits.tracks.length > 0) return withRequiredTracks({ main, tracks: edits.tracks });
  return defaultTimeline(main, hasAudio);
}

function withRequiredTracks(timeline: Timeline): Timeline {
  let tracks = timeline.tracks;
  if (!tracks.some(isMain)) {
    const firstAudio = tracks.findIndex((track) => track.kind === "audio");
    const at = firstAudio < 0 ? tracks.length : firstAudio;
    tracks = [...tracks.slice(0, at), { id: MAIN_TRACK_ID, name: "Video 1", kind: "video", clips: [] }, ...tracks.slice(at)];
  }
  if (!tracks.some((track) => track.kind === "audio")) tracks = [...tracks, { id: FIRST_AUDIO_ID, name: "Audio 1", kind: "audio", clips: [] }];
  return tracks === timeline.tracks ? timeline : { ...timeline, tracks };
}

export function withTimeline(edits: RecordingEdits, timeline: Timeline, own: string, ownDurationMs: number, hasAudio: (source: string) => boolean): RecordingEdits {
  if (!needsTracks(timeline, hasAudio)) {
    const main = timeline.main.map((clip) => {
      const rest = { ...clip };
      delete rest.link;
      return rest;
    });
    return withClips(edits, main, own, ownDurationMs);
  }
  const rest = { ...edits };
  delete rest.trim;
  return { ...rest, clips: timeline.main, tracks: timeline.tracks, version: versionForEdits(timeline.main, rest.zooms, { tracks: timeline.tracks, captions: rest.captions }) };
}

export function needsTracks(timeline: Timeline, hasAudio: (source: string) => boolean): boolean {
  const plain = timeline.main.map((clip) => {
    const rest = { ...clip };
    delete rest.link;
    return rest;
  });
  const expected = defaultTimeline(plain, hasAudio);
  return JSON.stringify(normalize(expected)) !== JSON.stringify(normalize(timeline));
}

function normalize(timeline: Timeline): unknown {
  const names = new Map<string, string>();
  const name = (link?: string) => {
    if (link === undefined) return undefined;
    if (!names.has(link)) names.set(link, `l${names.size}`);
    return names.get(link);
  };
  return {
    main: timeline.main.map((clip) => ({ ...clip, link: name(clip.link) })),
    tracks: timeline.tracks.map((track) => ({
      id: track.id,
      name: track.name,
      kind: track.kind,
      locked: track.locked === true,
      clips: [...track.clips].sort((a, b) => a.atMs - b.atMs).map((clip) => ({ source: clip.source, startMs: clip.startMs, endMs: clip.endMs, atMs: clip.atMs, link: name(clip.link), ...soundFields(clip) })),
      hidden: track.hidden,
      ...soundFields(track),
    })),
  };
}

export function parseTracks(value: unknown, version: RecordingEdits["version"]): Timeline | null {
  if (version < TRACKS_VERSION || !Array.isArray(value)) return null;
  const tracks: Track[] = [];
  const trackIds = new Set<string>();
  const clipIds = new Set<string>();
  let main: Clip[] | null = null;
  for (const entry of value) {
    if (!entry || typeof entry !== "object") continue;
    const raw = entry as Record<string, unknown>;
    if (typeof raw.id !== "string" || !raw.id || trackIds.has(raw.id)) continue;
    if (raw.kind !== "video" && raw.kind !== "audio") continue;
    const name = typeof raw.name === "string" && raw.name.trim() ? raw.name.trim() : raw.id;
    const track: Track = { id: raw.id, name, kind: raw.kind, clips: [], ...(raw.locked === true ? { locked: true } : {}), ...(version >= VOLUME_VERSION && raw.kind === "audio" ? parseSound(raw) : {}) };
    if (isMain(track)) {
      if (track.kind !== "video") continue;
      main = parseClips(raw.clips, version).filter((clip) => !clipIds.has(clip.id));
      for (const clip of main) clipIds.add(clip.id);
    } else {
      track.clips = parsePlaced(raw.clips, version, clipIds, (clip) => clip.atMs >= 0);
      const hidden = parsePlaced(raw.hidden, version, clipIds, (clip) => placedEnd(clip) <= 0);
      if (hidden.length > 0) track.hidden = hidden;
    }
    trackIds.add(track.id);
    tracks.push(track);
  }
  if (!main || sourceClips(main).length === 0) return null;
  return withRequiredTracks({ main, tracks });
}

function parsePlaced(value: unknown, version: RecordingEdits["version"], ids: Set<string>, fits: (clip: PlacedClip) => boolean): PlacedClip[] {
  if (!Array.isArray(value)) return [];
  const clips: PlacedClip[] = [];
  for (const entry of value) {
    if (!entry || typeof entry !== "object") continue;
    const clip = entry as Record<string, unknown>;
    if (typeof clip.id !== "string" || !clip.id || ids.has(clip.id)) continue;
    if (typeof clip.source !== "string" || !isClipSource(clip.source, version)) continue;
    if (!isNum(clip.startMs) || !isNum(clip.endMs) || !isNum(clip.atMs) || clip.startMs < 0 || clip.endMs <= clip.startMs) continue;
    const placed: PlacedClip = { id: clip.id, source: clip.source, startMs: Math.round(clip.startMs), endMs: Math.round(clip.endMs), atMs: Math.round(clip.atMs) };
    if (typeof clip.link === "string" && clip.link) placed.link = clip.link;
    if (isNum(clip.hiddenMs) && clip.hiddenMs > 0) placed.hiddenMs = Math.min(Math.round(clip.hiddenMs), placed.startMs);
    if (version >= VOLUME_VERSION) Object.assign(placed, parseSound(clip));
    if (!fits(placed) || clips.some((other) => overlaps(other, placed))) continue;
    ids.add(placed.id);
    clips.push(placed);
  }
  return clips.sort((a, b) => a.atMs - b.atMs);
}

const overlaps = (a: PlacedClip, b: PlacedClip) => a.atMs < placedEnd(b) && b.atMs < placedEnd(a);

export function serializeTracks(timeline: Timeline): unknown[] {
  return timeline.tracks.map((track) => ({
    id: track.id,
    name: track.name,
    kind: track.kind,
    ...(track.locked ? { locked: true } : {}),
    ...soundFields(track),
    clips: isMain(track)
      ? timeline.main.map((clip) =>
          isGap(clip)
            ? { id: clip.id, gapMs: Math.round(clipLength(clip)) }
            : { id: clip.id, source: clip.source, startMs: Math.round(clip.startMs), endMs: Math.round(clip.endMs), ...(clip.link ? { link: clip.link } : {}) },
        )
      : track.clips.map(serializePlaced),
    ...(track.hidden ? { hidden: track.hidden.map(serializePlaced) } : {}),
  }));
}

const serializePlaced = (clip: PlacedClip) => ({
  id: clip.id,
  source: clip.source,
  startMs: Math.round(clip.startMs),
  endMs: Math.round(clip.endMs),
  atMs: Math.round(clip.atMs),
  ...(clip.link ? { link: clip.link } : {}),
  ...(clip.hiddenMs ? { hiddenMs: Math.round(clip.hiddenMs) } : {}),
  ...soundFields(clip),
});

export interface ClipPlace {
  trackId: string;
  id: string;
  atMs: number;
  endMs: number;
  link?: string;
}

export function clipPlaces(timeline: Timeline): ClipPlace[] {
  const starts = clipStarts(timeline.main);
  const places: ClipPlace[] = [];
  timeline.main.forEach((clip, index) => {
    if (!isGap(clip)) places.push({ trackId: MAIN_TRACK_ID, id: clip.id, atMs: starts[index], endMs: starts[index] + clipLength(clip), link: clip.link });
  });
  for (const track of timeline.tracks) {
    if (isMain(track)) continue;
    for (const clip of track.clips) places.push({ trackId: track.id, id: clip.id, atMs: clip.atMs, endMs: placedEnd(clip), link: clip.link });
  }
  return places;
}

export function linkedIds(timeline: Timeline, id: string): Set<string> {
  const places = clipPlaces(timeline);
  const link = places.find((place) => place.id === id)?.link;
  const ids = new Set([id]);
  if (link) for (const place of places) if (place.link === link) ids.add(place.id);
  return ids;
}

export function linkClips(timeline: Timeline, ids: ReadonlySet<string>, link: string = `link-${newClipId()}`): Timeline | null {
  const found = clipPlaces(timeline).filter((place) => ids.has(place.id));
  if (found.length < 2) return null;
  const onMain = found.filter((place) => place.trackId === MAIN_TRACK_ID);
  if (onMain.length > 1) return null;
  const linked = mapClips(timeline, ids, (clip) => {
    const next = { ...clip, link };
    if ("hiddenMs" in next) delete next.hiddenMs;
    return next;
  });
  if (onMain.length === 1) return realign(linked);
  const at = Math.min(...found.map((place) => place.atMs));
  const tracks = linked.tracks.map((track) => ({ ...track, clips: track.clips.map((clip) => (ids.has(clip.id) ? { ...clip, atMs: at } : clip)).sort((a, b) => a.atMs - b.atMs) }));
  return tracks.some(hasOverlap) ? null : { ...linked, tracks };
}

const hasOverlap = (track: Track) => track.clips.some((clip, index) => index > 0 && overlaps(track.clips[index - 1], clip));

export function unlinkClips(timeline: Timeline, ids: ReadonlySet<string>): Timeline {
  const all = new Set<string>();
  for (const id of ids) for (const each of linkedIds(timeline, id)) all.add(each);
  const only = timeline.main.length === 1 ? timeline.main[0] : null;
  return mapClips(timeline, all, (clip) => {
    const rest = { ...clip };
    delete rest.link;
    const trimmedWithPicture = only && "atMs" in rest && rest.atMs === 0 && rest.source === only.source && rest.startMs === only.startMs;
    return trimmedWithPicture && rest.startMs > 0 ? { ...rest, hiddenMs: rest.startMs } : rest;
  });
}

function mapClips(timeline: Timeline, ids: ReadonlySet<string>, change: <T extends Clip | PlacedClip>(clip: T) => T): Timeline {
  return {
    main: timeline.main.map((clip) => (ids.has(clip.id) ? change(clip) : clip)),
    tracks: timeline.tracks.map((track) => ({ ...track, clips: track.clips.map((clip) => (ids.has(clip.id) ? change(clip) : clip)) })),
  };
}

export function realign(timeline: Timeline): Timeline | null {
  const starts = clipStarts(timeline.main);
  const at = new Map<string, number>();
  timeline.main.forEach((clip, index) => {
    if (clip.link) at.set(clip.link, starts[index]);
  });
  const tracks = timeline.tracks.map((track) => ({
    ...track,
    clips: track.clips.map((clip) => (clip.link && at.has(clip.link) ? { ...clip, atMs: at.get(clip.link) as number } : clip)).sort((a, b) => a.atMs - b.atMs),
  }));
  for (const track of tracks) for (let i = 1; i < track.clips.length; i++) if (overlaps(track.clips[i - 1], track.clips[i])) return null;
  return { ...timeline, tracks };
}

export const END_MARGIN_MS = 100;

export type Refusal = { refused: string; overlap?: true; locked?: true };
export const isRefusal = <T extends object>(value: T | Refusal): value is Refusal => "refused" in value;

export function moveInTime(timeline: Timeline, id: string, atMs: number, toTrack?: string, endMs?: number): Timeline | Refusal {
  const places = clipPlaces(timeline);
  const place = places.find((each) => each.id === id);
  if (!place) return { refused: "That clip is no longer on the timeline." };
  const ids = linkedIds(timeline, id);
  if (places.some((each) => ids.has(each.id) && each.trackId === MAIN_TRACK_ID)) return { refused: "Unlink it from its picture on Video 1 first." };
  const locked = lockedIds(timeline);
  if (places.some((each) => ids.has(each.id) && locked.has(each.trackId))) return { refused: "Its track is locked." };
  const from = timeline.tracks.find((track) => track.id === place.trackId) as Track;
  const target = toTrack ? timeline.tracks.find((track) => track.id === toTrack) : from;
  if (!target || isMain(target) || target.kind !== from.kind) return { refused: "A clip moves only between tracks of its own kind." };
  if (locked.has(target.id)) return { refused: "That track is locked." };
  const wanted = endMs === undefined ? Math.round(atMs) : Math.min(Math.round(atMs), Math.max(0, endMs - END_MARGIN_MS));
  const delta = Math.max(wanted - place.atMs, -Math.min(...places.filter((each) => ids.has(each.id)).map((each) => each.atMs)));
  const tracks = timeline.tracks.map((track) => ({ ...track, clips: track.clips.filter((clip) => !(clip.id === id && track.id !== target.id)) }));
  const moved = from.clips.find((clip) => clip.id === id) as PlacedClip;
  for (const track of tracks) {
    if (track.id === target.id && !track.clips.some((clip) => clip.id === id)) track.clips = [...track.clips, moved];
    track.clips = track.clips.map((clip) => (ids.has(clip.id) ? { ...clip, atMs: clip.atMs + delta } : clip)).sort((a, b) => a.atMs - b.atMs);
    for (let i = 1; i < track.clips.length; i++) if (overlaps(track.clips[i - 1], track.clips[i])) return { refused: "It would overlap another clip on that track." };
  }
  return { ...timeline, tracks };
}

function splittableIds(timeline: Timeline, at: number, only: string | undefined, minMs: number): Set<string> {
  const selected = only ? linkedIds(timeline, only) : null;
  const blockedLinks = new Set<string>();
  const locked = lockedIds(timeline);
  const candidates = clipPlaces(timeline).filter((place) => (!selected || selected.has(place.id)) && place.atMs < at && at < place.endMs);
  const fits = (place: ClipPlace) => !locked.has(place.trackId) && at - place.atMs >= minMs && place.endMs - at >= minMs;
  for (const place of candidates) {
    if (place.link && !fits(place)) blockedLinks.add(place.link);
  }
  return new Set(candidates.filter((place) => fits(place) && (!place.link || !blockedLinks.has(place.link))).map((place) => place.id));
}

export function canSplitAt(timeline: Timeline, ms: number, only?: string): boolean {
  return splittableIds(timeline, Math.round(ms), only, MIN_CLIP_MS).size > 0;
}

export function splitAt(timeline: Timeline, ms: number, only?: string, minMs: number = MIN_CLIP_MS, makeId: () => string = newClipId): Timeline {
  const at = Math.round(ms);
  const ids = splittableIds(timeline, at, only, minMs);
  if (ids.size === 0) return timeline;
  const splitPartners = new Map<string, number>();
  for (const place of clipPlaces(timeline)) {
    if (place.link && ids.has(place.id)) splitPartners.set(place.link, (splitPartners.get(place.link) ?? 0) + 1);
  }
  const links = new Map<string, string>();
  const nextLink = (link?: string) => {
    if (!link || (splitPartners.get(link) ?? 0) < 2) return undefined;
    if (!links.has(link)) links.set(link, `link-${makeId()}`);
    return links.get(link);
  };
  const starts = clipStarts(timeline.main);
  const main: Clip[] = [];
  timeline.main.forEach((clip, index) => {
    if (!ids.has(clip.id)) {
      main.push(clip);
      return;
    }
    const cut = clip.startMs + at - starts[index];
    const second: Clip = { ...clip, id: makeId(), startMs: cut };
    const link = nextLink(clip.link);
    if (link) second.link = link;
    else delete second.link;
    main.push({ ...clip, endMs: cut }, second);
  });
  const tracks = timeline.tracks.map((track) => ({
    ...track,
    clips: track.clips.flatMap((clip) => {
      if (!ids.has(clip.id)) return [clip];
      const cut = clip.startMs + at - clip.atMs;
      const second: PlacedClip = { ...withHidden(clip, 0), id: makeId(), startMs: cut, atMs: at };
      const link = nextLink(clip.link);
      if (link) second.link = link;
      else delete second.link;
      return [{ ...clip, endMs: cut }, second];
    }),
  }));
  return { main, tracks };
}

function hiddenAfterCut(track: Track, before: Clip[], after: Clip[], startMs: number, endMs: number): Pick<Track, "hidden"> {
  if (!track.hidden || startMs > 0) return {};
  const [was, now] = [before[0], after[0]];
  const by = !isGap(was) && was.source === now.source && now.startMs > was.startMs ? now.startMs - was.startMs : endMs - startMs;
  return { hidden: track.hidden.map((clip) => ({ ...clip, atMs: clip.atMs - by })) };
}

export function cutSpan(timeline: Timeline, startMs: number, endMs: number, makeId: () => string = newClipId): Timeline | Refusal {
  const start = Math.round(startMs);
  const end = Math.round(endMs);
  if (end <= start) return timeline;
  const locked = lockedIds(timeline);
  if (locked.has(MAIN_TRACK_ID) || clipPlaces(timeline).some((place) => locked.has(place.trackId) && place.endMs > start)) {
    return { refused: "That would change clips on a locked track. Unlock it first.", locked: true };
  }
  const split = splitAt(splitAt(timeline, start, undefined, 1, makeId), end, undefined, 1, makeId);
  const places = clipPlaces(split);
  const inside = (place: ClipPlace) => place.atMs >= start && place.endMs <= end;
  const cutLinks = new Set(places.filter((place) => place.trackId === MAIN_TRACK_ID && inside(place) && place.link).map((place) => place.link as string));
  for (const place of places) {
    if (place.trackId === MAIN_TRACK_ID) continue;
    const touches = place.atMs < end && place.endMs > start;
    if (!touches) continue;
    if (!place.link) return { refused: "It would cut into sound that is not linked to the picture being removed. Move it or link it first.", overlap: true };
    if (!inside(place) || !cutLinks.has(place.link)) return { refused: "It would cut into a clip linked to another picture. Unlink or move it first.", overlap: true };
  }
  const length = end - start;
  const starts = clipStarts(split.main);
  const main = mergeGaps(split.main.filter((clip, index) => !(starts[index] >= start && starts[index] + clipLength(clip) <= end)));
  if (sourceClips(main).length === 0) return { refused: "That would remove every clip." };
  const tracks = split.tracks.map((track) =>
    isMain(track)
      ? track
      : {
          ...track,
          ...hiddenAfterCut(track, timeline.main, main, start, end),
          clips: track.clips.filter((clip) => !(clip.atMs >= start && placedEnd(clip) <= end)).map((clip) => (clip.atMs >= end ? { ...clip, atMs: clip.atMs - length } : clip)),
        },
  );
  return { main, tracks };
}

function liftOut(timeline: Timeline, id: string, startMs: number, endMs: number): Timeline | Refusal {
  const ids = linkedIds(timeline, id);
  const main = mergeGaps(timeline.main.filter((clip) => clip.id !== id));
  if (sourceClips(main).length === 0) return { refused: "That would remove every clip." };
  const early = new Set(clipPlaces(timeline).flatMap((place) => (place.link && place.atMs < endMs ? [place.link] : [])));
  const follows = (clip: PlacedClip) => clip.atMs >= endMs && !(clip.link && early.has(clip.link));
  const result = realign({
    main,
    tracks: timeline.tracks.map((track) =>
      isMain(track)
        ? track
        : { ...track, ...hiddenAfterCut(track, timeline.main, main, startMs, endMs), clips: track.clips.filter((clip) => !ids.has(clip.id)).map((clip) => (follows(clip) ? { ...clip, atMs: clip.atMs - (endMs - startMs) } : clip)) },
    ),
  });
  return result ?? { refused: "A clip that isn’t linked to this one is in the way. Use Leave gap, or move or link that clip first.", overlap: true };
}

export function rippleDelete(timeline: Timeline, id: string, makeId: () => string = newClipId): Timeline | Refusal {
  const places = clipPlaces(timeline);
  const ids = linkedIds(timeline, id);
  const locked = lockedIds(timeline);
  if (places.some((place) => ids.has(place.id) && locked.has(place.trackId))) {
    return { refused: "That would change clips on a locked track. Unlock it first." };
  }
  const onMain = places.find((place) => ids.has(place.id) && place.trackId === MAIN_TRACK_ID);
  if (onMain) {
    const cut = cutSpan(timeline, onMain.atMs, onMain.endMs, makeId);
    return isRefusal(cut) && cut.overlap ? liftOut(timeline, onMain.id, onMain.atMs, onMain.endMs) : cut;
  }
  const gapIndex = timeline.main.findIndex((clip) => clip.id === id && isGap(clip));
  if (gapIndex >= 0) {
    const start = clipStarts(timeline.main)[gapIndex];
    const end = start + clipLength(timeline.main[gapIndex]);
    const cut = cutSpan(timeline, start, end, makeId);
    return isRefusal(cut) && cut.overlap ? liftOut(timeline, id, start, end) : cut;
  }
  const place = places.find((each) => each.id === id);
  if (!place) return timeline;
  const length = place.endMs - place.atMs;
  return {
    ...timeline,
    tracks: timeline.tracks.map((track) => ({
      ...track,
      clips: track.clips.filter((clip) => !ids.has(clip.id)).map((clip) => (track.id === place.trackId && clip.atMs >= place.endMs ? { ...clip, atMs: clip.atMs - length } : clip)),
    })),
  };
}

export function deleteTrackClip(timeline: Timeline, id: string): Timeline | Refusal {
  const ids = linkedIds(timeline, id);
  if ([...ids].some((each) => isLockedClip(timeline, each))) {
    return { refused: "That would change clips on a locked track. Unlock it first." };
  }
  const mainClip = timeline.main.find((clip) => ids.has(clip.id));
  if (mainClip && !canRemove(timeline.main, mainClip.id)) {
    return { refused: "The last clip on Video 1 cannot be deleted. Unlink it first." };
  }
  return {
    main: mainClip ? leaveGap(timeline.main, mainClip.id, newClipId()) : timeline.main,
    tracks: timeline.tracks.map((track) => ({ ...track, clips: track.clips.filter((clip) => !ids.has(clip.id)) })),
  };
}

function snapTarget(ms: number, targets: readonly number[], pxPerMs: number, thresholdPx: number): number | undefined {
  if (pxPerMs <= 0) return undefined;
  let best: number | undefined;
  let bestPx = thresholdPx;
  for (const target of targets) {
    const px = Math.abs(target - ms) * pxPerMs;
    if (px <= bestPx) {
      best = target;
      bestPx = px;
    }
  }
  return best;
}

export function snapMs(ms: number, targets: readonly number[], pxPerMs: number, enabled: boolean = true, thresholdPx: number = 8): number {
  return enabled ? (snapTarget(ms, targets, pxPerMs, thresholdPx) ?? ms) : ms;
}

export function snapTargets(timeline: Timeline, playheadMs: number, except: ReadonlySet<string> = new Set()): number[] {
  const targets = new Set([0, Math.round(playheadMs)]);
  for (const place of clipPlaces(timeline)) {
    if (except.has(place.id)) continue;
    targets.add(place.atMs);
    targets.add(place.endMs);
  }
  return [...targets].sort((a, b) => a - b);
}

export function snapClip(atMs: number, lengthMs: number, targets: readonly number[], pxPerMs: number, enabled: boolean = true): number {
  if (!enabled) return Math.max(0, atMs);
  const start = snapTarget(atMs, targets, pxPerMs, 8);
  const end = snapTarget(atMs + lengthMs, targets, pxPerMs, 8);
  const endAligned = end === undefined ? undefined : end - lengthMs;
  if (start === undefined) return Math.max(0, endAligned ?? atMs);
  if (endAligned === undefined || Math.abs(start - atMs) <= Math.abs(endAligned - atMs)) return Math.max(0, start);
  return Math.max(0, endAligned);
}

export interface HeardClip extends PlacedClip {
  gain: number;
}

export function heardClips(timeline: Timeline): HeardClip[] {
  return timeline.tracks.filter((track) => track.kind === "audio").flatMap((track) => track.clips.map((clip) => ({ ...clip, gain: gainOf(track, clip) })));
}

export function exportAudio(timeline: Timeline): { source: string; startMs: number; endMs: number; atMs: number; gain?: number }[] {
  return heardClips(timeline)
    .filter((clip) => clip.gain > 0)
    .map(({ source, startMs, endMs, atMs, gain }) => ({ source, startMs, endMs, atMs, ...(gain < 1 ? { gain } : {}) }))
    .sort((a, b) => a.atMs - b.atMs);
}

export function setClipSound(timeline: Timeline, ids: ReadonlySet<string>, change: Sound): Timeline {
  return { ...timeline, tracks: timeline.tracks.map((track) => ({ ...track, clips: track.clips.map((clip) => (track.kind === "audio" && ids.has(clip.id) ? withSound(clip, change) : clip)) })) };
}

export function setTrackSound(timeline: Timeline, id: string, change: Sound): Timeline {
  return { ...timeline, tracks: timeline.tracks.map((track) => (track.id === id && track.kind === "audio" ? withSound(track, change) : track)) };
}

export function reconcile(
  timeline: Timeline,
  next: Clip[],
  hasAudio: (source: string) => boolean,
  makeId: () => string = newClipId,
  durationOf: (source: string) => number = () => 0,
  copyId?: string,
): Timeline | null {
  const before = new Map(timeline.main.map((clip) => [clip.id, clip]));
  const mainLinks = new Set(timeline.main.flatMap((clip) => (clip.link ? [clip.link] : [])));
  const seen = new Set<string>();
  const main: Clip[] = [];
  let tracks = timeline.tracks.map((track) => ({ ...track, clips: [...track.clips] }));
  const partnersOf = (link: string) => tracks.flatMap((track) => track.clips.filter((clip) => clip.link === link).map((clip) => ({ track, clip })));
  const added: Clip[] = [];
  for (const clip of next) {
    if (isGap(clip) || !clip.link) {
      main.push(clip);
      if (!isGap(clip) && !before.has(clip.id) && clip.id !== copyId) added.push(clip);
      continue;
    }
    const old = before.get(clip.id);
    if (seen.has(clip.link) || !old) {
      const link = `link-${makeId()}`;
      for (const { track, clip: partner } of partnersOf(clip.link)) track.clips.push({ ...partner, id: makeId(), link });
      main.push({ ...clip, link });
      seen.add(link);
      continue;
    }
    seen.add(clip.link);
    let startBy = clip.startMs - old.startMs;
    let endBy = clip.endMs - old.endMs;
    if (startBy !== 0 || endBy !== 0) {
      for (const { clip: partner } of partnersOf(clip.link)) {
        const shortest = Math.min(MIN_CLIP_MS, clipLength(partner));
        startBy = Math.min(Math.max(startBy, -partner.startMs), clipLength(partner) - shortest);
        const most = durationOf(partner.source);
        if (most > 0) endBy = Math.min(endBy, most - partner.endMs);
        endBy = Math.max(endBy, shortest - (clipLength(partner) - startBy));
      }
      const link = clip.link;
      tracks = tracks.map((track) => ({
        ...track,
        clips: track.clips.map((each) => (each.link === link ? { ...each, startMs: each.startMs + startBy, endMs: each.endMs + endBy } : each)),
      }));
      main.push({ ...clip, startMs: old.startMs + startBy, endMs: old.endMs + endBy });
      continue;
    }
    main.push(clip);
  }
  tracks = tracks.map((track) => ({ ...track, clips: track.clips.filter((clip) => !clip.link || !mainLinks.has(clip.link) || seen.has(clip.link)) }));
  let result = realign({ main, tracks });
  if (!result) return null;
  for (const clip of added) {
    if (!hasAudio(clip.source)) continue;
    const link = `link-${makeId()}`;
    const withLink: Clip[] = result.main.map((each) => (each.id === clip.id ? { ...each, link } : each));
    const at = clipStarts(withLink)[withLink.findIndex((each) => each.id === clip.id)];
    const sound: PlacedClip = { id: makeId(), source: clip.source, startMs: clip.startMs, endMs: clip.endMs, atMs: at, link };
    const free: Track | undefined = result.tracks.find((track) => track.kind === "audio" && !track.locked && !track.clips.some((each) => overlaps(each, sound)));
    const audioTracks = result.tracks.filter((track) => track.kind === "audio");
    const target: Track = free ?? { id: `audio-${makeId()}`, name: `Audio ${audioTracks.length + 1}`, kind: "audio", clips: [] };
    const placed = { ...target, clips: [...target.clips, sound].sort((a, b) => a.atMs - b.atMs) };
    result = { main: withLink, tracks: free ? result.tracks.map((track) => (track.id === target.id ? placed : track)) : [...result.tracks, placed] };
  }
  return result;
}

const withHidden = (clip: PlacedClip, hiddenMs: number): PlacedClip => {
  const rest = { ...clip };
  delete rest.hiddenMs;
  return hiddenMs > 0 ? { ...rest, hiddenMs } : rest;
};

export function shiftUnlinked(timeline: Timeline, byMs: number): Timeline {
  if (byMs === 0) return timeline;
  return {
    ...timeline,
    tracks: timeline.tracks.map((track) => {
      const clips = track.clips.filter((clip) => clip.link);
      const hidden: PlacedClip[] = [];
      for (const clip of [...(track.hidden ?? []), ...track.clips.filter((each) => !each.link)]) {
        const atMs = clip.atMs - byMs;
        const hiddenMs = clip.hiddenMs ?? 0;
        if (atMs + clipLength(clip) <= 0) {
          hidden.push({ ...withHidden(clip, 0), startMs: clip.startMs - hiddenMs, atMs: atMs - hiddenMs });
        } else if (atMs < 0) {
          clips.push({ ...withHidden(clip, hiddenMs - atMs), startMs: clip.startMs - atMs, atMs: 0 });
        } else {
          const free = atMs - Math.max(0, ...clips.map(placedEnd).filter((end) => end <= atMs));
          const back = Math.max(0, Math.min(hiddenMs, -byMs, free));
          clips.push({ ...withHidden(clip, hiddenMs - back), startMs: clip.startMs - back, atMs: atMs - back });
        }
      }
      const rest = { ...track, clips: clips.sort((x, y) => x.atMs - y.atMs) };
      delete rest.hidden;
      return hidden.length > 0 ? { ...rest, hidden } : rest;
    }),
  };
}

export function trimLone(timeline: Timeline, trimmed: Clip, hasAudio: (source: string) => boolean, durationOf: (source: string) => number): Timeline | null {
  const linkedOnly = { ...timeline, tracks: timeline.tracks.map((track) => ({ ...track, clips: track.clips.filter((clip) => clip.link) })) };
  const result = reconcile(linkedOnly, [trimmed], hasAudio, undefined, durationOf);
  if (!result) return null;
  const tracks = result.tracks.map((track, index) => ({ ...track, clips: [...track.clips, ...timeline.tracks[index].clips.filter((clip) => !clip.link)] }));
  return realign(shiftUnlinked({ ...result, tracks }, result.main[0].startMs - timeline.main[0].startMs));
}

export function trimLone(timeline: Timeline, trimmed: Clip, hasAudio: (source: string) => boolean, durationOf: (source: string) => number): Timeline | null {
  const linkedOnly = { ...timeline, tracks: timeline.tracks.map((track) => ({ ...track, clips: track.clips.filter((clip) => clip.link) })) };
  const result = reconcile(linkedOnly, [trimmed], hasAudio, undefined, durationOf);
  if (!result) return null;
  const tracks = result.tracks.map((track, index) => ({ ...track, clips: [...track.clips, ...timeline.tracks[index].clips.filter((clip) => !clip.link)] }));
  return realign(shiftUnlinked({ ...result, tracks }, result.main[0].startMs - timeline.main[0].startMs));
}

export function renameTrack(timeline: Timeline, id: string, name: string): Timeline {
  const trimmed = name.trim();
  if (!trimmed) return timeline;
  return { ...timeline, tracks: timeline.tracks.map((track) => (track.id === id ? { ...track, name: trimmed } : track)) };
}

export function lockTrack(timeline: Timeline, id: string, locked: boolean): Timeline {
  return {
    ...timeline,
    tracks: timeline.tracks.map((track) => {
      if (track.id !== id) return track;
      const rest = { ...track };
      delete rest.locked;
      return locked ? { ...rest, locked: true } : rest;
    }),
  };
}

export function addTrack(timeline: Timeline, kind: TrackKind, makeId: () => string = newClipId): { timeline: Timeline; id: string } {
  const names = new Set(timeline.tracks.map((track) => track.name));
  let number = timeline.tracks.filter((track) => track.kind === kind).length + 1;
  const base = kind === "video" ? "Video" : "Audio";
  while (names.has(`${base} ${number}`)) number++;
  const track: Track = { id: `${kind}-${makeId()}`, name: `${base} ${number}`, kind, clips: [] };
  const tracks = kind === "video" ? [track, ...timeline.tracks] : [...timeline.tracks, track];
  return { timeline: { ...timeline, tracks }, id: track.id };
}

export function removeTrack(timeline: Timeline, id: string): Timeline | Refusal {
  const track = timeline.tracks.find((each) => each.id === id);
  if (!track) return timeline;
  if (isMain(track) || track.id === FIRST_AUDIO_ID) return { refused: `${track.name} always stays.` };
  if (track.clips.length > 0) return { refused: `${track.name} still holds clips. Move or delete them first.` };
  return { ...timeline, tracks: timeline.tracks.filter((each) => each.id !== id) };
}

const lockedIds = (timeline: Timeline) => new Set(timeline.tracks.filter((track) => track.locked).map((track) => track.id));

export function isLockedClip(timeline: Timeline, id: string): boolean {
  return trackOf(timeline, id)?.locked === true;
}

export const trackOf = (timeline: Timeline, id: string): Track | undefined => {
  if (timeline.main.some((clip) => clip.id === id)) return mainTrack(timeline);
  return timeline.tracks.find((track) => track.clips.some((clip) => clip.id === id));
};

export function placeRecording(
  timeline: Timeline,
  trackId: string,
  clip: { source: string; startMs: number; endMs: number },
  atMs: number,
  hasAudio: (source: string) => boolean,
  makeId: () => string = newClipId,
): { timeline: Timeline; id: string } | Refusal {
  const track = timeline.tracks.find((each) => each.id === trackId);
  if (!track || isMain(track) || track.kind !== "video") return { refused: "Choose an extra video track to place the recording on." };
  if (track.locked) return { refused: `${track.name} is locked.` };
  const at = Math.max(0, Math.round(atMs));
  const sound = hasAudio(clip.source);
  const link = sound ? `link-${makeId()}` : undefined;
  const picture: PlacedClip = { id: makeId(), source: clip.source, startMs: Math.round(clip.startMs), endMs: Math.round(clip.endMs), atMs: at, ...(link ? { link } : {}) };
  if (track.clips.some((each) => overlaps(each, picture))) return { refused: `It would overlap another clip on ${track.name}.` };
  let tracks: Track[] = timeline.tracks.map((each) => (each.id === trackId ? { ...each, clips: [...each.clips, picture].sort((a, b) => a.atMs - b.atMs) } : each));
  let next: Timeline = { ...timeline, tracks };
  if (link) {
    const placed: PlacedClip = { ...picture, id: makeId() };
    const free = tracks.find((each) => each.kind === "audio" && !each.locked && !each.clips.some((other) => overlaps(other, placed)));
    if (free) tracks = tracks.map((each) => (each.id === free.id ? { ...each, clips: [...each.clips, placed].sort((a, b) => a.atMs - b.atMs) } : each));
    else {
      const added = addTrack(next, "audio", makeId);
      tracks = added.timeline.tracks.map((each) => (each.id === added.id ? { ...each, clips: [placed] } : each));
    }
    next = { ...timeline, tracks };
  }
  return { timeline: next, id: picture.id };
}

function videoSpans(timeline: Timeline, track: Track): { atMs: number; clip: Clip }[] {
  if (isMain(track)) {
    const starts = clipStarts(timeline.main);
    return timeline.main.flatMap((clip, index) => (isGap(clip) ? [] : [{ atMs: starts[index], clip }]));
  }
  return track.clips.map((clip) => ({ atMs: clip.atMs, clip: { id: clip.id, source: clip.source, startMs: clip.startMs, endMs: clip.endMs } }));
}

export const hasOverlay = (timeline: Timeline) => timeline.tracks.some((track) => track.kind === "video" && !isMain(track) && track.clips.length > 0);

export function flattenPicture(timeline: Timeline): Clip[] {
  if (!hasOverlay(timeline)) return timeline.main;
  const layers = timeline.tracks.filter((track) => track.kind === "video").map((track) => videoSpans(timeline, track));
  const edges = new Set<number>();
  for (const layer of layers) for (const span of layer) {
    edges.add(span.atMs);
    edges.add(span.atMs + clipLength(span.clip));
  }
  const sorted = [...edges].sort((a, b) => a - b);
  const out: Clip[] = [];
  let lastClip: { id: string; endAt: number } | null = null;
  for (let i = 0; i < sorted.length - 1; i++) {
    const from = sorted[i];
    const to = sorted[i + 1];
    let found: { atMs: number; clip: Clip } | undefined;
    for (const layer of layers) {
      found = layer.find((span) => span.atMs <= from && span.atMs + clipLength(span.clip) >= to);
      if (found) break;
    }
    const hit = found;
    const prev = out[out.length - 1];
    if (!hit) {
      if (from === 0 || out.length > 0) {
        if (prev && isGap(prev)) prev.endMs += to - from;
        else out.push({ id: `gap@${from}`, source: "", startMs: 0, endMs: to - from, gap: true });
      }
      lastClip = null;
      continue;
    }
    const startMs = hit.clip.startMs + (from - hit.atMs);
    if (prev && !isGap(prev) && lastClip && lastClip.id === hit.clip.id && lastClip.endAt === from) {
      prev.endMs = startMs + (to - from);
    } else {
      const used = out.some((clip) => clip.id === hit.clip.id);
      out.push({ id: used ? `${hit.clip.id}@${from}` : hit.clip.id, source: hit.clip.source, startMs, endMs: startMs + (to - from) });
    }
    lastClip = { id: hit.clip.id, endAt: to };
  }
  const first = sorted[0] ?? 0;
  if (first > 0) out.unshift({ id: "gap@0", source: "", startMs: 0, endMs: first, gap: true });
  while (out.length > 0 && isGap(out[out.length - 1])) out.pop();
  return out;
}
