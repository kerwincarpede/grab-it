import { useRef, useState, type PointerEvent } from "react";
import { isComposing } from "../app/composing";
import { clipLength } from "./clips";
import { formatTime } from "./edits";
import { END_MARGIN_MS, FIRST_AUDIO_ID, isMain, placedEnd, snapClip, snapTargets, type PlacedClip, type Timeline, type Track } from "./tracks";

interface TrackRowsProps {
  timeline: Timeline;
  durationMs: number;
  offsetMs: number;
  endMs: number;
  currentMs: number;
  selected: ReadonlySet<string>;
  onSelect: (id: string, adding: boolean) => void;
  onMove: (id: string, atMs: number, toTrack?: string) => void;
  onRename: (trackId: string, name: string) => void;
  onLock: (trackId: string, locked: boolean) => void;
  onRemove?: (trackId: string) => void;
  placement?: "above" | "below";
  selectedTrackId?: string | null;
  onSelectTrack?: (trackId: string) => void;
}

function rowAt(y: number): string | undefined {
  for (const row of document.querySelectorAll<HTMLElement>(".track-row[data-track-id]")) {
    const box = row.getBoundingClientRect();
    if (box.height > 0 && y >= box.top && y < box.bottom) return row.dataset.trackId;
  }
  return undefined;
}

const percent = (ms: number, durationMs: number) => `${durationMs > 0 ? (ms / durationMs) * 100 : 0}%`;

const SLIVER_PX = 6;

type Drag = { id: string; x: number; atMs: number; width: number; moved: boolean };

export default function TrackRows(props: TrackRowsProps) {
  const { timeline, placement = "below" } = props;
  const mainAt = timeline.tracks.findIndex(isMain);
  const shown = timeline.tracks.filter((track, index) => !isMain(track) && (placement === "above" ? index < mainAt : index > mainAt));
  const main = timeline.tracks[mainAt];
  return (
    <div className="track-rows" data-placement={placement}>
      {shown.map((track) => (
        <TrackRow key={track.id} {...props} track={track} />
      ))}
      {placement === "above" && main && <TrackRow {...props} track={main} onRemove={undefined} onSelectTrack={undefined} />}
    </div>
  );
}

function LockButton({ track, onLock }: { track: Track; onLock: TrackRowsProps["onLock"] }) {
  return (
    <button
      type="button"
      className="track-lock"
      aria-pressed={track.locked === true}
      aria-label={`${track.locked ? "Unlock" : "Lock"} ${track.name}`}
      title={track.locked ? "Locked: edits leave this track alone" : "Lock this track"}
      onClick={() => onLock(track.id, !track.locked)}
    >
      {track.locked ? "Locked" : "Lock"}
    </button>
  );
}

function TrackRow({ track, timeline, durationMs, offsetMs, endMs, currentMs, selected, onSelect, onMove, onRename, onLock, onRemove, selectedTrackId, onSelectTrack }: TrackRowsProps & { track: Track }) {
  const limit = Math.min(durationMs, offsetMs + endMs);
  const rowRef = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [draftAt, setDraftAt] = useState<number | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(track.name);
  const cancelled = useRef(false);

  const begin = (event: PointerEvent<HTMLElement>, clip: PlacedClip) => {
    event.preventDefault();
    event.stopPropagation();
    if (track.locked) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    onSelect(clip.id, event.shiftKey);
    if (event.shiftKey) return;
    setDrag({ id: clip.id, x: event.clientX, atMs: clip.atMs, width: rowRef.current?.getBoundingClientRect().width ?? 0, moved: false });
  };

  const move = (event: PointerEvent<HTMLElement>) => {
    if (!drag || drag.width <= 0) return;
    const clip = track.clips.find((each) => each.id === drag.id);
    if (!clip) return;
    const pxPerMs = drag.width / Math.max(1, durationMs);
    const raw = drag.atMs + (event.clientX - drag.x) / pxPerMs;
    const at = snapClip(raw, clipLength(clip), snapTargets(timeline, currentMs, new Set([clip.id])), pxPerMs, !event.shiftKey);
    if (!drag.moved) setDrag({ ...drag, moved: true });
    setDraftAt(Math.round(Math.min(at, Math.max(0, limit - offsetMs - END_MARGIN_MS))));
  };

  const end = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    const over = drag?.moved ? rowAt(event.clientY) : undefined;
    const toTrack = over && over !== track.id ? over : undefined;
    if (drag?.moved && draftAt !== null && (draftAt !== drag.atMs || toTrack)) onMove(drag.id, draftAt, toTrack);
    setDrag(null);
    setDraftAt(null);
  };

  const main = isMain(track);
  const label = track.kind === "audio" ? "Audio track" : "Video track";
  return (
    <div className={main ? "track-row track-row-main" : "track-row"} data-track-id={main ? undefined : track.id} data-selected={selectedTrackId === track.id ? "true" : undefined} data-kind={track.kind} data-locked={track.locked ? "true" : undefined}>
      <div className="track-head">
        {renaming ? (
          <input
            className="track-name-input"
            aria-label={`Rename ${track.name}`}
            value={name}
            autoFocus
            onChange={(event) => setName(event.target.value)}
            onBlur={() => {
              setRenaming(false);
              if (!cancelled.current) onRename(track.id, name);
              cancelled.current = false;
            }}
            onKeyDown={(event) => {
              if (isComposing(event.nativeEvent)) return;
              if (event.key === "Enter") event.currentTarget.blur();
              if (event.key === "Escape") {
                event.stopPropagation();
                cancelled.current = true;
                setName(track.name);
                setRenaming(false);
              }
            }}
          />
        ) : (
          <span
            className="track-name"
            title={track.kind === "video" && !main ? "Click to place recordings here; double-click to rename" : "Double-click to rename"}
            onClick={() => track.kind === "video" && onSelectTrack?.(track.id)}
            onDoubleClick={() => {
              cancelled.current = false;
              setName(track.name);
              setRenaming(true);
            }}
          >
            {track.name}
          </span>
        )}
        <LockButton track={track} onLock={onLock} />
        {onRemove && track.clips.length === 0 && track.id !== FIRST_AUDIO_ID && (
          <button type="button" className="track-remove" aria-label={`Remove ${track.name}`} title="Remove this empty track" onClick={() => onRemove(track.id)}>
            Remove
          </button>
        )}
      </div>
      {!main && <div className="track-lane" ref={rowRef} role="listbox" aria-label={`${label} ${track.name}`} aria-orientation="horizontal" aria-multiselectable="true">
        {track.clips.map((clip) => {
          const at = drag?.id === clip.id && draftAt !== null ? draftAt : clip.atMs;
          const text = `${clip.source}, ${formatTime(clipLength(clip))} at ${formatTime(at)}${clip.link ? ", linked" : ""}`;
          return (
            <div
              key={clip.id}
              className="track-clip"
              role="option"
              tabIndex={track.locked ? -1 : 0}
              aria-disabled={track.locked ? true : undefined}
              aria-selected={selected.has(clip.id)}
              aria-label={text}
              title={track.locked ? `${text}. ${track.name} is locked` : `${text}. ${clip.link ? "Unlink to move it on its own" : "Drag to move, or onto another track of its kind; Shift turns off snapping"}; Shift-click adds to the selection`}
              data-linked={clip.link ? "true" : undefined}
              data-past-end={offsetMs + at >= limit ? "true" : undefined}
              style={
                offsetMs + at >= limit
                  ? { left: `calc(${percent(limit, durationMs)} - ${SLIVER_PX}px)`, width: `${SLIVER_PX}px` }
                  : { left: percent(offsetMs + at, durationMs), width: percent(Math.min(placedEnd(clip) - clip.atMs, limit - offsetMs - at), durationMs) }
              }
              onPointerDown={(event) => begin(event, clip)}
              onPointerMove={move}
              onPointerUp={end}
              onPointerCancel={end}
            >
              <span className="clip-name">{clip.source}</span>
            </div>
          );
        })}
      </div>}
    </div>
  );
}
