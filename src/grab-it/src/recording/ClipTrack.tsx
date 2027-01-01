import { memo, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { flushSync } from "react-dom";
import ClipFilm from "./ClipFilm";
import { clipLength, clipStarts, isGap, toSource, trimClip, type Clip } from "./clips";
import { formatTime } from "./edits";
import { hiddenPx, sourceName, type Filmstrip, type FilmView } from "./film";
import { editsClip } from "./keys";
import { rangeLabel } from "./ruler";
import type { SourceMeta } from "./sources";

interface ClipTrackProps {
  clips: Clip[];
  durationMs: number;
  meta: Record<string, SourceMeta>;
  films: Record<string, Filmstrip>;
  view: FilmView | null;
  named: boolean;
  missing: ReadonlySet<string>;
  selected: ReadonlySet<string>;
  onSelect: (id: string, adding?: boolean) => void;
  onTrimPreview: (clips: Clip[]) => void;
  onTrimCommit: (clips: Clip[]) => void;
  onMove: (id: string, to: number) => void;
  locked: boolean;
  children?: ReactNode;
}

type Drag = { kind: "start" | "end"; id: string; x: number; ms: number; width: number; durationMs: number } | { kind: "move"; id: string; x: number; by: number; moved: boolean; to: number };

const DRAG_FROM_PX = 3;

const EDGES = ["start", "end"] as const;
const NO_EDGES: readonly (typeof EDGES)[number][] = [];

const percent = (ms: number, durationMs: number) => `${durationMs > 0 ? (ms / durationMs) * 100 : 0}%`;

export const MAIN_LANE_PX = 48;

function ClipTrack({
  clips,
  durationMs,
  meta,
  films,
  view,
  named,
  missing,
  selected,
  onSelect,
  onTrimPreview,
  onTrimCommit,
  onMove,
  locked,
  children,
}: ClipTrackProps) {
  const rowRef = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const trimmed = useRef<((latest: Clip[]) => Clip[]) | null>(null);
  const starts = clipStarts(clips);

  const msAt = (clientX: number) => {
    const rect = rowRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    return Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)) * durationMs;
  };

  const begin = (event: PointerEvent<HTMLElement>, next: Drag) => {
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture?.(event.pointerId);
    onSelect(next.id, event.shiftKey);
    if (event.shiftKey) return;
    setDrag(next);
  };

  const beginEdge = (event: PointerEvent<HTMLElement>, clip: Clip, kind: "start" | "end") => {
    const width = rowRef.current?.getBoundingClientRect().width ?? 0;
    begin(event, { kind, id: clip.id, x: event.clientX, ms: kind === "start" ? clip.startMs : clip.endMs, width, durationMs });
  };

  const move = (event: PointerEvent<HTMLElement>) => {
    if (!drag || locked) return;
    if (drag.kind === "move") {
      const index = clips.findIndex((clip) => clip.id === drag.id);
      const width = rowRef.current?.getBoundingClientRect().width ?? 0;
      const pxPerMs = width / Math.max(1, durationMs);
      const low = -(starts[index] ?? 0) * pxPerMs;
      const high = low + width - (index < 0 ? 0 : clipLength(clips[index])) * pxPerMs;
      const by = Math.min(high, Math.max(low, event.clientX - drag.x));
      const target = toSource(clips, msAt(event.clientX));
      if (drag.moved || Math.abs(event.clientX - drag.x) >= DRAG_FROM_PX) setDrag({ ...drag, by, moved: true, to: target?.index ?? drag.to });
      return;
    }
    if (drag.width <= 0) return;
    const clip = clips.find((each) => each.id === drag.id);
    if (!clip) return;
    const ms = drag.ms + ((event.clientX - drag.x) / drag.width) * drag.durationMs;
    const { id, kind } = drag;
    const longest = (meta[clip.source] as SourceMeta | undefined)?.durationMs || clip.endMs;
    trimmed.current = (latest) => trimClip(latest, id, kind, ms, longest);
    onTrimPreview(trimmed.current(clips));
  };

  const end = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    if (!locked && drag?.kind === "move" && drag.moved) {
      const target = toSource(clips, msAt(event.clientX));
      if (target) onMove(drag.id, target.index);
    } else if (!locked && drag && drag.kind !== "move" && trimmed.current) {
      onTrimCommit(trimmed.current(clips));
    }
    trimmed.current = null;
    setDrag(null);
  };

  const keys = (clip: Clip) => (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      onSelect(clip.id);
    } else if (editsClip(event)) {
      flushSync(() => onSelect(clip.id));
    }
  };

  const dragged = drag?.kind === "move" && drag.moved ? drag : null;
  const from = dragged ? clips.findIndex((clip) => clip.id === dragged.id) : -1;
  const lands = !dragged || from < 0 || dragged.to === from ? null : dragged.to > from ? starts[dragged.to] + clipLength(clips[dragged.to]) : starts[dragged.to];

  return (
    <div className="clip-track" ref={rowRef} role="listbox" aria-label="Clips" aria-orientation="horizontal" aria-multiselectable="true">
      {clips.map((clip, index) => {
        const gap = isGap(clip);
        const edges = gap || locked ? NO_EDGES : EDGES;
        const gone = !gap && missing.has(clip.source);
        const film = gap || gone ? undefined : films[clip.source];
        const size = meta[clip.source] as SourceMeta | undefined;
        const label = gap ? `Gap, ${formatTime(clipLength(clip))}` : `${clip.source}${gone ? " (missing)" : ""}, ${formatTime(clipLength(clip))}`;
        return (
          <div
            key={clip.id}
            className="clip"
            role="option"
            tabIndex={locked ? -1 : 0}
            aria-disabled={locked || undefined}
            aria-selected={selected.has(clip.id)}
            aria-label={label}
            aria-description={`at ${formatTime(starts[index])}`}
            title={gap ? label : `${gone ? "Missing: " : ""}${sourceName(clip.source)}, ${formatTime(clipLength(clip))}`}
            data-fixed={locked ? "true" : undefined}
            data-missing={gone ? "true" : undefined}
            data-gap={gap ? "true" : undefined}
            data-linked={clip.link ? "true" : undefined}
            data-dragged={dragged?.id === clip.id ? "true" : undefined}
            style={{
              left: percent(starts[index], durationMs),
              width: percent(clipLength(clip), durationMs),
              ...(dragged?.id === clip.id ? { transform: `translateX(${dragged.by}px)` } : {}),
            }}
            onPointerDown={locked ? undefined : (event) => begin(event, { kind: "move", id: clip.id, x: event.clientX, by: 0, moved: false, to: index })}
            onPointerMove={move}
            onPointerUp={end}
            onPointerCancel={end}
            onKeyDown={locked ? undefined : keys(clip)}
          >
            {film && size && view && (
              <ClipFilm strip={film} aspect={size.width / size.height} height={MAIN_LANE_PX} atMs={starts[index]} startMs={clip.startMs} endMs={clip.endMs} sourceMs={size.durationMs} view={view} />
            )}
            <span className="clip-name" style={{ left: hiddenPx(starts[index], clipLength(clip), view) }}>{gap ? "Gap" : gone ? `Missing: ${sourceName(clip.source)}` : rangeLabel(clip.startMs, clip.endMs)}{named && !gap && !gone && <span className="clip-source"> {sourceName(clip.source)}</span>}</span>
            {edges.map((edge) => (
              <div
                key={edge}
                className={`clip-edge ${edge}`}
                aria-hidden="true"
                onPointerDown={(event) => beginEdge(event, clip, edge)}
                onPointerMove={move}
                onPointerUp={end}
                onPointerCancel={end}
              />
            ))}
          </div>
        );
      })}
      {lands !== null && <div className="clip-lands" data-testid="clip-lands" style={{ left: percent(lands, durationMs) }} />}
      {children}
    </div>
  );
}

export default memo(ClipTrack);
