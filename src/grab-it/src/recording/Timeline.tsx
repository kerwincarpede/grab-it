import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent, type ReactNode } from "react";
import type { Trim } from "./edits";
import TimelineRow from "./TimelineRow";
import TimelineRuler from "./TimelineRuler";
import { followScroll, msAtOffset, scrollToKeep, stepScale, trackInView, visibleRange, zoomFor, type TimelineScale } from "./timelineZoom";

export interface TimelineView {
  startMs: number;
  endMs: number;
  width: number;
  track: { startMs: number; endMs: number; width: number };
}

interface TimelineProps {
  durationMs: number;
  kept: Trim;
  currentMs: number;
  onSeek: (ms: number) => void;
  children?: ReactNode;
  scale?: TimelineScale;
  onScaleChange?: (scale: TimelineScale) => void;
  follow?: boolean;
  onViewChange?: (view: TimelineView) => void;
}

export const HEAD_WIDTH = 132;
export const SIDE_PAD = 16;
const EDGES = HEAD_WIDTH + SIDE_PAD * 2;

const WHEEL_STEP_PX = 100;
const WHEEL_LINE_PX = 16;
const WHEEL_PAGE_PX = 800;

const viewWidth = (scroller: HTMLElement) => Math.max(0, scroller.clientWidth - HEAD_WIDTH - SIDE_PAD * 2);

interface Anchor {
  ms: number;
  offset: number;
}

export default function Timeline({
  durationMs,
  kept,
  currentMs,
  onSeek,
  children,
  scale = null,
  onScaleChange,
  follow = false,
  onViewChange,
}: TimelineProps) {
  const rulerRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const [measured, setMeasured] = useState(0);
  const [view, setView] = useState<TimelineView["track"] | null>(null);
  const zoom = zoomFor(scale, durationMs, measured);
  const shown = useRef({ scale, zoom, durationMs, width: 0, anchor: null as Anchor | null });
  const told = useRef<TimelineView | null>(null);
  const pressed = useRef<{ id: number; release: () => void } | null>(null);
  const [held, setHeld] = useState<{ scale: TimelineScale; zoom: number } | null>(null);
  const latest = useRef({ scale, zoom, durationMs, onScaleChange, onViewChange });
  useLayoutEffect(() => {
    latest.current = { scale, zoom, durationMs, onScaleChange, onViewChange };
  });

  const press = (event: PointerEvent<HTMLElement>) => {
    const focused = document.activeElement;
    if (focused instanceof HTMLElement && !focused.contains(event.target as Node)) focused.blur();
    pressed.current?.release();
    const id = event.nativeEvent.pointerId;
    const up = (each: Event) => {
      if (each.type === "blur" || (each as globalThis.PointerEvent).pointerId === id) release();
    };
    const release = () => {
      for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) window.removeEventListener(type, up, true);
      window.removeEventListener("blur", up);
      if (pressed.current?.id !== id) return;
      pressed.current = null;
      setHeld(null);
    };
    for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) window.addEventListener(type, up, true);
    window.addEventListener("blur", up);
    pressed.current = { id, release };
    setHeld({ scale: latest.current.scale, zoom: latest.current.zoom });
  };
  useEffect(() => () => pressed.current?.release(), []);

  const report = useCallback(() => {
    const scroller = scrollRef.current;
    const { onViewChange: tell, zoom: now, durationMs: length } = latest.current;
    if (!scroller) return;
    const width = viewWidth(scroller);
    const track = trackInView(scroller.scrollLeft, Math.max(0, scroller.clientWidth - HEAD_WIDTH), SIDE_PAD, now, length, width);
    const view = { ...visibleRange(scroller.scrollLeft, now, length, width), width, track };
    const last = told.current;
    const same = (a: Omit<TimelineView, "track">, b: Omit<TimelineView, "track">) => a.startMs === b.startMs && a.endMs === b.endMs && a.width === b.width;
    if (last && same(last, view) && same(last.track, view.track)) return;
    told.current = view;
    setView(view.track);
    tell?.(view);
  }, []);

  const measure = useCallback(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    setMeasured(viewWidth(scroller));
    report();
  }, [report]);

  useLayoutEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    const before = shown.current;
    const width = viewWidth(scroller);
    if (before.scale === scale) {
      shown.current = { ...before, zoom, durationMs, width };
      return;
    }
    let anchor = before.anchor;
    if (!anchor) {
      const playheadX = before.durationMs > 0 ? (currentMs / before.durationMs) * before.width * before.zoom - scroller.scrollLeft : -1;
      anchor =
        playheadX >= 0 && playheadX <= before.width
          ? { ms: currentMs, offset: playheadX }
          : { ms: msAtOffset(before.width / 2, scroller.scrollLeft, before.zoom, before.durationMs, before.width), offset: before.width / 2 };
    }
    shown.current = { scale, zoom, durationMs, width, anchor: null };
    scroller.scrollLeft = scrollToKeep(anchor.ms, anchor.offset, zoom, durationMs, width);
    report();
  });

  useEffect(() => {
    const scroller = scrollRef.current;
    if (!follow || !scroller || zoom <= 1 || pressed.current) return;
    const next = followScroll(currentMs, scroller.scrollLeft, zoom, durationMs, viewWidth(scroller));
    if (next !== scroller.scrollLeft) scroller.scrollLeft = next;
  }, [follow, currentMs, zoom, durationMs]);

  useEffect(() => report(), [report, zoom, durationMs, held]);

  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    let pending = 0;
    const wheel = (event: WheelEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.deltaY === 0) return;
      event.preventDefault();
      const delta = event.deltaY * (event.deltaMode === 1 ? WHEEL_LINE_PX : event.deltaMode === 2 ? scroller.clientWidth || WHEEL_PAGE_PX : 1);
      pending = Math.sign(pending) === -Math.sign(delta) ? delta : pending + delta;
      if (Math.abs(pending) < WHEEL_STEP_PX) return;
      const direction = pending < 0 ? 1 : -1;
      pending = Math.sign(pending) * Math.min(Math.abs(pending) - WHEEL_STEP_PX, WHEEL_STEP_PX);
      const { scale: chosen, zoom: now, durationMs: length, onScaleChange: ask } = latest.current;
      const width = viewWidth(scroller);
      const next = stepScale(chosen, direction, length, width);
      if (!ask || next === chosen || zoomFor(next, length, width) === now) return;
      const offset = Math.min(width, Math.max(0, event.clientX - scroller.getBoundingClientRect().left - HEAD_WIDTH - SIDE_PAD));
      shown.current.anchor = { ms: msAtOffset(offset, scroller.scrollLeft, now, length, width), offset };
      ask(next);
    };
    scroller.addEventListener("wheel", wheel, { passive: false });
    const resized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    resized?.observe(scroller);
    return () => {
      scroller.removeEventListener("wheel", wheel);
      resized?.disconnect();
    };
  }, [measure]);

  const [scrubbing, setScrubbing] = useState(false);

  const scrubTo = (clientX: number) => {
    const rect = rulerRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return;
    onSeek(Math.round(Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)) * durationMs));
  };

  const startScrub = (event: PointerEvent<HTMLElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture?.(event.pointerId);
    setScrubbing(true);
    scrubTo(event.clientX);
  };

  const endScrub = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    setScrubbing(false);
  };

  const contentStyle = {
    width: `calc(${zoom} * (100% - ${EDGES}px) + ${EDGES}px)`,
    "--timeline-head": `${HEAD_WIDTH}px`,
    "--timeline-pad": `${SIDE_PAD}px`,
    "--timeline-view": measured > 0 ? `${measured}px` : undefined,
  } as CSSProperties;
  const holdWidth = held && held.scale === scale && held.zoom > zoom && measured > 0 ? held.zoom * measured + EDGES : 0;

  const playhead = { transform: `translateX(${durationMs > 0 ? (currentMs / durationMs) * measured * zoom : 0}px)` };

  return (
    <div className="timeline">
      <div
        ref={scrollRef}
        className="timeline-scroll"
        data-testid="timeline-scroll"
        onScroll={measure}
        onPointerDownCapture={press}
      >
        <div className="timeline-content" data-testid="timeline-content" data-zoom={zoom} data-loading={durationMs > 0 ? undefined : "true"} style={contentStyle}>
          <TimelineRow className="timeline-ruler" head={null}>
            <div
              ref={rulerRef}
              className="ruler"
              data-testid="timeline-ruler"
              title="Click or drag to move the playhead"
              onPointerDown={startScrub}
              onPointerMove={(event) => scrubbing && scrubTo(event.clientX)}
              onPointerUp={endScrub}
              onPointerCancel={endScrub}
            >
              {view && durationMs > 0 && (
                <TimelineRuler startMs={view.startMs} endMs={view.endMs} width={view.width} keptStartMs={kept.startMs} keptEndMs={kept.endMs} durationMs={durationMs} />
              )}
              <div className="playhead-knob" style={playhead} />
            </div>
          </TimelineRow>
          <div className="timeline-over">
            <div className="playhead-line" data-testid="playhead" style={playhead} />
          </div>
          {children}
          {holdWidth > 0 && <div className="timeline-hold" data-testid="timeline-hold" aria-hidden="true" style={{ width: holdWidth }} />}
        </div>
      </div>
    </div>
  );
}
