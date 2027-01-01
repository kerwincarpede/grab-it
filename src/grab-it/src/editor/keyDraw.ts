import type { Point, Rect, Shape, Style, Tool } from "./model";
import { boundsEdges, orientRect, toCapture, toCaptureDelta, type Bounds, type Orientation } from "./orient";
import { beginShape, dragShape, MIN_SIZE, moveLineEnd, normalizeRect } from "./tools";

type Size = { width: number; height: number };

export function seenPart(area: Rect, view: { scale: number; x: number; y: number }, window: Size): Rect {
  const left = Math.max(area.x, -view.x / view.scale);
  const top = Math.max(area.y, -view.y / view.scale);
  const right = Math.min(area.x + area.width, (window.width - view.x) / view.scale);
  const bottom = Math.min(area.y + area.height, (window.height - view.y) / view.scale);
  return right - left >= MIN_SIZE && bottom - top >= MIN_SIZE ? { x: left, y: top, width: right - left, height: bottom - top } : area;
}

export function middleOf(rect: Rect, share: number): Rect {
  const side = (length: number) => Math.min(Math.ceil(length), Math.max(MIN_SIZE, Math.round(length * share)));
  const [width, height] = [side(rect.width), side(rect.height)];
  return { x: Math.round(rect.x + (rect.width - width) / 2), y: Math.round(rect.y + (rect.height - height) / 2), width, height };
}

export function shapeIn(tool: Tool, shown: Rect, style: Style, size: Size, o: Orientation): Shape | null {
  const level = tool === "line" || tool === "highlighter";
  const top = level ? shown.y + shown.height / 2 : shown.y;
  const from = toCapture({ x: shown.x, y: top }, size, o);
  const to = toCapture({ x: shown.x + shown.width, y: level ? top : shown.y + shown.height }, size, o);
  const shape = tool === "freehand" ? null : beginShape(tool, from, style);
  return shape && dragShape(shape, to);
}

export function resizeShape(shape: Shape, by: Point, size: Size, o: Orientation): Shape {
  if ("points" in shape) {
    if (shape.points.length !== 4) return shape;
    const { x, y } = toCaptureDelta(by, o);
    const end = { x: shape.points[2] + x, y: shape.points[3] + y };
    if (shape.type === "arrow" || shape.type === "line") return moveLineEnd(shape, 1, end);
    return { ...shape, points: [shape.points[0], shape.points[1], end.x, end.y] };
  }
  if (!("width" in shape)) return shape;
  const shown = orientRect(shape, size, o);
  let width = Math.max(MIN_SIZE, shown.width + by.x);
  let height = Math.max(MIN_SIZE, shown.height + by.y);
  if (shape.type === "magnify" || shape.type === "image") {
    const grown = by.x === 0 ? height / shown.height : width / shown.width;
    width = shown.width * grown;
    height = shown.height * grown;
    if (Math.min(width, height) < MIN_SIZE) return shape;
  }
  if (width === shown.width && height === shown.height) return shape;
  const from = toCapture(shown, size, o);
  const to = toCapture({ x: shown.x + width, y: shown.y + height }, size, o);
  return { ...shape, ...normalizeRect({ x: from.x, y: from.y, width: to.x - from.x, height: to.y - from.y }) };
}

export function stepCropSize(crop: Rect, by: Point, bounds: Bounds, ratio: number | null): Rect {
  const { right, bottom } = boundsEdges(bounds);
  const room = { width: right - crop.x, height: bottom - crop.y };
  let width = crop.width + by.x;
  let height = crop.height + by.y;
  if (!ratio) {
    width = Math.max(MIN_SIZE, Math.min(room.width, width));
    height = Math.max(MIN_SIZE, Math.min(room.height, height));
    return { ...crop, width, height };
  }
  if (by.x === 0) width = Math.round(height * ratio);
  else height = Math.round(width / ratio);
  const fits = Math.min(width, height) >= MIN_SIZE && width <= room.width && height <= room.height;
  return fits ? { ...crop, width, height } : crop;
}

export function neighbourId(ids: string[], current: string | null, direction: 1 | -1): string | null {
  if (ids.length === 0) return null;
  const at = current === null ? -1 : ids.indexOf(current);
  if (at < 0) return direction === 1 ? ids[0] : ids[ids.length - 1];
  return ids[(at + direction + ids.length) % ids.length];
}
