export const MAX_PX_PER_SECOND = 400;
export const ZOOM_STEP = 2;

function multipleOfFit(pxPerSecond: number, durationMs: number, viewWidth: number): number {
  if (durationMs <= 0 || viewWidth <= 0) return 1;
  return Math.max(1, (pxPerSecond * durationMs) / 1000 / viewWidth);
}

export function maxZoom(durationMs: number, viewWidth: number): number {
  return multipleOfFit(MAX_PX_PER_SECOND, durationMs, viewWidth);
}

export function clampZoom(zoom: number, durationMs: number, viewWidth: number): number {
  if (!Number.isFinite(zoom)) return 1;
  return Math.min(maxZoom(durationMs, viewWidth), Math.max(1, zoom));
}

export function stepZoom(zoom: number, direction: 1 | -1, durationMs: number, viewWidth: number): number {
  return clampZoom(direction > 0 ? zoom * ZOOM_STEP : zoom / ZOOM_STEP, durationMs, viewWidth);
}

export type TimelineScale = number | null;

export function zoomFor(scale: TimelineScale, durationMs: number, viewWidth: number): number {
  if (scale === null || !Number.isFinite(scale)) return 1;
  return multipleOfFit(Math.min(MAX_PX_PER_SECOND, scale), durationMs, viewWidth);
}

export function scaleFor(zoom: number, durationMs: number, viewWidth: number): TimelineScale {
  if (zoom <= 1 || durationMs <= 0 || viewWidth <= 0) return null;
  if (zoom >= maxZoom(durationMs, viewWidth)) return MAX_PX_PER_SECOND;
  return Math.min(MAX_PX_PER_SECOND, (zoom * viewWidth * 1000) / durationMs);
}

export function stepScale(scale: TimelineScale, direction: 1 | -1, durationMs: number, viewWidth: number): TimelineScale {
  return scaleFor(stepZoom(zoomFor(scale, durationMs, viewWidth), direction, durationMs, viewWidth), durationMs, viewWidth);
}

export function maxScroll(zoom: number, viewWidth: number): number {
  return Math.max(0, viewWidth * zoom - viewWidth);
}

export function scrollToKeep(ms: number, offset: number, zoom: number, durationMs: number, viewWidth: number): number {
  if (durationMs <= 0 || viewWidth <= 0) return 0;
  const x = (ms / durationMs) * viewWidth * zoom;
  return Math.round(Math.min(maxScroll(zoom, viewWidth), Math.max(0, x - offset)));
}

export function msAtOffset(offset: number, scrollLeft: number, zoom: number, durationMs: number, viewWidth: number): number {
  if (durationMs <= 0 || viewWidth <= 0) return 0;
  return Math.min(durationMs, Math.max(0, ((scrollLeft + offset) / (viewWidth * zoom)) * durationMs));
}

export function visibleRange(scrollLeft: number, zoom: number, durationMs: number, viewWidth: number): { startMs: number; endMs: number } {
  return { startMs: msAtOffset(0, scrollLeft, zoom, durationMs, viewWidth), endMs: msAtOffset(viewWidth, scrollLeft, zoom, durationMs, viewWidth) };
}

export function trackInView(scrollLeft: number, scrollerWidth: number, pad: number, zoom: number, durationMs: number, viewWidth: number): { startMs: number; endMs: number; width: number } {
  const whole = viewWidth * zoom;
  if (durationMs <= 0 || whole <= 0) return { startMs: 0, endMs: 0, width: 0 };
  const from = Math.min(whole, Math.max(0, scrollLeft - pad));
  const to = Math.min(whole, Math.max(from, scrollLeft - pad + scrollerWidth));
  return { startMs: (from * durationMs) / whole, endMs: (to * durationMs) / whole, width: to - from };
}

const FOLLOW_LEAD = 0.1;
const FOLLOW_EDGE = 0.9;

export function followScroll(ms: number, scrollLeft: number, zoom: number, durationMs: number, viewWidth: number): number {
  if (zoom <= 1 || durationMs <= 0 || viewWidth <= 0) return scrollLeft;
  const x = (ms / durationMs) * viewWidth * zoom;
  if (x >= scrollLeft && x <= scrollLeft + viewWidth * FOLLOW_EDGE) return scrollLeft;
  return scrollToKeep(ms, viewWidth * FOLLOW_LEAD, zoom, durationMs, viewWidth);
}
