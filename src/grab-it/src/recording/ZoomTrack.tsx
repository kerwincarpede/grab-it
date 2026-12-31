import { memo, useRef, useState, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { formatTime } from "./edits";
import { hiddenEnds, type FilmView } from "./film";
import TimelineRow from "./TimelineRow";
import { MIN_ZOOM_MS, moveZoom, removeZoom, resizeZoom, zoomLabel, type Zoom } from "./zooms";

interface ZoomTrackProps {
  durationMs: number;
  originMs: number;
  zooms: Zoom[];
  view: FilmView | null;
  selectedId: string | null;
  room?: (id: string) => { low: number; high: number };
  canPlace?: (zoom: Zoom) => boolean;
  onSelect: (id: string | null) => void;
  onPreview: (zooms: Zoom[]) => void;
  onCommit: (zooms: Zoom[]) => void;
  onAdd: (ms: number) => void;
  onSeek: (ms: number) => void;
}

type DragKind = "move" | "start" | "end";

interface Drag {
  id: string;
  kind: DragKind;
  fromMs: number;
  from: Zoom;
  moved: Zoom | null;
}

const KEY_STEP_MS = 100;

const percent = (ms: number, durationMs: number) => `${durationMs > 0 ? (ms / durationMs) * 100 : 0}%`;

function ZoomTrack({ durationMs, originMs, zooms, view, selectedId, room, canPlace, onSelect, onPreview, onCommit, onAdd, onSeek }: ZoomTrackProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  const [dragging, setDragging] = useState(false);

  const msAt = (clientX: number) => {
    const rect = trackRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    const share = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    return Math.round(share * durationMs);
  };

  const startDrag = (event: PointerEvent<HTMLElement>, zoom: Zoom, kind: DragKind) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture?.(event.pointerId);
    event.currentTarget.closest<HTMLElement>(".zoom-segment")?.focus();
    onSelect(zoom.id);
    drag.current = { id: zoom.id, kind, fromMs: msAt(event.clientX), from: zoom, moved: null };
    setDragging(true);
  };

  const editSpan = (base: Zoom[], zoom: Zoom, kind: DragKind, ms: number) => {
    const bounds = room?.(zoom.id);
    if (!bounds) return kind === "move" ? moveZoom(base, zoom.id, ms, durationMs) : resizeZoom(base, zoom.id, kind, ms, durationMs);
    if (bounds.high - bounds.low < MIN_ZOOM_MS) return base;
    const start = Math.max(bounds.low, Math.min(ms, bounds.high - (zoom.endMs - zoom.startMs)));
    const next = kind === "move"
      ? moveZoom(base, zoom.id, start, bounds.high)
      : resizeZoom(base, zoom.id, kind, Math.max(bounds.low, Math.min(ms, bounds.high)), bounds.high);
    const candidate = next.find((each) => each.id === zoom.id);
    return candidate && canPlace?.(candidate) === false ? base : next;
  };

  const placed = (zoom: Zoom) => zooms.map((each) => (each.id === zoom.id ? zoom : each));

  const move = (event: PointerEvent<HTMLElement>) => {
    const current = drag.current;
    if (!current) return;
    const ms = msAt(event.clientX);
    const zoom = current.from;
    const next = editSpan(placed(zoom), zoom, current.kind, current.kind === "move" ? zoom.startMs + ms - current.fromMs : ms);
    onPreview(next);
    const changed = next.find((each) => each.id === current.id);
    if (!changed) return;
    current.moved = changed;
    onSeek(current.kind === "end" ? changed.endMs : changed.startMs);
  };

  const endDrag = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    const current = drag.current;
    drag.current = null;
    setDragging(false);
    if (current?.moved) onCommit(placed(current.moved));
  };

  const keys = (zoom: Zoom) => (event: KeyboardEvent<HTMLElement>) => {
    const step = event.shiftKey ? KEY_STEP_MS * 10 : KEY_STEP_MS;
    switch (event.key) {
      case "Delete":
      case "Backspace":
        event.preventDefault();
        onSelect(null);
        onCommit(removeZoom(zooms, zoom.id));
        return;
      case "ArrowLeft":
      case "ArrowRight": {
        event.preventDefault();
        const next = editSpan(zooms, zoom, "move", zoom.startMs + (event.key === "ArrowLeft" ? -step : step));
        onCommit(next);
        return;
      }
      case "Escape":
        event.preventDefault();
        onSelect(null);
        return;
    }
  };

  const addAt = (event: MouseEvent<HTMLElement>) => {
    if (event.target !== event.currentTarget) return;
    onAdd(msAt(event.clientX));
  };

  return (
    <TimelineRow className="zoom-row" head={<span className="track-name">Zooms</span>}>
    <div
      ref={trackRef}
      className="zoom-track"
      data-testid="zoom-track"
      data-dragging={dragging ? "true" : undefined}
      onDoubleClick={addAt}
      onPointerDown={(event) => event.target === event.currentTarget && onSelect(null)}
      onPointerMove={move}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
    >
      {zooms.length === 0 && <span className="zoom-track-hint">Double-click to add a zoom</span>}
      {zooms.map((zoom) => {
        const selected = zoom.id === selectedId;
        const hidden = hiddenEnds(zoom.startMs, zoom.endMs - zoom.startMs, view);
        const label = `${zoomLabel(zoom)}, ${formatTime(zoom.startMs - originMs)} to ${formatTime(zoom.endMs - originMs)}`;
        return (
          <div
            key={zoom.id}
            className={`zoom-segment ${zoom.focus.kind}`}
            data-testid="zoom-segment"
            role="button"
            tabIndex={0}
            aria-label={label}
            aria-pressed={selected}
            title={label}
            style={{ left: percent(zoom.startMs, durationMs), width: percent(zoom.endMs - zoom.startMs, durationMs) }}
            onPointerDown={(event) => startDrag(event, zoom, "move")}
            onFocus={() => onSelect(zoom.id)}
            onKeyDown={keys(zoom)}
          >
            <div className="zoom-edge start" data-testid="zoom-edge-start" onPointerDown={(event) => startDrag(event, zoom, "start")} />
            <span className="zoom-segment-label" style={{ marginLeft: hidden.start, marginRight: hidden.end }}>
              {zoom.scale}×<span className="zoom-segment-kind"> {zoom.focus.kind === "cursor" ? "Cursor" : "Area"}</span>
            </span>
            <div className="zoom-edge end" data-testid="zoom-edge-end" onPointerDown={(event) => startDrag(event, zoom, "end")} />
          </div>
        );
      })}
    </div>
    </TimelineRow>
  );
}

export default memo(ZoomTrack);
