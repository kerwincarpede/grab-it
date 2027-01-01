export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Point {
  x: number;
  y: number;
}

export const DRAG_THRESHOLD = 4;

export function boxFromPoints(a: Point, b: Point): Box {
  return {
    x: Math.min(a.x, b.x),
    y: Math.min(a.y, b.y),
    width: Math.abs(a.x - b.x),
    height: Math.abs(a.y - b.y),
  };
}

export function isDrag(box: Box): boolean {
  return box.width > 0 && box.height > 0 && isLong(box);
}

export function isFlatDrag(box: Box): boolean {
  return (box.width === 0 || box.height === 0) && isLong(box);
}

function isLong(box: Box): boolean {
  return box.width >= DRAG_THRESHOLD || box.height >= DRAG_THRESHOLD;
}

export function monitorToCss(
  box: Box,
  monitor: { width: number; height: number },
  viewport: { width: number; height: number },
): Box {
  const sx = monitor.width > 0 ? viewport.width / monitor.width : 1;
  const sy = monitor.height > 0 ? viewport.height / monitor.height : 1;
  return { x: box.x * sx, y: box.y * sy, width: box.width * sx, height: box.height * sy };
}

export function contains(box: Box, point: Point): boolean {
  return (
    point.x >= box.x &&
    point.y >= box.y &&
    point.x < box.x + box.width &&
    point.y < box.y + box.height
  );
}

export function distanceTo(box: Box, point: Point): number {
  const dx = Math.max(box.x - point.x, 0, point.x - (box.x + box.width));
  const dy = Math.max(box.y - point.y, 0, point.y - (box.y + box.height));
  return Math.hypot(dx, dy);
}

export function topmostAt<T extends { box: Box }>(items: T[], point: Point): T | undefined {
  return items.find((item) => contains(item.box, point));
}

export interface Size {
  width: number;
  height: number;
}

export interface Drag {
  anchor: Point;
  head: Point;
}

export function ratioHead(anchor: Point, point: Point, ratio: number, bounds?: Size): Point {
  const dx = point.x - anchor.x;
  const dy = point.y - anchor.y;
  const signX = Math.sign(dx) || 1;
  const signY = Math.sign(dy) || 1;
  let width = Math.max(Math.abs(dx), Math.abs(dy) * ratio);
  if (bounds) {
    const roomX = signX > 0 ? bounds.width - anchor.x : anchor.x;
    const roomY = signY > 0 ? bounds.height - anchor.y : anchor.y;
    width = Math.max(Math.min(width, roomX, roomY * ratio), 0);
  }
  return { x: anchor.x + width * signX, y: anchor.y + (width / ratio) * signY };
}

export function squareHead(anchor: Point, point: Point, bounds?: Size): Point {
  return ratioHead(anchor, point, 1, bounds);
}

export function dragBox(drag: Drag, square = false, bounds?: Size, ratio?: number | null): Box {
  const lock = square ? 1 : ratio;
  const head = lock ? ratioHead(drag.anchor, drag.head, lock, bounds) : drag.head;
  return boxFromPoints(drag.anchor, head);
}

export function clampedDelta(box: Box, delta: Point, bounds: Size): Point {
  const clamp = (value: number, min: number, max: number) =>
    max < min ? 0 : Math.min(Math.max(value, min), max);
  return {
    x: clamp(delta.x, -box.x, bounds.width - box.x - box.width),
    y: clamp(delta.y, -box.y, bounds.height - box.y - box.height),
  };
}

export function advanceDrag(
  drag: Drag,
  from: Point,
  to: Point,
  options: { move: boolean; square: boolean; bounds: Size; ratio?: number | null },
): Drag {
  if (!options.move) {
    const { width, height } = options.bounds;
    return { anchor: drag.anchor, head: { x: clampTo(to.x, width), y: clampTo(to.y, height) } };
  }
  const delta = clampedDelta(
    dragBox(drag, options.square, options.bounds, options.ratio),
    { x: to.x - from.x, y: to.y - from.y },
    options.bounds,
  );
  return {
    anchor: { x: drag.anchor.x + delta.x, y: drag.anchor.y + delta.y },
    head: { x: drag.head.x + delta.x, y: drag.head.y + delta.y },
  };
}

export function translate(box: Box, delta: Point): Box {
  return { ...box, x: box.x + delta.x, y: box.y + delta.y };
}

export const HANDLES = ["nw", "ne", "sw", "se", "n", "s", "w", "e"] as const;
export type Handle = (typeof HANDLES)[number];

const HANDLE_W = 1;
const HANDLE_E = 2;
const HANDLE_N = 4;
const HANDLE_S = 8;
const HANDLE_BITS: Record<Handle, number> = {
  nw: HANDLE_N | HANDLE_W,
  ne: HANDLE_N | HANDLE_E,
  sw: HANDLE_S | HANDLE_W,
  se: HANDLE_S | HANDLE_E,
  n: HANDLE_N,
  s: HANDLE_S,
  w: HANDLE_W,
  e: HANDLE_E,
};

export function handlePoint(box: Box, handle: Handle): Point {
  const bits = HANDLE_BITS[handle];
  const x = bits & HANDLE_W ? box.x : bits & HANDLE_E ? box.x + box.width : box.x + box.width / 2;
  const y = bits & HANDLE_N ? box.y : bits & HANDLE_S ? box.y + box.height : box.y + box.height / 2;
  return { x, y };
}

const clampTo = (value: number, max: number) => Math.min(Math.max(value, 0), max);

export function resizeBox(
  box: Box,
  handle: Handle,
  delta: Point,
  options: { bounds: Size; ratio?: number | null },
): Box {
  const { bounds, ratio } = options;
  const left = box.x;
  const top = box.y;
  const right = box.x + box.width;
  const bottom = box.y + box.height;
  const bits = HANDLE_BITS[handle];
  const west = (bits & HANDLE_W) !== 0;
  const east = (bits & HANDLE_E) !== 0;
  const north = (bits & HANDLE_N) !== 0;
  const south = (bits & HANDLE_S) !== 0;

  if (!ratio) {
    const x0 = west ? clampTo(left + delta.x, bounds.width) : left;
    const x1 = east ? clampTo(right + delta.x, bounds.width) : right;
    const y0 = north ? clampTo(top + delta.y, bounds.height) : top;
    const y1 = south ? clampTo(bottom + delta.y, bounds.height) : bottom;
    return boxFromPoints({ x: x0, y: y0 }, { x: x1, y: y1 });
  }

  if ((west || east) && (north || south)) {
    const anchor = { x: west ? right : left, y: north ? bottom : top };
    const corner = { x: west ? left : right, y: north ? top : bottom };
    const head = { x: corner.x + delta.x, y: corner.y + delta.y };
    return boxFromPoints(anchor, ratioHead(anchor, head, ratio, bounds));
  }

  if (west || east) {
    const anchor = west ? right : left;
    const moved = (west ? left : right) + delta.x;
    const sign = Math.sign(moved - anchor) || (west ? -1 : 1);
    const centre = box.y + box.height / 2;
    const roomX = sign > 0 ? bounds.width - anchor : anchor;
    const roomY = 2 * Math.min(centre, bounds.height - centre);
    const width = Math.max(Math.min(Math.abs(moved - anchor), roomX, roomY * ratio), 0);
    const height = width / ratio;
    return {
      x: sign > 0 ? anchor : anchor - width,
      y: centre - height / 2,
      width,
      height,
    };
  }

  const anchor = north ? bottom : top;
  const moved = (north ? top : bottom) + delta.y;
  const sign = Math.sign(moved - anchor) || (north ? -1 : 1);
  const centre = box.x + box.width / 2;
  const roomY = sign > 0 ? bounds.height - anchor : anchor;
  const roomX = 2 * Math.min(centre, bounds.width - centre);
  const height = Math.max(Math.min(Math.abs(moved - anchor), roomY, roomX / ratio), 0);
  const width = height * ratio;
  return {
    x: centre - width / 2,
    y: sign > 0 ? anchor : anchor - height,
    width,
    height,
  };
}

export function withSize(box: Box, size: Size, bounds: Size): Box {
  const width = Math.min(Math.max(size.width, 0), bounds.width);
  const height = Math.min(Math.max(size.height, 0), bounds.height);
  return {
    x: clampTo(Math.min(box.x, bounds.width - width), bounds.width),
    y: clampTo(Math.min(box.y, bounds.height - height), bounds.height),
    width,
    height,
  };
}

export function withRatio(box: Box, ratio: number, bounds: Size): Box {
  let width = box.width;
  let height = width / ratio;
  if (height > bounds.height) {
    height = bounds.height;
    width = height * ratio;
  }
  if (width > bounds.width) {
    width = bounds.width;
    height = width / ratio;
  }
  const centre = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  return withSize(
    { x: centre.x - width / 2, y: centre.y - height / 2, width, height },
    { width, height },
    bounds,
  );
}

const PIXEL_INSET = 1e-3;

export function fromImagePixels(pixels: Box, scale: number): Box {
  const s = scale > 0 ? scale : 1;
  const x = (pixels.x + PIXEL_INSET) / s;
  const y = (pixels.y + PIXEL_INSET) / s;
  const width = Math.max(pixels.width - PIXEL_INSET * 2, 0) / s;
  const height = Math.max(pixels.height - PIXEL_INSET * 2, 0) / s;
  return { x, y, width, height };
}

export function clipToView(box: Box, view: Size): Box | null {
  const left = Math.max(box.x, 0);
  const top = Math.max(box.y, 0);
  const right = Math.min(box.x + box.width, view.width);
  const bottom = Math.min(box.y + box.height, view.height);
  if (right <= left || bottom <= top) return null;
  return { x: left, y: top, width: right - left, height: bottom - top };
}

export function showingPoint<T extends { box: Box }>(items: T[], item: T, view: Size): Point | null {
  const own = clipToView(item.box, view);
  if (!own) return null;
  const above = items.slice(0, items.indexOf(item)).map((each) => each.box);
  const cuts = (from: number, to: number, edges: number[]) =>
    [from, ...edges.filter((edge) => edge > from && edge < to), to].sort((a, b) => a - b);
  const columns = cuts(own.x, own.x + own.width, above.flatMap((box) => [box.x, box.x + box.width]));
  const rows = cuts(own.y, own.y + own.height, above.flatMap((box) => [box.y, box.y + box.height]));
  let best: { point: Point; area: number } | null = null;
  for (let column = 1; column < columns.length; column += 1) {
    for (let row = 1; row < rows.length; row += 1) {
      const [left, right, top, bottom] = [columns[column - 1], columns[column], rows[row - 1], rows[row]];
      const area = (right - left) * (bottom - top);
      const point = { x: (left + right) / 2, y: (top + bottom) / 2 };
      if (area > (best?.area ?? 0) && !above.some((box) => contains(box, point))) best = { point, area };
    }
  }
  return best?.point ?? null;
}

export function snapToImage(box: Box, scale: number): Box {
  const s = scale > 0 ? scale : 1;
  const left = Math.round(box.x * s);
  const top = Math.round(box.y * s);
  const width = Math.round((box.x + box.width) * s) - left;
  const height = Math.round((box.y + box.height) * s) - top;
  return fromImagePixels({ x: left, y: top, width, height }, s);
}

export function imageSize(box: Box, scale: number, image: Size): Size {
  const length = (from: number, to: number, size: number) =>
    Math.max(Math.min(Math.ceil(to * scale), size) - Math.max(Math.floor(from * scale), 0), 0);
  return {
    width: length(box.x, box.x + box.width, image.width),
    height: length(box.y, box.y + box.height, image.height),
  };
}

export function imagePixelAt(point: Point, scale: number, image: Size): Point {
  const clamp = (value: number, size: number) =>
    Math.min(Math.max(Math.floor(value * scale), 0), Math.max(size - 1, 0));
  return { x: clamp(point.x, image.width), y: clamp(point.y, image.height) };
}

const ARROWS: Partial<Record<string, Point>> = {
  ArrowLeft: { x: -1, y: 0 },
  ArrowRight: { x: 1, y: 0 },
  ArrowUp: { x: 0, y: -1 },
  ArrowDown: { x: 0, y: 1 },
};
const FAST_STEP = 10;

export function arrowDelta(key: string, fast: boolean): Point | null {
  const arrow = ARROWS[key];
  const step = fast ? FAST_STEP : 1;
  return arrow ? { x: arrow.x * step, y: arrow.y * step } : null;
}

export function nudgeBox(
  box: Box,
  delta: Point,
  options: { scale: number; image: Size; resize: boolean; ratio?: number | null },
): Box {
  const { scale, image, resize, ratio } = options;
  const x = Math.floor(box.x * scale);
  const y = Math.floor(box.y * scale);
  const pixels = { x, y, ...imageSize(box, scale, image) };
  if (!resize) return fromImagePixels(translate(pixels, clampedDelta(pixels, delta, image)), scale);
  let width = pixels.width + delta.x;
  let height = pixels.height + delta.y;
  if (ratio && delta.x !== 0) height = Math.round(width / ratio);
  else if (ratio) width = Math.round(height * ratio);
  const fits = (length: number, from: number, size: number) => length >= DRAG_THRESHOLD && from + length <= size;
  if (ratio) {
    if (!fits(width, x, image.width) || !fits(height, y, image.height)) return box;
  } else {
    width = Math.max(Math.min(width, image.width - x), DRAG_THRESHOLD);
    height = Math.max(Math.min(height, image.height - y), DRAG_THRESHOLD);
  }
  return fromImagePixels({ x, y, width, height }, scale);
}

export interface LabelPlacement {
  side: "above" | "below" | "inside";
  align: "start" | "end";
}

export function labelPlacement(box: Box, label: Size, viewport: Size): LabelPlacement {
  const side =
    box.y >= label.height
      ? "above"
      : box.y + box.height + label.height <= viewport.height
        ? "below"
        : "inside";
  return { side, align: box.x + label.width <= viewport.width ? "start" : "end" };
}

export function keptIn(centre: Point, size: Size, viewport: Size, margin: number): Point {
  const along = (at: number, length: number, room: number) => {
    const half = length / 2 + margin;
    return half * 2 > room ? room / 2 : Math.min(Math.max(at, half), room - half);
  };
  return { x: along(centre.x, size.width, viewport.width), y: along(centre.y, size.height, viewport.height) };
}

export function floatingPosition(point: Point, panel: Size, viewport: Size, offset: number): Point {
  const place = (at: number, size: number, limit: number) => {
    const after = at + offset;
    const position = after + size <= limit ? after : at - offset - size;
    return Math.max(position, 0);
  };
  return {
    x: place(point.x, panel.width, viewport.width),
    y: place(point.y, panel.height, viewport.height),
  };
}

export function toHex(red: number, green: number, blue: number): string {
  const channel = (value: number) =>
    Math.min(Math.max(Math.round(value), 0), 255)
      .toString(16)
      .padStart(2, "0");
  return `#${channel(red)}${channel(green)}${channel(blue)}`.toUpperCase();
}

function round2(value: number): number {
  const rounded = (value >= 0 ? Math.round(value * 100) : -Math.round(-value * 100)) / 100;
  return rounded === 0 ? 0 : rounded;
}

export function cutoutPath(box: Box, viewport: Size, radius: number): string {
  const r = Math.max(0, Math.min(radius, box.width / 2, box.height / 2));
  const { x, y, width: w, height: h } = box;
  const r2 = round2(r);
  const vw = round2(viewport.width);
  const vh = round2(viewport.height);
  const x0 = round2(x);
  const x1 = round2(x + w);
  const y0 = round2(y);
  const y1 = round2(y + h);
  const xr0 = round2(x + r);
  const xr1 = round2(x + w - r);
  const yr0 = round2(y + r);
  const yr1 = round2(y + h - r);
  return (
    `path(evenodd, "M0 0H${vw}V${vh}H0Z ` +
    `M${xr0} ${y0}H${xr1}A${r2} ${r2} 0 0 1 ${x1} ${yr0}` +
    `V${yr1}A${r2} ${r2} 0 0 1 ${xr1} ${y1}` +
    `H${xr0}A${r2} ${r2} 0 0 1 ${x0} ${yr1}` +
    `V${yr0}A${r2} ${r2} 0 0 1 ${xr0} ${y0}Z")`
  );
}

export function stretch(box: Box): string {
  return `translate(${round2(box.x)}px, ${round2(box.y)}px) scale(${round2(box.width)}, ${round2(box.height)})`;
}

export function moveTo(point: Point): string {
  return `translate(${round2(point.x)}px, ${round2(point.y)}px)`;
}

export function surround(hole: Box | null, viewport: Size): [Box, Box, Box, Box] {
  const { width, height } = viewport;
  if (!hole) {
    const none = { x: 0, y: 0, width: 0, height: 0 };
    return [{ x: 0, y: 0, width, height }, none, none, none];
  }
  const clamp = (value: number, max: number) => Math.min(Math.max(value, 0), max);
  const left = clamp(hole.x, width);
  const right = clamp(hole.x + hole.width, width);
  const top = clamp(hole.y, height);
  const bottom = clamp(hole.y + hole.height, height);
  return [
    { x: 0, y: 0, width, height: top },
    { x: 0, y: bottom, width, height: height - bottom },
    { x: 0, y: top, width: left, height: bottom - top },
    { x: right, y: top, width: width - right, height: bottom - top },
  ];
}

export function holeCorners(hole: Box, radius: number): [Point, Point, Point, Point] {
  const right = hole.x + hole.width - radius;
  const bottom = hole.y + hole.height - radius;
  return [
    { x: hole.x, y: hole.y },
    { x: right, y: hole.y },
    { x: hole.x, y: bottom },
    { x: right, y: bottom },
  ];
}

const FRAME_EDGE = 1;
const TICK_OUTSET = 3;
const TICK_LENGTH = 12;

export function frameParts(box: Box): { edges: [Box, Box, Box, Box]; ticks: [Box, Box, Box, Box] } {
  const { x, y, width, height } = box;
  const e = FRAME_EDGE;
  const outer = {
    x: x - TICK_OUTSET,
    y: y - TICK_OUTSET,
    width: width + TICK_OUTSET * 2,
    height: height + TICK_OUTSET * 2,
  };
  const tick = {
    width: Math.min(TICK_LENGTH, outer.width),
    height: Math.min(TICK_LENGTH, outer.height),
  };
  const farX = outer.x + outer.width - tick.width;
  const farY = outer.y + outer.height - tick.height;
  return {
    edges: [
      { x: x - e, y: y - e, width: width + e * 2, height: e },
      { x: x - e, y: y + height, width: width + e * 2, height: e },
      { x: x - e, y, width: e, height },
      { x: x + width, y, width: e, height },
    ],
    ticks: [
      { x: outer.x, y: outer.y, ...tick },
      { x: farX, y: outer.y, ...tick },
      { x: outer.x, y: farY, ...tick },
      { x: farX, y: farY, ...tick },
    ],
  };
}

const LABEL_GAP = 8;

export function labelTransform(box: Box, placement: LabelPlacement): string {
  const inside = placement.side === "inside";
  const end = placement.align === "end";
  const inset = inside ? LABEL_GAP : 0;
  const x = end ? box.x + box.width - inset : box.x + inset;
  const y =
    placement.side === "above"
      ? box.y - LABEL_GAP
      : placement.side === "below"
        ? box.y + box.height + LABEL_GAP
        : box.y + LABEL_GAP;
  const shift = `translate(${end ? "-100%" : "0"}, ${placement.side === "above" ? "-100%" : "0"})`;
  return `${moveTo({ x, y })} ${shift}`;
}

const HINT_GAP = 12;

export function hintTop(topInset: number | null | undefined, viewHeight: number): number {
  const share = typeof topInset === "number" && Number.isFinite(topInset) ? Math.min(Math.max(topInset, 0), 0.2) : 0;
  return Math.round(share * viewHeight) + HINT_GAP;
}
