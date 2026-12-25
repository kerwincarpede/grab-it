import { useRef, useState, type PointerEvent } from "react";
import { clipLength, clipStarts, isGap, toSource, trimClip, type Clip } from "./clips";
import { formatTime } from "./edits";
import type { ShownCut } from "./suggestions";

interface ClipTrackProps {
  clips: Clip[];
  durationMs: number;
  sourceDuration: (source: string) => number;
  missing: ReadonlySet<string>;
  selectedId: string | null;
  onSelect: (id: string, adding?: boolean) => void;
  onTrimPreview: (clips: Clip[]) => void;
  onTrimCommit: (clips: Clip[]) => void;
  onMove: (id: string, to: number) => void;
  offsetMs?: number;
  cuts?: readonly ShownCut[];
  focusedCutId?: string | null;
  onFocusCut?: (id: string) => void;
  editable?: boolean;
  locked?: boolean;
}

type Drag = { kind: "start" | "end"; id: string; x: number; ms: number; width: number; durationMs: number } | { kind: "move"; id: string; moved: boolean };

const EDGES = ["start", "end"] as const;
const NO_EDGES: readonly (typeof EDGES)[number][] = [];

const percent = (ms: number, durationMs: number) => `${durationMs > 0 ? (ms / durationMs) * 100 : 0}%`;

const NO_CUTS: readonly ShownCut[] = [];

export default function ClipTrack({
  clips,
  durationMs,
  sourceDuration,
  missing,
  selectedId,
  onSelect,
  onTrimPreview,
  onTrimCommit,
  onMove,
  offsetMs = 0,
  cuts = NO_CUTS,
  focusedCutId = null,
  onFocusCut,
  editable = true,
  locked = false,
}: ClipTrackProps) {
  const rowRef = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const moved = useRef<Clip[] | null>(null);
  const starts = clipStarts(clips).map((start) => start + offsetMs);
  const hatches = cuts.flatMap((cut) => {
    const index = clips.findIndex((clip) => clip.id === cut.clipId && !isGap(clip) && cut.startMs >= clip.startMs && cut.endMs <= clip.endMs);
    if (index < 0) return [];
    return [{ cut, startMs: starts[index] + cut.startMs - clips[index].startMs }];
  });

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
    const next = trimClip(clips, drag.id, drag.kind, ms, sourceDuration(clip.source) || clip.endMs);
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
        const edges = gap || !editable ? NO_EDGES : EDGES;
        const gone = !gap && missing.has(clip.source);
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
            title={!editable ? label : gap ? `${label}. Delete closes it` : `${label}. Drag to reorder; Alt+Left or Right moves it, Delete removes it, Shift+Delete leaves a gap`}
            data-fixed={editable ? undefined : "true"}
            data-missing={gone ? "true" : undefined}
            data-gap={gap ? "true" : undefined}
            data-linked={clip.link ? "true" : undefined}
            style={{ left: percent(starts[index], durationMs), width: percent(clipLength(clip), durationMs) }}
            onPointerDown={editable ? (event) => begin(event, { kind: "move", id: clip.id, moved: false }) : undefined}
            onPointerMove={move}
            onPointerUp={end}
            onPointerCancel={end}
            onFocus={locked ? undefined : () => onSelect(clip.id)}
          >
            <span className="clip-name">{gap ? "Gap" : gone ? `Missing: ${clip.source}` : clip.source}</span>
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
      {hatches.map(({ cut, startMs }) => {
        const label = `Proposed cut ${formatTime(cut.startMs)}–${formatTime(cut.endMs)}${cut.chosen ? "" : ", not ticked"}`;
        return (
          <button
            key={cut.id}
            type="button"
            className="clip-cut"
            tabIndex={-1}
            aria-label={label}
            title={`${label}. Click to find it in Suggested edits`}
            data-chosen={cut.chosen ? "true" : "false"}
            data-focus={cut.id === focusedCutId ? "true" : undefined}
            style={{ left: percent(startMs, durationMs), width: percent(cut.endMs - cut.startMs, durationMs) }}
            onPointerDown={(event) => event.stopPropagation()}
            onClick={() => onFocusCut?.(cut.id)}
          />
        );
      })}
    </div>
  );
}
