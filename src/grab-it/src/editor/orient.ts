import type { Annotations, Point, Rect, Rotation, Shape } from "./model";

export interface Orientation {
  rotation: Rotation;
  flipX: boolean;
  flipY: boolean;
}

export const IDENTITY: Orientation = { rotation: 0, flipX: false, flipY: false };

export const MIN_SCALE = 0.1;
export const MAX_SCALE = 4;

type Size = { width: number; height: number };

export type Bounds = { x?: number; y?: number; width: number; height: number };

export function boundsEdges(bounds: Bounds): { left: number; top: number; right: number; bottom: number } {
  const left = bounds.x ?? 0;
  const top = bounds.y ?? 0;
  return { left, top, right: left + bounds.width, bottom: top + bounds.height };
}

export function orientationOf(doc: Pick<Annotations, "rotation" | "flipX" | "flipY">): Orientation {
  return { rotation: doc.rotation ?? 0, flipX: Boolean(doc.flipX), flipY: Boolean(doc.flipY) };
}

export function isIdentity(o: Orientation): boolean {
  return o.rotation === 0 && !o.flipX && !o.flipY;
}

export function normalizeRotation(degrees: number): Rotation | null {
  if (!Number.isFinite(degrees) || degrees % 90 !== 0) return null;
  return ((((degrees % 360) + 360) % 360) as Rotation);
}

export function clampScale(scale: number): number {
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale));
}

export function displaySize(size: Size, o: Orientation): Size {
  return o.rotation === 90 || o.rotation === 270 ? { width: size.height, height: size.width } : { width: size.width, height: size.height };
}

function linear(o: Orientation): [number, number, number, number] {
  const [cos, sin] = { 0: [1, 0], 90: [0, 1], 180: [-1, 0], 270: [0, -1] }[o.rotation];
  const sx = o.flipX ? -1 : 1;
  const sy = o.flipY ? -1 : 1;
  return [sx * cos, sy * sin, -sx * sin, sy * cos];
}

const apply = (m: [number, number, number, number], p: Point): Point => ({ x: m[0] * p.x + m[2] * p.y, y: m[1] * p.x + m[3] * p.y });

function shift(size: Size, o: Orientation): Point {
  const m = linear(o);
  const corners = [
    { x: 0, y: 0 },
    { x: size.width, y: 0 },
    { x: 0, y: size.height },
    { x: size.width, y: size.height },
  ].map((corner) => apply(m, corner));
  return { x: -Math.min(...corners.map((c) => c.x)) || 0, y: -Math.min(...corners.map((c) => c.y)) || 0 };
}

export function toDisplay(p: Point, size: Size, o: Orientation): Point {
  const at = apply(linear(o), p);
  const by = shift(size, o);
  return { x: at.x + by.x || 0, y: at.y + by.y || 0 };
}

export function toCapture(p: Point, size: Size, o: Orientation): Point {
  const [a, b, c, d] = linear(o);
  const by = shift(size, o);
  const q = { x: p.x - by.x, y: p.y - by.y };
  return { x: a * q.x + b * q.y || 0, y: c * q.x + d * q.y || 0 };
}

export function toCaptureDelta(d: Point, o: Orientation): Point {
  const [a, b, c, d2] = linear(o);
  return { x: a * d.x + b * d.y || 0, y: c * d.x + d2 * d.y || 0 };
}

export function orientRect(rect: Rect, size: Size, o: Orientation): Rect {
  const a = toDisplay({ x: rect.x, y: rect.y }, size, o);
  const b = toDisplay({ x: rect.x + rect.width, y: rect.y + rect.height }, size, o);
  return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), width: Math.abs(b.x - a.x), height: Math.abs(b.y - a.y) };
}

export function groupTransform(size: Size, o: Orientation): { x: number; y: number; rotation: number; scaleX: number; scaleY: number } {
  const by = shift(size, o);
  const mirrored = o.flipX !== o.flipY;
  return {
    ...by,
    rotation: mirrored ? (360 - o.rotation) % 360 : o.rotation,
    scaleX: o.flipX ? -1 : 1,
    scaleY: o.flipY ? -1 : 1,
  };
}

export function uprightTransform(o: Orientation): { rotation: number; scaleX: number; scaleY: number } {
  return { rotation: (360 - o.rotation) % 360, scaleX: o.flipX ? -1 : 1, scaleY: o.flipY ? -1 : 1 };
}

export function rotate(o: Orientation, direction: -1 | 1): Orientation {
  return {
    rotation: ((o.rotation + direction * 90 + 360) % 360) as Rotation,
    flipX: o.flipY,
    flipY: o.flipX,
  };
}

export function inverse(o: Orientation): Orientation {
  return { ...o, rotation: o.flipX !== o.flipY ? o.rotation : (((360 - o.rotation) % 360) as Rotation) };
}

export function flip(o: Orientation, axis: "x" | "y"): Orientation {
  return axis === "x" ? { ...o, flipX: !o.flipX } : { ...o, flipY: !o.flipY };
}

export function withOrientation<T extends Partial<Orientation>>(oriented: T, o: Orientation): T {
  const next = { ...oriented };
  delete next.rotation;
  delete next.flipX;
  delete next.flipY;
  if (o.rotation) next.rotation = o.rotation;
  if (o.flipX) next.flipX = true;
  if (o.flipY) next.flipY = true;
  return next;
}

export function withScale(doc: Annotations, scale: number): Annotations {
  const next: Annotations = { ...doc };
  delete next.scale;
  const clamped = clampScale(scale);
  if (clamped !== 1) next.scale = clamped;
  return next;
}

export function scaledSize(size: Size, scale: number): Size {
  return { width: Math.max(1, Math.round(size.width * scale)), height: Math.max(1, Math.round(size.height * scale)) };
}

export function scaleFrom(size: Size, target: { width: number } | { height: number } | { percent: number }): number | null {
  let scale: number;
  if ("width" in target) scale = target.width / size.width;
  else if ("height" in target) scale = target.height / size.height;
  else scale = target.percent / 100;
  if (!Number.isFinite(scale) || scale <= 0) return null;
  return clampScale(scale);
}

export function orientedCanvas(source: CanvasImageSource, area: Rect, size: Size, o: Orientation): HTMLCanvasElement | null {
  const shown = orientRect(area, size, o);
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(shown.width));
  canvas.height = Math.max(1, Math.round(shown.height));
  let ctx: CanvasRenderingContext2D | null;
  try {
    ctx = canvas.getContext("2d");
  } catch {
    return null;
  }
  if (!ctx) return null;
  const [a, b, c, d] = linear(o);
  const by = shift(size, o);
  ctx.setTransform(a, b, c, d, by.x - shown.x, by.y - shown.y);
  ctx.drawImage(source, 0, 0);
  return canvas;
}

let measuring: CanvasRenderingContext2D | null | undefined;

export const LINE_HEIGHT = 1.25;

export function lineHeightFields(text: string): { lineHeight?: number } {
  return text.includes("\n") ? { lineHeight: LINE_HEIGHT } : {};
}

export function textSize(text: string, fontSize: number, lineHeight = 1): Size {
  if (measuring === undefined) {
    try {
      measuring = document.createElement("canvas").getContext("2d");
    } catch {
      measuring = null;
    }
  }
  const context = measuring;
  if (context) context.font = `bold ${fontSize}px Arial`;
  const lines = text.split("\n");
  const width = Math.max(...lines.map((line) => (context ? context.measureText(line).width : line.length * fontSize * 0.6)));
  return { width, height: fontSize * lineHeight * lines.length };
}

export function shownTextCorner(shape: { x: number; y: number; text: string; fontSize: number; lineHeight?: number }, size: Size, o: Orientation): Point {
  if (isIdentity(o)) return { x: shape.x, y: shape.y };
  const box = textSize(shape.text, shape.fontSize, shape.lineHeight);
  const centre = toDisplay({ x: shape.x + box.width / 2, y: shape.y + box.height / 2 }, size, o);
  return { x: centre.x - box.width / 2, y: centre.y - box.height / 2 };
}

export function keepTextCorners(before: Shape[], after: Shape[], size: Size, o: Orientation): Shape[] {
  if (isIdentity(o)) return after;
  return after.map((shape, index) => {
    const was = before[index];
    if (shape === was || (shape.type !== "text" && shape.type !== "callout") || was.type !== shape.type || was.fontSize === shape.fontSize) return shape;
    return { ...shape, ...textCorner(shownTextCorner(was, size, o), shape, size, o) };
  });
}

export function textCorner(
  shown: Point,
  { text, fontSize, lineHeight }: { text: string; fontSize: number; lineHeight?: number },
  size: Size,
  o: Orientation,
): Point {
  if (isIdentity(o)) return { x: shown.x, y: shown.y };
  const box = textSize(text, fontSize, lineHeight);
  const centre = toCapture({ x: shown.x + box.width / 2, y: shown.y + box.height / 2 }, size, o);
  return { x: centre.x - box.width / 2, y: centre.y - box.height / 2 };
}
