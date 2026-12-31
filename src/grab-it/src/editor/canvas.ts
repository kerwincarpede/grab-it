import { arrowGeometry, type ArrowPart } from "./arrowStyles";
import { calloutOutline, labelPadding } from "./callout";
import { canvasBounds, type Annotations, type LineShape, type Rect, type Rotation, type Shape } from "./model";
import { grow, linePath, shapeBox } from "./selection";
import { textLook } from "./tools";

type Size = { width: number; height: number };

function around(points: number[], reach: number): Rect {
  const xs = points.filter((_, i) => i % 2 === 0);
  const ys = points.filter((_, i) => i % 2 === 1);
  const x = Math.min(...xs);
  const y = Math.min(...ys);
  return grow({ x, y, width: Math.max(...xs) - x, height: Math.max(...ys) - y }, reach);
}

function union(a: Rect, b: Rect): Rect {
  const x = Math.min(a.x, b.x);
  const y = Math.min(a.y, b.y);
  return { x, y, width: Math.max(a.x + a.width, b.x + b.width) - x, height: Math.max(a.y + a.height, b.y + b.height) - y };
}

const numbersIn = (path: string) => (path.match(/-?\d+(?:\.\d+)?(?:e-?\d+)?/g) ?? []).map(Number);

function partBox(shape: LineShape, { path, strokeWidth = 0 }: ArrowPart): Rect {
  if (path.includes("Q")) return around(linePath(shape), strokeWidth / 2);
  const numbers = numbersIn(path);
  if (!path.includes("a")) return around(numbers, strokeWidth / 2);
  const [left, y, radius] = numbers;
  return around([left + radius, y], radius);
}

function arrowBox(shape: LineShape): Rect {
  const boxes = arrowGeometry(shape).parts.map((part) => partBox(shape, part));
  return boxes.length > 0 ? boxes.reduce(union) : around(shape.points, 0);
}

export function drawnBox(shape: Shape, rotation: Rotation = 0): Rect {
  const box = shapeBox(shape, rotation);
  switch (shape.type) {
    case "arrow":
      return arrowBox(shape);
    case "line":
      return around(linePath(shape), shape.strokeWidth / 2);
    case "freehand":
    case "highlighter":
    case "rect":
    case "ellipse":
      return grow(box, shape.strokeWidth / 2);
    case "magnify": {
      const lens = grow(box, shape.strokeWidth / 2);
      return shape.line ? union(lens, around(shape.spot, shape.strokeWidth / 2)) : lens;
    }
    case "text":
      switch (textLook(shape)) {
        case "pill":
          return grow(box, labelPadding(shape.fontSize));
        case "outline":
          return grow(box, Math.max(1, shape.fontSize * 0.06));
        case "shadow":
          return grow(box, shape.fontSize * 0.38);
        default:
          return box;
      }
    case "callout":
      return grow(box, shape.background ? 0 : calloutOutline(shape.fontSize) / 2);
    case "step":
      return grow(box, 1);
    default:
      return box;
  }
}

const holds = (area: Rect, box: Rect) =>
  box.x >= area.x && box.y >= area.y && box.x + box.width <= area.x + area.width && box.y + box.height <= area.y + area.height;

export function reachesOut(shape: Shape, area: Rect, rotation: Rotation = 0): boolean {
  if (shape.type === "arrow" && holds(area, grow(shapeBox(shape), shape.strokeWidth * 5 + 10))) return false;
  return !holds(area, drawnBox(shape, rotation));
}

export function isOutside(box: Rect, area: Rect): boolean {
  return box.x >= area.x + area.width || box.y >= area.y + area.height || box.x + box.width <= area.x || box.y + box.height <= area.y;
}

export function docCanvas(size: Size, doc: Pick<Annotations, "shapes" | "fitCanvas" | "rotation">): Rect {
  const canvas = canvasBounds(size, doc.shapes);
  if (!doc.fitCanvas) return canvas;
  const all = doc.shapes
    .filter((shape) => shape.type !== "blur" && shape.type !== "spotlight")
    .reduce((box, shape) => union(box, drawnBox(shape, doc.rotation)), canvas);
  const x = Math.floor(all.x);
  const y = Math.floor(all.y);
  return { x, y, width: Math.ceil(all.x + all.width) - x, height: Math.ceil(all.y + all.height) - y };
}

export function withFitCanvas(doc: Annotations, on: boolean): Annotations {
  const next = { ...doc };
  if (on) next.fitCanvas = true;
  else delete next.fitCanvas;
  return next;
}
