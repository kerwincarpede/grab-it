import { arrowStyle } from "./arrowStyles";
import {
  COLORS,
  CROP_ASPECTS,
  DEFAULT_PIXEL_SIZE,
  DEFAULT_STAMP_SIZE,
  DEFAULT_STEP_RADIUS,
  nearestPreset,
  STROKE_WIDTHS,
  type Annotations,
  type BlurMode,
  type BlurShape,
  type CropAspect,
  type ImageShape,
  type LineShape,
  type PathShape,
  type Point,
  type Rect,
  type Shape,
  type StampShape,
  type StepShape,
  type Style,
  type TextLook,
  type TextShape,
  type Tool,
} from "./model";
import { boundsEdges, inverse, orientRect, toCapture, withOrientation, type Bounds, type Orientation } from "./orient";
import { DEFAULT_STAMP, KEYCAP, stampPick, takesColor, type StampPick } from "./stamps";
import { BAND_MAX_ANGLE } from "./textBand";

export const DUPLICATE_OFFSET = 12;
export const MIN_SIZE = 3;
export const HIGHLIGHTER_WIDTH = 18;
export function highlighterWidth(strokeWidth: number, scale = 1): number {
  return strokeWidth * 3 + 6 * scale;
}
export function highlighterPreset(shape: Pick<PathShape, "strokeWidth" | "band">, scale = 1, presets: number[] = STROKE_WIDTHS): number {
  const drawn = shape.band !== undefined ? shape.strokeWidth - shape.band : (shape.strokeWidth - 6 * scale) / 3;
  return presets[nearestPreset(presets, drawn / scale)];
}
let nextId = 0;
export function newId(): string {
  nextId += 1;
  return `s${Date.now().toString(36)}${nextId.toString(36)}`;
}

export function normalizeRect(rect: Rect): Rect {
  return {
    x: Math.min(rect.x, rect.x + rect.width),
    y: Math.min(rect.y, rect.y + rect.height),
    width: Math.abs(rect.width),
    height: Math.abs(rect.height),
  };
}

export function wholePixels(rect: Rect, bounds: { width: number; height: number }): Rect | null {
  const { x, y, width, height } = normalizeRect(rect);
  const left = Math.max(0, Math.floor(x));
  const top = Math.max(0, Math.floor(y));
  const right = Math.min(bounds.width, Math.ceil(x + width));
  const bottom = Math.min(bounds.height, Math.ceil(y + height));
  return right > left && bottom > top ? { x: left, y: top, width: right - left, height: bottom - top } : null;
}

export function beginShape(tool: Tool, at: Point, style: Style, id = newId()): Shape | null {
  const { color, strokeWidth } = style;
  switch (tool) {
    case "arrow":
    case "line":
      return {
        id, type: tool, color, strokeWidth, points: [at.x, at.y, at.x, at.y],
        ...(tool === "arrow" && style.arrowStyle && style.arrowStyle !== "classic" ? { arrowStyle: style.arrowStyle } : {}),
      };
    case "freehand":
      return { id, type: "freehand", color, strokeWidth, points: [at.x, at.y] };
    case "highlighter":
      return { id, type: "highlighter", color, strokeWidth: highlighterWidth(strokeWidth, style.captureScale), points: [at.x, at.y] };
    case "rect":
    case "ellipse":
      return { id, type: tool, color, strokeWidth, x: at.x, y: at.y, width: 0, height: 0, ...(style.fill ? { fill: true } : {}) };
    case "magnify":
      return { id, type: "magnify", color, strokeWidth, x: at.x, y: at.y, width: 0, height: 0,
        spot: [at.x, at.y], zoom: style.zoom ?? 2,
        ...(style.lens === "square" ? { lens: "square" as const } : {}),
        ...(style.lensLine ? { line: true } : {}) };
    case "blur":
      return {
        id,
        type: "blur",
        x: at.x,
        y: at.y,
        width: 0,
        height: 0,
        pixelSize: style.blurStrength ?? DEFAULT_PIXEL_SIZE,
        ...blurModeFields(style.blurMode),
      };
    case "spotlight":
      return { id, type: "spotlight", x: at.x, y: at.y, width: 0, height: 0 };
    case "step":
      return { id, type: "step", color, x: at.x, y: at.y, radius: style.stepRadius ?? DEFAULT_STEP_RADIUS };
    case "stamp": {
      const pick = pickedStamp(style);
      return needsLabel(pick) ? null : placeStamp(pick, at, style, id);
    }
    default:
      return null;
  }
}

export function pickedStamp(style: Pick<Style, "stamp">): StampPick {
  return stampPick(style.stamp) ?? { name: DEFAULT_STAMP };
}

export function needsLabel(pick: StampPick): boolean {
  return pick.name === KEYCAP.name && !pick.label;
}

export function placeStamp(pick: StampPick, at: Point, style: Pick<Style, "color" | "stampSize">, id = newId()): StampShape {
  return {
    id,
    type: "stamp",
    name: pick.name,
    x: at.x,
    y: at.y,
    size: style.stampSize ?? DEFAULT_STAMP_SIZE,
    ...(takesColor(pick.name) ? { color: style.color } : {}),
    ...(pick.name === KEYCAP.name && pick.label ? { label: pick.label } : {}),
  };
}

export const SNAP_ANGLE = Math.PI / 4;

export function snapAngle(from: Point, to: Point, step = SNAP_ANGLE): Point {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const angle = Math.round(Math.atan2(dy, dx) / step) * step;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const length = dx * cos + dy * sin;
  const tidy = (value: number) => Math.round(value * 1e6) / 1e6 || 0;
  return { x: tidy(from.x + length * cos), y: tidy(from.y + length * sin) };
}

export function squareDrag(from: Point, to: Point): Point {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const side = Math.max(Math.abs(dx), Math.abs(dy));
  return { x: dx < 0 ? -side : side, y: dy < 0 ? -side : side };
}

export function dragShape(shape: Shape, to: Point, constrain = false): Shape {
  switch (shape.type) {
    case "arrow":
    case "line": {
      const from = { x: shape.points[0], y: shape.points[1] };
      const end = constrain ? snapAngle(from, to) : to;
      return { ...shape, points: [from.x, from.y, end.x, end.y] };
    }
    case "freehand":
    case "highlighter":
      return { ...shape, points: [...shape.points, to.x, to.y] };
    case "magnify":
    case "rect":
    case "ellipse":
    case "blur":
    case "spotlight": {
      const { x: width, y: height } =
        constrain || shape.type === "magnify" ? squareDrag(shape, to) : { x: to.x - shape.x, y: to.y - shape.y };
      return { ...shape, width, height,
        ...(shape.type === "magnify" ? { spot: [shape.x + width / 2, shape.y + height / 2] as [number, number] } : {}) };
    }
    default:
      return shape;
  }
}

export const SMOOTH_PASSES = 2;
export const SIMPLIFY_TOLERANCE = 1;

export function smoothPath(points: number[], passes = SMOOTH_PASSES): number[] {
  let path = points;
  const count = points.length / 2;
  for (let pass = 0; pass < passes && count > 2; pass += 1) {
    const next = [...path];
    for (let i = 1; i < count - 1; i += 1) {
      for (const axis of [0, 1]) {
        next[i * 2 + axis] = (path[(i - 1) * 2 + axis] + 2 * path[i * 2 + axis] + path[(i + 1) * 2 + axis]) / 4;
      }
    }
    path = next;
  }
  return path;
}

function segmentDistance(p: Point, a: Point, b: Point): number {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const length = dx * dx + dy * dy;
  const t = length === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / length));
  return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
}

export function simplifyPath(points: number[], tolerance: number): number[] {
  const count = points.length / 2;
  if (count <= 2) return points;
  const at = (i: number): Point => ({ x: points[i * 2], y: points[i * 2 + 1] });
  const keep = new Array<boolean>(count).fill(false);
  keep[0] = true;
  keep[count - 1] = true;
  const spans: [number, number][] = [[0, count - 1]];
  while (spans.length) {
    const [first, last] = spans.pop()!;
    let farthest = -1;
    let distance = tolerance;
    for (let i = first + 1; i < last; i += 1) {
      const d = segmentDistance(at(i), at(first), at(last));
      if (d > distance) {
        distance = d;
        farthest = i;
      }
    }
    if (farthest < 0) continue;
    keep[farthest] = true;
    spans.push([first, farthest], [farthest, last]);
  }
  return points.filter((_, i) => keep[Math.floor(i / 2)]);
}

export function tidyPath(points: number[], strokeWidth: number): number[] {
  return simplifyPath(smoothPath(points), Math.max(SIMPLIFY_TOLERANCE, strokeWidth / 4));
}

export const STRAIGHTEN_MIN_LENGTH = 24;
export const STRAIGHTEN_TOLERANCE = 4;

export function straightenPath(points: number[], strokeWidth: number): number[] {
  const count = Math.floor(points.length / 2);
  if (count < 2) return points;
  const start: Point = { x: points[0], y: points[1] };
  const end: Point = { x: points[(count - 1) * 2], y: points[(count - 1) * 2 + 1] };
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  if (Math.hypot(dx, dy) < STRAIGHTEN_MIN_LENGTH) return points;
  if (Math.atan2(Math.abs(dy), Math.abs(dx)) > BAND_MAX_ANGLE) return points;
  const limit = Math.max(STRAIGHTEN_TOLERANCE, strokeWidth / 4);
  let minX = start.x;
  let maxX = start.x;
  let sumY = 0;
  for (let i = 0; i < count; i += 1) {
    const p: Point = { x: points[i * 2], y: points[i * 2 + 1] };
    if (segmentDistance(p, start, end) > limit) return points;
    if (p.x < minX) minX = p.x;
    if (p.x > maxX) maxX = p.x;
    sumY += p.y;
  }
  const meanY = sumY / count;
  return [minX, meanY, maxX, meanY];
}

export function finishShape(shape: Shape): Shape | null {
  switch (shape.type) {
    case "arrow":
    case "line": {
      const [x1, y1, x2, y2] = shape.points;
      return Math.hypot(x2 - x1, y2 - y1) < MIN_SIZE ? null : shape;
    }
    case "freehand":
    case "highlighter":
      if (shape.points.length === 2) return { ...shape, points: [...shape.points, shape.points[0] + 0.5, shape.points[1]] };
      return { ...shape, points: tidyPath(shape.points, shape.strokeWidth) };
    case "magnify":
    case "rect":
    case "ellipse":
    case "blur":
    case "spotlight": {
      const rect = normalizeRect(shape);
      return rect.width < MIN_SIZE || rect.height < MIN_SIZE ? null : { ...shape, ...rect };
    }
    default:
      return shape;
  }
}

type Size = { width: number; height: number };

export function cropAspectRatio(aspect: CropAspect, image: Size | null): number | null {
  if (aspect === "original") return image && image.width > 0 && image.height > 0 ? image.width / image.height : null;
  return CROP_ASPECTS.find((entry) => entry.aspect === aspect)?.ratio ?? null;
}

export function cropDragRatio(ratio: number | null, shift: boolean): number | null {
  return ratio ?? (shift ? 1 : null);
}

export function cropBox(start: Point, end: Point, bounds: Bounds, ratio: number | null = null): Rect {
  const { left, top, right: maxX, bottom: maxY } = boundsEdges(bounds);
  const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, Math.round(value)));
  if (!ratio) {
    const rect = normalizeRect({ x: start.x, y: start.y, width: end.x - start.x, height: end.y - start.y });
    const x = clamp(rect.x, left, maxX);
    const y = clamp(rect.y, top, maxY);
    const right = clamp(rect.x + rect.width, x, maxX);
    const bottom = clamp(rect.y + rect.height, y, maxY);
    return { x, y, width: right - x, height: bottom - y };
  }
  const sx = clamp(start.x, left, maxX);
  const sy = clamp(start.y, top, maxY);
  const dx = end.x - sx;
  const dy = end.y - sy;
  const roomX = dx < 0 ? sx - left : maxX - sx;
  const roomY = dy < 0 ? sy - top : maxY - sy;
  const exact = Math.min(Math.max(Math.abs(dx), Math.abs(dy) * ratio), roomX, roomY * ratio);
  const width = Math.min(roomX, Math.round(exact));
  const height = Math.min(roomY, Math.round(exact / ratio));
  return { x: dx < 0 ? sx - width : sx, y: dy < 0 ? sy - height : sy, width, height };
}

export function cropFromDrag(start: Point, end: Point, bounds: Bounds, ratio: number | null = null): Rect | null {
  const box = cropBox(start, end, bounds, ratio);
  return box.width < MIN_SIZE || box.height < MIN_SIZE ? null : box;
}

export function fitCropToRatio(crop: Rect, ratio: number): Rect {
  const exact = Math.min(crop.width, crop.height * ratio);
  const width = Math.max(1, Math.min(crop.width, Math.round(exact)));
  const height = Math.max(1, Math.min(crop.height, Math.round(exact / ratio)));
  return {
    x: crop.x + Math.round((crop.width - width) / 2),
    y: crop.y + Math.round((crop.height - height) / 2),
    width,
    height,
  };
}

export function moveCrop(crop: Rect, to: Point, bounds: Bounds): Rect {
  const { left, top, right, bottom } = boundsEdges(bounds);
  const clamp = (value: number, min: number, max: number) => Math.min(Math.max(min, max), Math.max(min, Math.round(value)));
  return { ...crop, x: clamp(to.x, left, right - crop.width), y: clamp(to.y, top, bottom - crop.height) };
}

export function resizeCrop(from: Rect, box: Rect, bounds: Bounds, ratio: number | null = null): Rect {
  const next = normalizeRect(box);
  const right = next.x + next.width;
  const bottom = next.y + next.height;
  const leftHeld = Math.abs(next.x - from.x) <= Math.abs(right - (from.x + from.width));
  const topHeld = Math.abs(next.y - from.y) <= Math.abs(bottom - (from.y + from.height));
  const start = { x: leftHeld ? next.x : right, y: topHeld ? next.y : bottom };
  const end = { x: leftHeld ? right : next.x, y: topHeld ? bottom : next.y };
  return cropFromDrag(start, end, bounds, ratio) ?? from;
}

export const CROP_SNAP_PX = 6;

export interface SnapLines {
  x: number[];
  y: number[];
}

export interface CropSides {
  left: boolean;
  right: boolean;
  top: boolean;
  bottom: boolean;
}

export const ALL_SIDES: CropSides = { left: true, right: true, top: true, bottom: true };

export function anchorSides(anchor: string): CropSides {
  return { left: anchor.includes("left"), right: anchor.includes("right"), top: anchor.includes("top"), bottom: anchor.includes("bottom") };
}

export function holdCropSides(from: Rect, box: Rect, moving: CropSides): Rect {
  const next = normalizeRect(box);
  const left = moving.left ? next.x : from.x;
  const right = moving.right ? next.x + next.width : from.x + from.width;
  const top = moving.top ? next.y : from.y;
  const bottom = moving.bottom ? next.y + next.height : from.y + from.height;
  return { x: left, y: top, width: right - left, height: bottom - top };
}

export function nearestLine(value: number, lines: number[], threshold: number): number | null {
  let best: number | null = null;
  for (const line of lines) {
    const distance = Math.abs(line - value);
    if (distance <= threshold && (best === null || distance < Math.abs(best - value))) best = line;
  }
  return best;
}

function axisLines(found: number[], min: number, max: number): number[] {
  return [min, ...found.filter((line) => line > min && line < max), max];
}

function snapSpan(
  start: number,
  size: number,
  moveStart: boolean,
  moveEnd: boolean,
  lines: number[],
  threshold: number,
  min: number,
  max: number,
): [number, number] {
  const end = start + size;
  if (moveStart && moveEnd) {
    const toStart = nearestLine(start, lines, threshold);
    const toEnd = nearestLine(end, lines, threshold);
    const shifts = [toStart === null ? null : toStart - start, toEnd === null ? null : toEnd - end]
      .filter((shift): shift is number => shift !== null && start + shift >= min && end + shift <= max)
      .sort((a, b) => Math.abs(a) - Math.abs(b));
    return shifts.length ? [start + shifts[0], size] : [start, size];
  }
  if (moveStart) {
    const line = nearestLine(start, lines, threshold);
    if (line !== null && end - line >= MIN_SIZE) return [line, end - line];
  } else if (moveEnd) {
    const line = nearestLine(end, lines, threshold);
    if (line !== null && line - start >= MIN_SIZE) return [start, line - start];
  }
  return [start, size];
}

export function snapCropEdges(crop: Rect, moving: CropSides, lines: SnapLines, threshold: number, bounds: Bounds, ratio: number | null = null): Rect {
  const edges = boundsEdges(bounds);
  const xs = axisLines(lines.x, edges.left, edges.right);
  const ys = axisLines(lines.y, edges.top, edges.bottom);
  const moveX = moving.left && moving.right;
  const moveY = moving.top && moving.bottom;
  if (!ratio || moveX || moveY) {
    const [x, width] = snapSpan(crop.x, crop.width, moving.left, moving.right, xs, threshold, edges.left, edges.right);
    const [y, height] = snapSpan(crop.y, crop.height, moving.top, moving.bottom, ys, threshold, edges.top, edges.bottom);
    return { x, y, width, height };
  }
  const left = crop.x;
  const right = crop.x + crop.width;
  const top = crop.y;
  const bottom = crop.y + crop.height;
  const place = (width: number, height: number): Rect => ({
    x: moving.left ? right - width : left,
    y: moving.top ? bottom - height : top,
    width,
    height,
  });
  const inside = (rect: Rect) =>
    rect.width >= MIN_SIZE &&
    rect.height >= MIN_SIZE &&
    rect.x >= edges.left &&
    rect.y >= edges.top &&
    rect.x + rect.width <= edges.right &&
    rect.y + rect.height <= edges.bottom;
  const candidates: { rect: Rect; distance: number }[] = [];
  if (moving.left || moving.right) {
    const edge = moving.left ? left : right;
    const line = nearestLine(edge, xs, threshold);
    if (line !== null) {
      const width = moving.left ? right - line : line - left;
      candidates.push({ rect: place(width, Math.round(width / ratio)), distance: Math.abs(line - edge) });
    }
  }
  if (moving.top || moving.bottom) {
    const edge = moving.top ? top : bottom;
    const line = nearestLine(edge, ys, threshold);
    if (line !== null) {
      const height = moving.top ? bottom - line : line - top;
      candidates.push({ rect: place(Math.round(height * ratio), height), distance: Math.abs(line - edge) });
    }
  }
  const best = candidates.filter((candidate) => inside(candidate.rect)).sort((a, b) => a.distance - b.distance)[0];
  return best ? best.rect : crop;
}

export function snapCropDrag(start: Point, end: Point, bounds: Bounds, ratio: number | null, lines: SnapLines, threshold: number): Rect {
  const raw = cropBox(start, end, bounds, ratio);
  if (raw.width < MIN_SIZE || raw.height < MIN_SIZE) return raw;
  const edges = boundsEdges(bounds);
  const from = {
    x: nearestLine(start.x, axisLines(lines.x, edges.left, edges.right), threshold) ?? start.x,
    y: nearestLine(start.y, axisLines(lines.y, edges.top, edges.bottom), threshold) ?? start.y,
  };
  const box = cropBox(from, end, bounds, ratio);
  const sides = { left: end.x < from.x, right: end.x >= from.x, top: end.y < from.y, bottom: end.y >= from.y };
  return snapCropEdges(box, sides, lines, threshold, bounds, ratio);
}

export function withCaptureBorders(lines: SnapLines, shown: Size): SnapLines {
  const ascending = (a: number, b: number) => a - b;
  const add = (found: number[], max: number) => [...new Set([...found, 0, max])].sort(ascending);
  return { x: add(lines.x, shown.width), y: add(lines.y, shown.height) };
}

export function cropToCapture(shown: Rect, size: Size, o: Orientation): Rect {
  const a = toCapture({ x: shown.x, y: shown.y }, size, o);
  const b = toCapture({ x: shown.x + shown.width, y: shown.y + shown.height }, size, o);
  const x = Math.round(Math.min(a.x, b.x));
  const y = Math.round(Math.min(a.y, b.y));
  return { x, y, width: Math.round(Math.max(a.x, b.x)) - x, height: Math.round(Math.max(a.y, b.y)) - y };
}

export interface NodeTransform {
  x: number;
  y: number;
  scaleX: number;
  scaleY: number;
  rotation?: number;
}

export const CORNER_ANCHORS = ["top-left", "top-right", "bottom-left", "bottom-right"];
export const ALL_ANCHORS = [...CORNER_ANCHORS, "top-center", "middle-left", "middle-right", "bottom-center"];

export function anchorsFor(shape: Shape | null): string[] {
  return keepsRatio(shape) ? CORNER_ANCHORS : ALL_ANCHORS;
}

export function keepsRatio(shape: Shape | null): boolean {
  return (
    shape?.type === "text" ||
    shape?.type === "callout" ||
    shape?.type === "step" ||
    shape?.type === "magnify" ||
    shape?.type === "image" ||
    shape?.type === "stamp"
  );
}

const TURNS_OVER = new Set<Shape["type"]>(["arrow", "line", "freehand", "highlighter", "rect", "ellipse", "blur", "spotlight"]);

export function turnsOver(type: Shape["type"] | undefined): boolean {
  return type !== undefined && TURNS_OVER.has(type);
}

export const MIN_STAMP_SIZE = 8;

export function withStampRotation(shape: StampShape, degrees: number): StampShape {
  const turned = Math.round((((degrees % 360) + 360) % 360) * 100) / 100;
  const next = { ...shape };
  if (turned === 0 || turned === 360 || !Number.isFinite(turned)) delete next.rotation;
  else next.rotation = turned;
  return next;
}

function uniformScale(t: NodeTransform): number {
  const x = Math.abs(t.scaleX) || 1;
  const y = Math.abs(t.scaleY) || 1;
  return Math.abs(Math.log(x)) >= Math.abs(Math.log(y)) ? x : y;
}

export function transformShape(shape: Shape, t: NodeTransform): Shape {
  switch (shape.type) {
    case "arrow":
    case "line": {
      const points = shape.points.map((value, i) => (i % 2 === 0 ? t.x + value * t.scaleX : t.y + value * t.scaleY));
      const moved = { ...shape, points };
      if (shape.control) {
        const [cx, cy] = shape.control;
        moved.control = [t.x + cx * t.scaleX, t.y + cy * t.scaleY];
      }
      if (shape.elbow) {
        const { axis, at } = shape.elbow;
        moved.elbow = { axis, at: axis === "x" ? t.x + at * t.scaleX : t.y + at * t.scaleY };
      }
      return moved;
    }
    case "freehand":
    case "highlighter":
      return {
        ...shape,
        points: shape.points.map((value, i) => (i % 2 === 0 ? t.x + value * t.scaleX : t.y + value * t.scaleY)),
      };
    case "rect":
    case "ellipse":
    case "blur":
    case "spotlight":
      return {
        ...shape,
        ...normalizeRect({ x: t.x, y: t.y, width: shape.width * t.scaleX, height: shape.height * t.scaleY }),
      };
    case "image":
      return {
        ...shape,
        ...normalizeRect({
          x: t.x,
          y: t.y,
          width: Math.max(MIN_SIZE, shape.width * Math.abs(t.scaleX)),
          height: Math.max(MIN_SIZE, shape.height * Math.abs(t.scaleY)),
        }),
      };
    case "magnify": {
      const side = Math.max(MIN_SIZE, shape.width * uniformScale(t));
      return { ...shape, x: t.x, y: t.y, width: side, height: side };
    }
    case "text":
      return { ...shape, x: t.x, y: t.y, fontSize: Math.max(6, shape.fontSize * uniformScale(t)) };
    case "callout": {
      const moved = t.scaleX === 1 && t.scaleY === 1;
      const tail = moved ? { x: shape.tail.x + t.x - shape.x, y: shape.tail.y + t.y - shape.y } : shape.tail;
      return { ...shape, x: t.x, y: t.y, fontSize: Math.max(6, shape.fontSize * uniformScale(t)), tail };
    }
    case "step":
      return { ...shape, x: t.x, y: t.y, radius: Math.max(6, shape.radius * uniformScale(t)) };
    case "stamp": {
      const next = { ...shape, x: t.x, y: t.y, size: Math.max(MIN_STAMP_SIZE, shape.size * uniformScale(t)) };
      return t.rotation === undefined ? next : withStampRotation(next, t.rotation);
    }
  }
}

export const STRAIGHTEN_SNAP = 6;

export function hasLineHandles(shape: Shape | null): shape is LineShape {
  return shape?.type === "arrow" || shape?.type === "line";
}

const lineEnds = (shape: LineShape): [Point, Point] => [
  { x: shape.points[0], y: shape.points[1] },
  { x: shape.points[2], y: shape.points[3] },
];

export function curveMidpoint(shape: LineShape): Point {
  const [start, end] = lineEnds(shape);
  const chord = { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 };
  if (!shape.control) return chord;
  const [cx, cy] = shape.control;
  return { x: chord.x / 2 + cx / 2, y: chord.y / 2 + cy / 2 };
}

export function controlFromHandle(start: Point, end: Point, handle: Point): [number, number] {
  return [2 * handle.x - (start.x + end.x) / 2, 2 * handle.y - (start.y + end.y) / 2];
}

export function bendLine(shape: LineShape, handle: Point, snap: number): LineShape {
  const [start, end] = lineEnds(shape);
  const chord = { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 };
  if (Math.hypot(handle.x - chord.x, handle.y - chord.y) <= snap) {
    const straight = { ...shape };
    delete straight.control;
    return straight;
  }
  return { ...shape, control: controlFromHandle(start, end, handle) };
}

export function moveLineEnd(shape: LineShape, end: 0 | 1, to: Point): LineShape {
  const points = end === 0 ? [to.x, to.y, shape.points[2], shape.points[3]] : [shape.points[0], shape.points[1], to.x, to.y];
  if (!shape.control) return { ...shape, points };
  const [oldStart, oldEnd] = lineEnds(shape);
  const moved = { ...shape, points };
  const [newStart, newEnd] = lineEnds(moved);
  const mid = curveMidpoint(shape);
  const oldChord = { x: oldEnd.x - oldStart.x, y: oldEnd.y - oldStart.y };
  const newChord = { x: newEnd.x - newStart.x, y: newEnd.y - newStart.y };
  const oldLength = Math.hypot(oldChord.x, oldChord.y);
  const newLength = Math.hypot(newChord.x, newChord.y);
  if (oldLength === 0 || newLength === 0) return moved;
  const rel = { x: mid.x - (oldStart.x + oldEnd.x) / 2, y: mid.y - (oldStart.y + oldEnd.y) / 2 };
  const along = (rel.x * oldChord.x + rel.y * oldChord.y) / oldLength / oldLength;
  const across = (rel.y * oldChord.x - rel.x * oldChord.y) / oldLength / oldLength;
  const handle = {
    x: (newStart.x + newEnd.x) / 2 + along * newChord.x - across * newChord.y,
    y: (newStart.y + newEnd.y) / 2 + along * newChord.y + across * newChord.x,
  };
  return { ...moved, control: controlFromHandle(newStart, newEnd, handle) };
}

export function curvePoints(shape: LineShape): number[] {
  if (!shape.control) return shape.points;
  const [x0, y0, x2, y2] = shape.points;
  const [cx, cy] = shape.control;
  const third = 2 / 3;
  return [x0, y0, x0 + third * (cx - x0), y0 + third * (cy - y0), x2 + third * (cx - x2), y2 + third * (cy - y2), x2, y2];
}

export function moveShape(shape: Shape, dx: number, dy: number): Shape {
  if (shape.type === "magnify") return { ...shape, x: shape.x + dx, y: shape.y + dy, spot: [shape.spot[0] + dx, shape.spot[1] + dy] };
  if ("points" in shape) return transformShape(shape, { x: dx, y: dy, scaleX: 1, scaleY: 1 });
  return transformShape(shape, { x: shape.x + dx, y: shape.y + dy, scaleX: 1, scaleY: 1 });
}

export function stepNumbers(shapes: Shape[]): Map<string, number> {
  const steps = shapes.filter((shape) => shape.type === "step");
  const counted = steps.filter(isCounted).sort((a, b) => (a.order ?? Infinity) - (b.order ?? Infinity) || 0);
  const places = new Map(counted.map((step, i) => [step.id, i + 1]));
  return new Map(steps.map((step) => [step.id, step.number ?? places.get(step.id) ?? 0]));
}

function isCounted(shape: Shape): shape is StepShape {
  return shape.type === "step" && shape.number === undefined;
}

export function restyleShape(shape: Shape, style: Partial<Style>): Shape {
  const next = restyled(shape, style);
  return JSON.stringify(next) === JSON.stringify(shape) ? shape : next;
}

function restyled(shape: Shape, style: Partial<Style>): Shape {
  if (shape.type === "spotlight" || shape.type === "image") return shape;
  if (shape.type === "stamp") return restyleStamp(shape, style);
  if (shape.type === "blur") {
    let next = shape;
    if (style.blurStrength && style.blurStrength !== next.pixelSize) next = { ...next, pixelSize: style.blurStrength };
    if (style.blurMode && style.blurMode !== blurMode(next)) {
      const plain = { ...next };
      delete plain.mode;
      delete plain.solid;
      next = { ...plain, ...blurModeFields(style.blurMode) };
    }
    return next;
  }
  let next: Shape = style.color ? { ...shape, color: style.color } : shape;
  if (style.strokeWidth && "strokeWidth" in next) {
    const strokeWidth =
      next.type === "highlighter"
        ? next.band !== undefined
          ? next.band + style.strokeWidth
          : highlighterWidth(style.strokeWidth, style.captureScale)
        : style.strokeWidth;
    if (strokeWidth !== next.strokeWidth) next = { ...next, strokeWidth };
  }
  if (style.fontSize && (next.type === "text" || next.type === "callout") && style.fontSize !== next.fontSize) {
    next = { ...next, fontSize: style.fontSize };
  }
  if (style.stepRadius && next.type === "step" && style.stepRadius !== next.radius) {
    next = { ...next, radius: style.stepRadius };
  }
  if (style.fill !== undefined && (next.type === "rect" || next.type === "ellipse")) {
    next = { ...next, fill: style.fill };
  }
  if ((style.background !== undefined || style.textStyle !== undefined) && next.type === "text") {
    const look = textLook(style);
    if (look !== textLook(next)) {
      const plain: TextShape = { ...next };
      delete plain.background;
      delete plain.textStyle;
      next = { ...plain, ...textLookFields(look) };
    }
  } else if (style.background !== undefined && next.type === "callout") {
    next = { ...next, background: style.background };
  }
  if (next.type === "arrow" && style.arrowStyle && style.arrowStyle !== arrowStyle(next.arrowStyle)) {
    next = { ...next, arrowStyle: style.arrowStyle };
    if (style.arrowStyle === "classic") delete next.arrowStyle;
    if (style.arrowStyle !== "elbow") delete next.elbow;
  }
  if (next.type === "magnify") {
    if (style.zoom !== undefined) next = { ...next, zoom: style.zoom };
    if (style.lens !== undefined) next = { ...next, lens: style.lens === "square" ? "square" : undefined };
    if (style.lensLine !== undefined) next = { ...next, line: style.lensLine || undefined };
  }
  return next;
}

export function blurMode(shape: Pick<BlurShape, "mode" | "solid">): BlurMode {
  return shape.solid ? "solid" : (shape.mode ?? "pixelate");
}

export function blurModeFields(mode: BlurMode | undefined): Pick<BlurShape, "mode" | "solid"> {
  if (mode === "solid") return { solid: true };
  return mode === "blur" ? { mode } : {};
}

export function textLook(text: Pick<TextShape, "background" | "textStyle">): TextLook {
  if (text.background) return "pill";
  return text.textStyle === "outline" || text.textStyle === "shadow" ? text.textStyle : "plain";
}

export function textLookStyle(look: TextLook): Pick<Style, "background" | "textStyle"> {
  return { background: look === "pill", textStyle: look === "outline" || look === "shadow" ? look : undefined };
}

export function textLookFields(look: TextLook): Pick<TextShape, "background" | "textStyle"> {
  if (look === "pill") return { background: true };
  if (look === "outline" || look === "shadow") return { textStyle: look };
  return {};
}

export function restyleStamp(shape: StampShape, style: Partial<Style>): StampShape {
  let next = shape;
  const pick = style.stamp ? stampPick(style.stamp) : null;
  if (pick && !(needsLabel(pick) && shape.name !== KEYCAP.name)) {
    const label = pick.name === KEYCAP.name ? (pick.label ?? shape.label) : undefined;
    if (pick.name !== shape.name || label !== shape.label) {
      next = { ...shape, name: pick.name };
      if (label) next.label = label;
      else delete next.label;
      if (!takesColor(pick.name)) delete next.color;
      else if (!next.color) next.color = style.color ?? COLORS[0];
    }
  }
  if (style.color && takesColor(next.name) && next.color !== style.color) next = { ...next, color: style.color };
  if (style.stampSize && style.stampSize !== next.size) next = { ...next, size: style.stampSize };
  return next;
}

export function duplicateShape(shape: Shape, id = newId(), offset: Point = { x: DUPLICATE_OFFSET, y: DUPLICATE_OFFSET }): Shape {
  const copy = { ...moveShape(shape, offset.x, offset.y), id };
  if (copy.type === "step") delete copy.order;
  return copy;
}

export function nudgeDelta(key: string, shift: boolean): Point | null {
  const step = shift ? 10 : 1;
  switch (key) {
    case "ArrowLeft":
      return { x: -step, y: 0 };
    case "ArrowRight":
      return { x: step, y: 0 };
    case "ArrowUp":
      return { x: 0, y: -step };
    case "ArrowDown":
      return { x: 0, y: step };
    default:
      return null;
  }
}

export const HOLD_MS = 250;

export function releaseRestores(heldMs: number, used: boolean): boolean {
  return used || heldMs >= HOLD_MS;
}

export function modifierTool(event: { ctrlKey: boolean; metaKey: boolean; altKey: boolean }, active?: Tool): Tool | null {
  if (event.ctrlKey || event.metaKey) return "rect";
  if (event.altKey && active !== "crop" && active !== "cut") return "arrow";
  return null;
}

export function colorForKey(key: string): string | null {
  if (!/^[1-9]$/.test(key)) return null;
  return COLORS[Number(key) - 1] ?? null;
}

export function stepStrokeWidth(current: number, direction: -1 | 1, presets: number[] = STROKE_WIDTHS): number {
  if (direction > 0) return presets.find((width) => width > current) ?? current;
  return [...presets].reverse().find((width) => width < current) ?? current;
}

export function overlaps(rects: Rect[], box: Rect): Rect[] {
  return rects.flatMap((rect) => {
    const x = Math.max(rect.x, box.x);
    const y = Math.max(rect.y, box.y);
    const width = Math.min(rect.x + rect.width, box.x + box.width) - x;
    const height = Math.min(rect.y + rect.height, box.y + box.height) - y;
    return width > 0 && height > 0 ? [{ x, y, width, height }] : [];
  });
}

export function spotlightDim(bounds: Rect, holes: Rect[]): Rect[] {
  const right = bounds.x + bounds.width;
  const bottom = bounds.y + bounds.height;
  const lit = holes
    .map(normalizeRect)
    .map((hole) => {
      const x = Math.max(bounds.x, hole.x);
      const y = Math.max(bounds.y, hole.y);
      return { x, y, width: Math.min(right, hole.x + hole.width) - x, height: Math.min(bottom, hole.y + hole.height) - y };
    })
    .filter((hole) => hole.width > 0 && hole.height > 0);
  if (lit.length === 0) return [];
  const cuts = (values: number[]) => [...new Set(values)].sort((a, b) => a - b);
  const xs = cuts([bounds.x, right, ...lit.flatMap((hole) => [hole.x, hole.x + hole.width])]);
  const ys = cuts([bounds.y, bottom, ...lit.flatMap((hole) => [hole.y, hole.y + hole.height])]);
  const dim: Rect[] = [];
  for (let row = 0; row < ys.length - 1; row += 1) {
    const cy = (ys[row] + ys[row + 1]) / 2;
    let run: Rect | null = null;
    for (let col = 0; col < xs.length - 1; col += 1) {
      const cx = (xs[col] + xs[col + 1]) / 2;
      if (lit.some((hole) => cx > hole.x && cx < hole.x + hole.width && cy > hole.y && cy < hole.y + hole.height)) {
        run = null;
      } else if (run) {
        run.width = xs[col + 1] - run.x;
      } else {
        run = { x: xs[col], y: ys[row], width: xs[col + 1] - xs[col], height: ys[row + 1] - ys[row] };
        dim.push(run);
      }
    }
  }
  return dim;
}

function hexChannels(color: string): [number, number, number] | null {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(color.trim())?.[1];
  if (!hex) return null;
  const full = hex.length === 3 ? [...hex].map((digit) => digit + digit).join("") : hex;
  return [0, 2, 4].map((at) => parseInt(full.slice(at, at + 2), 16)) as [number, number, number];
}

export function withAlpha(color: string, alpha: number): string {
  const channels = hexChannels(color);
  return channels ? `rgba(${channels.join(", ")}, ${alpha})` : color;
}

export function contrastColor(color: string): string {
  const channels = hexChannels(color);
  if (!channels) return "#ffffff";
  const [r, g, b] = channels;
  return (r * 299 + g * 587 + b * 114) / 1000 > 160 ? "#1f2328" : "#ffffff";
}

export function textShadowColor(color: string): string {
  const channels = hexChannels(color);
  if (!channels) return "#000000";
  const [r, g, b] = channels;
  return (r * 299 + g * 587 + b * 114) / 1000 < 64 ? "#ffffff" : "#000000";
}

export function addShape(doc: Annotations, shape: Shape): Annotations {
  return { ...doc, shapes: [...doc.shapes, shape] };
}

export function replaceShape(doc: Annotations, shape: Shape): Annotations {
  if (doc.shapes.includes(shape)) return doc;
  return { ...doc, shapes: doc.shapes.map((old) => (old.id === shape.id ? shape : old)) };
}

export function withBadgeNumbers(doc: Annotations, saved: readonly Shape[]): Annotations {
  const numbers = new Map(saved.flatMap((shape) => (shape.type === "step" && shape.number !== undefined ? [[shape.id, shape.number]] : [])));
  let changed = false;
  const shapes = doc.shapes.map((shape) => {
    const number = numbers.get(shape.id);
    if (shape.type !== "step" || shape.number === undefined || number === undefined || number === shape.number) return shape;
    changed = true;
    return { ...shape, number };
  });
  return changed ? { ...doc, shapes } : doc;
}

export function deleteShape(doc: Annotations, id: string): Annotations {
  const shapes = doc.shapes.filter((shape) => shape.id !== id);
  return shapes.length === doc.shapes.length ? doc : { ...doc, shapes };
}

export function reorderShape(doc: Annotations, id: string, direction: 1 | -1): Annotations {
  const from = doc.shapes.findIndex((shape) => shape.id === id);
  const to = from + direction;
  if (from < 0 || to < 0 || to >= doc.shapes.length) return doc;
  const passesStep = isCounted(doc.shapes[from]) && isCounted(doc.shapes[to]);
  const numbers = passesStep ? stepNumbers(doc.shapes) : null;
  const shapes = doc.shapes.map((shape) => (numbers && isCounted(shape) ? { ...shape, order: numbers.get(shape.id) } : shape));
  [shapes[from], shapes[to]] = [shapes[to], shapes[from]];
  return { ...doc, shapes };
}

export interface Placing {
  capture: Size;
  orientation: Orientation;
}

function uprightImage(src: string, shown: Rect, { capture, orientation }: Placing, id: string): ImageShape {
  return withOrientation<ImageShape>({ id, type: "image", src, ...cropToCapture(shown, capture, orientation) }, inverse(orientation));
}

export function imageAt(src: string, size: Size, shown: Point, on: Placing, id = newId()): ImageShape {
  return uprightImage(src, { x: Math.round(shown.x - size.width / 2), y: Math.round(shown.y - size.height / 2), ...size }, on, id);
}

export function imageBeside(src: string, size: Size, canvas: Rect, on: Placing, id = newId()): ImageShape {
  const shown = orientRect(canvas, on.capture, on.orientation);
  return uprightImage(src, { x: shown.x + shown.width, y: 0, ...size }, on, id);
}

export const WHEEL_RADIUS = 88;
export const WHEEL_REACH = WHEEL_RADIUS + 28;

export function ringPosition(index: number, count: number, radius = WHEEL_RADIUS): Point {
  const angle = -Math.PI / 2 + (index * 2 * Math.PI) / count;
  return { x: Math.round(radius * Math.cos(angle)), y: Math.round(radius * Math.sin(angle)) };
}

export function clampWheel(at: Point, size: { width: number; height: number }): Point {
  const clamp = (value: number, max: number) => Math.min(Math.max(value, WHEEL_REACH), Math.max(WHEEL_REACH, max - WHEEL_REACH));
  return { x: clamp(at.x, size.width), y: clamp(at.y, size.height) };
}
