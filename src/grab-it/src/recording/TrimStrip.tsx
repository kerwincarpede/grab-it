import { useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { clampTrim, formatTime, MIN_CLIP_MS, type Trim } from "./edits";
import { hiddenPx, type FilmView } from "./film";

interface TrimStripProps {
  durationMs: number;
  trim: Trim;
  trimmable: boolean;
  onSeek: (ms: number) => void;
  onTrimPreview: (trim: Trim) => void;
  onTrimCommit: (trim: Trim) => void;
  label: string;
  view: FilmView | null;
  marks: ReactNode;
  children?: ReactNode;
}

type Edge = "start" | "end";

const KEY_STEP_MS = 100;

const percent = (ms: number, durationMs: number) => `${durationMs > 0 ? (ms / durationMs) * 100 : 0}%`;

export default function TrimStrip({ durationMs, trim, trimmable, onSeek, onTrimPreview, onTrimCommit, label, view, marks, children }: TrimStripProps) {
  const stripRef = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState<Edge | "seek" | null>(null);
  const moved = useRef<Trim | null>(null);

  const msAt = (clientX: number) => {
    const rect = stripRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    return Math.round(Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)) * durationMs);
  };

  const moveEdge = (edge: Edge, ms: number): Trim =>
    clampTrim(edge === "start" ? { startMs: Math.min(ms, trim.endMs - MIN_CLIP_MS), endMs: trim.endMs } : { startMs: trim.startMs, endMs: ms }, durationMs);

  const preview = (next: Trim) => {
    moved.current = next;
    onTrimPreview(next);
  };

  const settle = () => {
    if (moved.current) onTrimCommit(moved.current);
    moved.current = null;
  };

  const start = (event: PointerEvent<HTMLElement>, kind: Edge | "seek") => {
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture?.(event.pointerId);
    setDragging(kind);
    if (kind === "seek") onSeek(msAt(event.clientX));
    else event.currentTarget.focus();
  };

  const drag = (event: PointerEvent<HTMLElement>) => {
    if (!dragging) return;
    const ms = msAt(event.clientX);
    if (dragging === "seek") onSeek(ms);
    else preview(moveEdge(dragging, ms));
  };

  const end = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    if (dragging && dragging !== "seek") settle();
    setDragging(null);
  };

  const keys = (edge: Edge) => (event: KeyboardEvent<HTMLElement>) => {
    const step = event.shiftKey ? KEY_STEP_MS * 10 : KEY_STEP_MS;
    const at = edge === "start" ? trim.startMs : trim.endMs;
    let ms: number;
    switch (event.key) {
      case "ArrowLeft":
      case "ArrowDown":
        ms = at - step;
        break;
      case "ArrowRight":
      case "ArrowUp":
        ms = at + step;
        break;
      case "Home":
        ms = 0;
        break;
      case "End":
        ms = durationMs;
        break;
      default:
        return;
    }
    event.preventDefault();
    preview(moveEdge(edge, ms));
  };

  const handle = (edge: Edge) => {
    const at = edge === "start" ? trim.startMs : trim.endMs;
    const label = edge === "start" ? "Trim start" : "Trim end";
    return (
      <div
        className={`trim-handle ${edge}`}
        hidden={!trimmable}
        role="slider"
        tabIndex={0}
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={Math.round(durationMs)}
        aria-valuenow={at}
        aria-valuetext={formatTime(at)}
        title={`${label}, ${formatTime(at)}`}
        style={{ left: percent(at, durationMs) }}
        onPointerDown={(event) => start(event, edge)}
        onPointerMove={drag}
        onPointerUp={end}
        onPointerCancel={end}
        onKeyDown={keys(edge)}
        onKeyUp={settle}
        onBlur={settle}
      />
    );
  };

  return (
    <div
      ref={stripRef}
      className="trim-strip"
      data-testid="trim-strip"
      onPointerDown={(event) => start(event, "seek")}
      onPointerMove={drag}
      onPointerUp={end}
      onPointerCancel={end}
    >
      {children}
      <div className="trim-cut" style={{ left: 0, width: percent(trim.startMs, durationMs) }} />
      <div className="trim-cut" style={{ left: percent(trim.endMs, durationMs), right: 0 }} />
      <div className="trim-kept" style={{ left: percent(trim.startMs, durationMs), width: percent(trim.endMs - trim.startMs, durationMs) }}>
        <span className="clip-name" style={{ left: hiddenPx(trim.startMs, trim.endMs - trim.startMs, view) }}>
          {label}
        </span>
      </div>
      {marks}
      {handle("start")}
      {handle("end")}
    </div>
  );
}
