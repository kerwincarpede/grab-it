import { memo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { flushSync } from "react-dom";
import { laneAt } from "./clipDrag";
import ClipFilm from "./ClipFilm";
import { clipLength } from "./clips";
import { formatTime } from "./edits";
import { hiddenEnds, sourceName, type Filmstrip, type FilmView } from "./film";
import { editsClip } from "./keys";
import { rangeLabel } from "./ruler";
import type { SourceMeta } from "./sources";
import TimelineRow from "./TimelineRow";
import TrackHead, { type TrackHeadProps } from "./TrackHead";
import { END_MARGIN_MS, isRefusal, moveInTime, placedEnd, snapClip, snapTargets, type PlacedClip, type Timeline, type Track } from "./tracks";
import { heardLevel } from "./volume";

export interface Drop {
  trackId: string;
  refused: boolean;
}

export interface TrackRowProps extends Omit<TrackHeadProps, "selected" | "onSelect"> {
  track: Track;
  timeline: Timeline;
  durationMs: number;
  offsetMs: number;
  endMs: number;
  playheadAt: () => number;
  selected: ReadonlySet<string>;
  selectedTrackId: string | null;
  drop: Drop | null;
  named: boolean;
  films: Record<string, Filmstrip>;
  meta: Record<string, SourceMeta>;
  missing: ReadonlySet<string>;
  view: FilmView | null;
  onDrop: (drop: Drop | null) => void;
  onSelect: (id: string, adding: boolean) => void;
  onMove: (id: string, atMs: number, toTrack?: string) => void;
  onSelectTrack: (trackId: string) => void;
}

export const OVERLAY_LANE_PX = 36;

const SLIVER_PX = 6;

const percent = (ms: number, durationMs: number) => `${durationMs > 0 ? (ms / durationMs) * 100 : 0}%`;

interface Drag {
  id: string;
  x: number;
  atMs: number;
  width: number;
  top: number;
}

function TrackRow({
  track,
  timeline,
  durationMs,
  offsetMs,
  endMs,
  playheadAt,
  selected,
  selectedTrackId,
  drop,
  named,
  films,
  meta,
  missing,
  view,
  onDrop,
  onSelect,
  onMove,
  onSelectTrack,
  ...head
}: TrackRowProps) {
  const limit = Math.min(durationMs, offsetMs + endMs);
  const laneRef = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [draft, setDraft] = useState<{ atMs: number; y: number; toTrack?: string; refused: boolean } | null>(null);

  const begin = (event: PointerEvent<HTMLElement>, clip: PlacedClip) => {
    event.preventDefault();
    event.stopPropagation();
    if (track.locked) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    onSelect(clip.id, event.shiftKey);
    if (event.shiftKey) return;
    const box = laneRef.current?.getBoundingClientRect();
    setDrag({ id: clip.id, x: event.clientX, atMs: clip.atMs, width: box?.width ?? 0, top: event.currentTarget.closest(".track-row")?.getBoundingClientRect().top ?? 0 });
  };

  const move = (event: PointerEvent<HTMLElement>) => {
    if (!drag || drag.width <= 0) return;
    const clip = track.clips.find((each) => each.id === drag.id);
    if (!clip) return;
    const pxPerMs = drag.width / Math.max(1, durationMs);
    const raw = drag.atMs + (event.clientX - drag.x) / pxPerMs;
    const snapped = snapClip(raw, clipLength(clip), snapTargets(timeline, playheadAt(), new Set([clip.id])), pxPerMs, !event.shiftKey);
    const atMs = Math.round(Math.min(snapped, Math.max(0, limit - offsetMs - END_MARGIN_MS)));
    const lane = laneAt(event.clientY, track.kind);
    const toTrack = lane && lane.id !== track.id ? lane.id : undefined;
    const refused = isRefusal(moveInTime(timeline, clip.id, atMs, toTrack, endMs));
    setDraft({ atMs, y: toTrack && lane ? lane.top - drag.top : 0, toTrack, refused });
    if (drop?.trackId !== (toTrack ?? track.id) || drop.refused !== refused) onDrop({ trackId: toTrack ?? track.id, refused });
  };

  const end = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    if (drag && draft && event.type !== "pointercancel" && (draft.atMs !== drag.atMs || draft.toTrack)) onMove(drag.id, draft.atMs, draft.toTrack);
    setDrag(null);
    setDraft(null);
    onDrop(null);
  };

  const keys = (clip: PlacedClip) => (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      onSelect(clip.id, false);
    } else if (editsClip(event)) {
      flushSync(() => onSelect(clip.id, false));
    }
  };

  const label = track.kind === "audio" ? "Audio track" : "Video track";
  const here = drop?.trackId === track.id ? (drop.refused ? "refused" : "true") : undefined;
  return (
    <TimelineRow
      className="track-row"
      data-track-id={track.id}
      data-kind={track.kind}
      data-locked={track.locked ? "true" : undefined}
      data-muted={track.muted ? "true" : undefined}
      data-drop={here}
      data-dragging={draft ? "true" : undefined}
      head={<TrackHead track={track} selected={selectedTrackId === track.id} onSelect={onSelectTrack} {...head} />}
    >
      <div className="track-lane" ref={laneRef} role="listbox" aria-label={`${label} ${track.name}`} aria-orientation="horizontal" aria-multiselectable="true">
        {track.clips.map((clip) => {
          const moving = drag?.id === clip.id ? draft : null;
          const at = moving?.atMs ?? clip.atMs;
          const gone = missing.has(clip.source);
          const text = `${clip.source}${gone ? " (missing)" : ""}, ${formatTime(clipLength(clip))} at ${formatTime(at)}${clip.link ? ", linked" : ""}`;
          const past = offsetMs + at >= limit;
          const shownMs = Math.min(placedEnd(clip) - clip.atMs, limit - offsetMs - at);
          const film = track.kind === "video" && !gone ? films[clip.source] : undefined;
          const size = meta[clip.source] as SourceMeta | undefined;
          const heard = heardLevel(track, clip);
          const hidden = past ? { start: 0, end: 0 } : hiddenEnds(offsetMs + at, shownMs, view);
          return (
            <div
              key={clip.id}
              className="track-clip"
              role="option"
              tabIndex={track.locked ? -1 : 0}
              aria-disabled={track.locked ? true : undefined}
              aria-selected={selected.has(clip.id)}
              aria-label={text}
              title={`${gone ? "Missing: " : ""}${sourceName(clip.source)}, ${formatTime(clipLength(clip))}`}
              data-missing={gone ? "true" : undefined}
              data-linked={clip.link ? "true" : undefined}
              data-past-end={past ? "true" : undefined}
              data-quiet={heard.gain === 0 ? "true" : undefined}
              data-moving={moving ? (moving.refused ? "refused" : "true") : undefined}
              style={{
                ...(past ? { left: `calc(${percent(limit, durationMs)} - ${SLIVER_PX}px)`, width: `${SLIVER_PX}px` } : { left: percent(offsetMs + at, durationMs), width: percent(shownMs, durationMs) }),
                ...(moving?.y ? { transform: `translateY(${moving.y}px)` } : {}),
              }}
              onPointerDown={(event) => begin(event, clip)}
              onPointerMove={move}
              onPointerUp={end}
              onPointerCancel={end}
              onKeyDown={track.locked ? undefined : keys(clip)}
            >
              {film && size && view && !past && (
                <ClipFilm
                  strip={film}
                  aspect={size.width / size.height}
                  height={OVERLAY_LANE_PX}
                  atMs={offsetMs + clip.atMs}
                  startMs={clip.startMs}
                  endMs={clip.startMs + shownMs}
                  sourceMs={size.durationMs}
                  view={view}
                />
              )}
              <span className="clip-name" style={{ left: hidden.start }}>
                {gone ? `Missing: ${sourceName(clip.source)}` : rangeLabel(clip.startMs, clip.endMs)}
                {named && !gone && <span className="clip-source"> {sourceName(clip.source)}</span>}
              </span>
              {heard.label && <span className="clip-volume" style={{ right: hidden.end }}>{heard.label}</span>}
            </div>
          );
        })}
      </div>
    </TimelineRow>
  );
}

export default memo(TrackRow);
