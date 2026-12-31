import { elbowRoute, isElbow } from "./arrowStyles";
import { extent } from "./cut";
import type { Annotations, BoxShape, LineShape, Point, Rect, Rotation, Shape, SpotlightShape, Style } from "./model";
import { deleteShape, duplicateShape, moveShape, newId, normalizeRect, reorderShape, restyleShape, transformShape } from "./tools";

type Segment = [number, number, number, number];

const CURVE_STEPS = 16;

export function toggled(ids: readonly string[], id: string): string[] {
  return ids.includes(id) ? ids.filter((kept) => kept !== id) : [...ids, id];
}

export const grow = (rect: Rect, by: number): Rect => ({ x: rect.x - by, y: rect.y - by, width: rect.width + by * 2, height: rect.height + by * 2 });

export function shapeBox(shape: Shape, rotation: Rotation = 0): Rect {
  const [left, right] = extent(shape, "x", rotation);
  const [top, bottom] = extent(shape, "y", rotation);
  return { x: left, y: top, width: right - left, height: bottom - top };
}

export function outlineBox(shape: Shape, rotation: Rotation, gap: number): Rect {
  return grow(shapeBox(shape, rotation), gap + ("strokeWidth" in shape ? shape.strokeWidth / 2 : 0));
}

export function linePath(shape: LineShape): number[] {
  const [x0, y0, x1, y1] = shape.points;
  if (isElbow(shape)) {
    const { axis, at } = elbowRoute(shape);
    return axis === "x" ? [x0, y0, at, y0, at, y1, x1, y1] : [x0, y0, x0, at, x1, at, x1, y1];
  }
  if (!shape.control) return shape.points;
  const [cx, cy] = shape.control;
  return Array.from({ length: CURVE_STEPS + 1 }, (_, i) => i / CURVE_STEPS).flatMap((t) => {
    const s = 1 - t;
    return [s * s * x0 + 2 * s * t * cx + t * t * x1, s * s * y0 + 2 * s * t * cy + t * t * y1];
  });
}

function crosses([x0, y0, x1, y1]: Segment, area: Rect): boolean {
  let from = 0;
  let to = 1;
  for (const [start, length, low, high] of [
    [x0, x1 - x0, area.x, area.x + area.width],
    [y0, y1 - y0, area.y, area.y + area.height],
  ]) {
    if (length === 0) {
      if (start < low || start > high) return false;
      continue;
    }
    const a = (low - start) / length;
    const b = (high - start) / length;
    from = Math.max(from, Math.min(a, b));
    to = Math.min(to, Math.max(a, b));
  }
  return from <= to;
}

const overlap = (a: Rect, b: Rect) => a.x <= b.x + b.width && b.x <= a.x + a.width && a.y <= b.y + b.height && b.y <= a.y + a.height;

const holds = (outer: Rect, inner: Rect) =>
  outer.width > 0 && outer.height > 0 && outer.x < inner.x && outer.y < inner.y &&
  outer.x + outer.width > inner.x + inner.width && outer.y + outer.height > inner.y + inner.height;

export function touches(shape: Shape, area: Rect, rotation: Rotation = 0): boolean {
  switch (shape.type) {
    case "arrow":
    case "line":
    case "freehand":
    case "highlighter": {
      const path = "control" in shape || shape.type === "arrow" || shape.type === "line" ? linePath(shape as LineShape) : shape.points;
      const reach = grow(area, shape.strokeWidth / 2);
      for (let i = 0; i + 3 < path.length; i += 2) {
        if (crosses([path[i], path[i + 1], path[i + 2], path[i + 3]], reach)) return true;
      }
      return path.length === 2 && overlap(reach, { x: path[0], y: path[1], width: 0, height: 0 });
    }
    case "rect":
    case "ellipse":
    case "spotlight": {
      const box = normalizeRect(shape);
      const edge = shape.type === "spotlight" ? 0 : shape.strokeWidth / 2;
      if (!overlap(grow(box, edge), area)) return false;
      return (shape.type !== "spotlight" && Boolean(shape.fill)) || !holds(grow(box, -edge), area);
    }
    default:
      return overlap(shapeBox(shape, rotation), area);
  }
}

export function shapesIn(shapes: Shape[], area: Rect, rotation: Rotation = 0): string[] {
  return shapes.filter((shape) => touches(shape, area, rotation)).map((shape) => shape.id);
}

export function isOutline(shape: Shape): boolean {
  if (shape.type === "rect" || shape.type === "ellipse") return !shape.fill;
  return "points" in shape || shape.type === "spotlight";
}

export type InsideShape = BoxShape | SpotlightShape;

export function insides(shapes: Shape[], picked: string | null): InsideShape[] {
  const area = ({ width, height }: InsideShape) => Math.abs(width * height);
  const open = shapes.filter((shape): shape is BoxShape => (shape.type === "rect" || shape.type === "ellipse") && !shape.fill);
  const lit = shapes.filter((shape): shape is SpotlightShape => shape.type === "spotlight" && shape.id === picked);
  return [...lit, ...open.sort((a, b) => area(b) - area(a))];
}

function mapPicked(doc: Annotations, ids: readonly string[], change: (shape: Shape) => Shape): Annotations {
  const picked = new Set(ids);
  let changed = false;
  const shapes = doc.shapes.map((shape) => {
    const next = picked.has(shape.id) ? change(shape) : shape;
    if (next !== shape) changed = true;
    return next;
  });
  return changed ? { ...doc, shapes } : doc;
}

export function nodeOrigin(shape: Shape): Point {
  if ("points" in shape) return { x: 0, y: 0 };
  if ("width" in shape) {
    const { x, y } = normalizeRect(shape);
    return { x, y };
  }
  return { x: shape.x, y: shape.y };
}

export function dragShapes(doc: Annotations, ids: readonly string[], by: Point): Annotations {
  if (by.x === 0 && by.y === 0) return doc;
  return mapPicked(doc, ids, (shape) => {
    const from = nodeOrigin(shape);
    return transformShape(shape, { x: from.x + by.x, y: from.y + by.y, scaleX: 1, scaleY: 1 });
  });
}

export function nudgeShapes(doc: Annotations, ids: readonly string[], by: Point): Annotations {
  return mapPicked(doc, ids, (shape) => moveShape(shape, by.x, by.y));
}

export function restyleShapes(doc: Annotations, ids: readonly string[], style: Partial<Style>): Annotations {
  return mapPicked(doc, ids, (shape) => restyleShape(shape, style));
}

export function deleteShapes(doc: Annotations, ids: readonly string[]): Annotations {
  return ids.reduce(deleteShape, doc);
}

export function duplicateShapes(doc: Annotations, ids: readonly string[], by: Point): { doc: Annotations; ids: string[] } {
  const picked = new Set(ids);
  const copies = doc.shapes.filter((shape) => picked.has(shape.id)).map((shape) => duplicateShape(shape, newId(), by));
  if (copies.length === 0) return { doc, ids: [] };
  return { doc: { ...doc, shapes: [...doc.shapes, ...copies] }, ids: copies.map((shape) => shape.id) };
}

export function reorderShapes(doc: Annotations, ids: readonly string[], direction: 1 | -1): Annotations {
  const picked = new Set(ids);
  const order = doc.shapes.map((shape) => shape.id).filter((id) => picked.has(id));
  if (direction === 1) order.reverse();
  return order.reduce((now, id) => {
    const neighbour = now.shapes[now.shapes.findIndex((shape) => shape.id === id) + direction];
    return neighbour && !picked.has(neighbour.id) ? reorderShape(now, id, direction) : now;
  }, doc);
}

export function moveToEnd(doc: Annotations, ids: readonly string[], direction: 1 | -1): Annotations {
  let now = doc;
  for (let next = reorderShapes(now, ids, direction); next !== now; next = reorderShapes(now, ids, direction)) now = next;
  return now;
}

export function sharedType(shapes: Shape[]): Shape["type"] | null {
  return shapes.length > 0 && shapes.every((shape) => shape.type === shapes[0].type) ? shapes[0].type : null;
}
