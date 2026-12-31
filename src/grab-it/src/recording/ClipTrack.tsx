import { memo, useRef, useState, type PointerEvent, type ReactNode } from "react";
import ClipFilm from "./ClipFilm";
import { clipLength, clipStarts, isGap, toSource, trimClip, type Clip } from "./clips";
import { formatTime } from "./edits";
import { sourceName, type Filmstrip, type FilmView } from "./film";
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
  selectedId: string | null;
  onSelect: (id: string, adding?: boolean) => void;
  onTrimPreview: (clips: Clip[]) => void;
  onTrimCommit: (clips: Clip[]) => void;
  onMove: (id: string, to: number) => void;
  locked: boolean;
  children?: ReactNode;
}

type Drag = { kind: "start" | "end"; id: string; x: number; ms: number; width: number; durationMs: number } | { kind: "move"; id: string; moved: boolean };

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
  selectedId,
  onSelect,
  onTrimPreview,
  onTrimCommit,
  onMove,
  locked,
  children,
}: ClipTrackProps) {
  const rowRef = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const moved = useRef<Clip[] | null>(null);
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
      if (!drag.moved) setDrag({ ...drag, moved: true });
      return;
    }
    if (drag.width <= 0) return;
    const clip = clips.find((each) => each.id === drag.id);
    if (!clip) return;
    const ms = drag.ms + ((event.clientX - drag.x) / drag.width) * drag.durationMs;
    const next = trimClip(clips, drag.id, drag.kind, ms, (meta[clip.source] as SourceMeta | undefined)?.durationMs || clip.endMs);
    moved.current = next;
    onTrimPreview(next);
  };

  const end = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    if (!locked && drag?.kind === "move" && drag.moved) {
      const target = toSource(clips, msAt(event.clientX));
      if (target) onMove(drag.id, target.index);
    } else if (!locked && drag && drag.kind !== "move" && moved.current) {
      onTrimCommit(moved.current);
    }
    moved.current = null;
    setDrag(null);
  };

  return (
    <div className="clip-track" ref={rowRef} role="listbox" aria-label="Clips" aria-orientation="horizontal">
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
            aria-selected={clip.id === selectedId}
            aria-label={label}
            title={locked ? label : gap ? `${label}. Delete closes it` : `${label}. Drag to reorder; Alt+Left or Right moves it, Delete removes it, Shift+Delete leaves a gap`}
            data-fixed={locked ? "true" : undefined}
            data-missing={gone ? "true" : undefined}
            data-gap={gap ? "true" : undefined}
            data-linked={clip.link ? "true" : undefined}
            style={{ left: percent(starts[index], durationMs), width: percent(clipLength(clip), durationMs) }}
            onPointerDown={locked ? undefined : (event) => begin(event, { kind: "move", id: clip.id, moved: false })}
            onPointerMove={move}
            onPointerUp={end}
            onPointerCancel={end}
            onFocus={locked ? undefined : () => onSelect(clip.id)}
          >
            {film && size && view && (
              <ClipFilm strip={film} aspect={size.width / size.height} height={MAIN_LANE_PX} atMs={starts[index]} startMs={clip.startMs} endMs={clip.endMs} sourceMs={size.durationMs} view={view} />
            )}
            <span className="clip-name">{gap ? "Gap" : gone ? `Missing: ${sourceName(clip.source)}` : rangeLabel(clip.startMs, clip.endMs)}{named && !gap && !gone && <span className="clip-source"> {sourceName(clip.source)}</span>}</span>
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
      {children}
    </div>
  );
}

export default memo(ClipTrack);
