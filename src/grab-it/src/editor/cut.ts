import { elbowRoute, isElbow } from "./arrowStyles";
import type { Annotations, CalloutShape, Cut, CutEdge, PointerEdit, Rect, Rotation, Shape, TextShape } from "./model";
import { calloutBubble } from "./callout";
import { textSize, type Orientation } from "./orient";
import { stampBox } from "./stamps";
import { cropToCapture, MIN_SIZE, normalizeRect } from "./tools";

export const CUT_DEPTH = 12;
export const CUT_GAP = 8;
const TORN_STEP = 4;

type Size = { width: number; height: number };

export type CaptureImage = HTMLImageElement | HTMLCanvasElement;

export function hasCutGaps(cuts: Cut[] | undefined): boolean {
  return (cuts ?? []).some((cut) => cutGap(cut.edge) > 0);
}

export function cutGap(edge: CutEdge): number {
  return edge === "straight" ? 0 : CUT_GAP;
}

export function cutShift(cut: Cut): number {
  return cut.end - cut.start - cutGap(cut.edge);
}

export function cutSize(size: Size, cut: Cut): Size {
  const shift = cutShift(cut);
  return cut.axis === "y" ? { width: size.width, height: size.height - shift } : { width: size.width - shift, height: size.height };
}

export function validCuts(size: Size, cuts: Cut[] | undefined): Cut[] {
  return (cuts ?? []).filter((cut) => {
    const length = cut.axis === "y" ? size.height : size.width;
    if (!(cut.start > 0 && cut.end < length && cut.end - cut.start >= MIN_SIZE)) return false;
    size = cutSize(size, cut);
    return true;
  });
}

export function joinedSize(size: Size, cuts: Cut[] | undefined): Size {
  return validCuts(size, cuts).reduce(cutSize, { width: size.width, height: size.height });
}

export function newCutSeed(): number {
  return Math.floor(Math.random() * 0x7fffffff);
}

export function seededRandom(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function edgeProfile(cut: Pick<Cut, "edge" | "seed">, length: number): [number, number][] {
  if (cut.edge === "straight" || length <= 0) return [];
  const points: [number, number][] = [];
  if (cut.edge === "zigzag") {
    for (let at = 0, i = 0; at < length + CUT_DEPTH; at += CUT_DEPTH, i += 1) points.push([Math.min(at, length), i % 2 === 0 ? 0 : CUT_DEPTH]);
    return points;
  }
  const random = seededRandom(cut.seed ?? 0);
  let depth = CUT_DEPTH / 2;
  for (let at = 0; at < length + TORN_STEP; at += TORN_STEP) {
    points.push([Math.min(at, length), depth]);
    depth = Math.min(CUT_DEPTH, Math.max(0, depth + (random() - 0.5) * 7));
  }
  return points;
}

export function joinCanvas(source: CanvasImageSource, size: Size, cut: Cut): HTMLCanvasElement {
  const out = cutSize(size, cut);
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(out.width));
  canvas.height = Math.max(1, Math.round(out.height));
  let ctx: CanvasRenderingContext2D | null;
  try {
    ctx = canvas.getContext("2d");
  } catch {
    return canvas;
  }
  if (!ctx) return canvas;
  const vertical = cut.axis === "y";
  const length = vertical ? size.height : size.width;
  const across = vertical ? size.width : size.height;
  const profile = edgeProfile(cut, across);
  const drawRun = (along: number, width: number, depth: number) => {
    const before = Math.max(1, cut.start - depth);
    const after = profile.length ? Math.min(length - 1, cut.end + CUT_DEPTH - depth) : cut.end;
    const to = after - cutShift(cut);
    if (vertical) {
      ctx.drawImage(source, along, 0, width, before, along, 0, width, before);
      ctx.drawImage(source, along, after, width, length - after, along, to, width, length - after);
    } else {
      ctx.drawImage(source, 0, along, before, width, 0, along, before, width);
      ctx.drawImage(source, after, along, length - after, width, to, along, length - after, width);
    }
  };
  let run = 0;
  let depth = 0;
  let segment = 1;
  for (let along = 0; profile.length && along < across; along++) {
    while (profile[segment][0] <= along) segment++;
    const [x, y] = profile[segment - 1];
    const [nextX, nextY] = profile[segment];
    const next = Math.round(y + (nextY - y) * (along - x) / (nextX - x));
    if (next !== depth) {
      if (along > run) drawRun(run, along - run, depth);
      run = along;
      depth = next;
    }
  }
  drawRun(run, across - run, depth);
  return canvas;
}

export function joinedImage<T extends CanvasImageSource & Size>(image: T, cuts: Cut[] | undefined): T | HTMLCanvasElement {
  let current: T | HTMLCanvasElement = image;
  let size: Size = { width: image.width, height: image.height };
  for (const cut of validCuts(size, cuts)) {
    current = joinCanvas(current, size, cut);
    size = cutSize(size, cut);
  }
  return current;
}

export function shiftValue(value: number, cut: Cut): number {
  if (value <= cut.start) return value;
  if (value >= cut.end) return value - cutShift(cut);
  return cut.start;
}

export function restoreValue(value: number, cut: Cut): number {
  return value > cut.start && value >= cut.start + cutGap(cut.edge) ? value + cutShift(cut) : value;
}

export function cutPointer(pointer: PointerEdit, cut: Cut): PointerEdit {
  const value = cut.axis === "x" ? pointer.x : pointer.y;
  const moved = shiftValue(value, cut);
  const taken = value > cut.start && value < cut.end;
  return { ...pointer, ...(cut.axis === "x" ? { x: moved } : { y: moved }), ...(taken ? { shown: false } : {}) };
}

export function pointerThroughCuts(pointer: PointerEdit, cuts: Cut[] | undefined): PointerEdit {
  return (cuts ?? []).reduce(cutPointer, pointer);
}

const isQuarterTurned = (rotation: Rotation) => rotation === 90 || rotation === 270;

function labelStart(shape: TextShape | CalloutShape, axis: "x" | "y", rotation: Rotation): number {
  if (!isQuarterTurned(rotation)) return shape[axis];
  const { width, height } = textSize(shape.text, shape.fontSize, shape.lineHeight);
  return axis === "x" ? shape.x + (width - height) / 2 : shape.y + (height - width) / 2;
}

function mapLabel(shape: TextShape | CalloutShape, axis: "x" | "y", map: (value: number) => number, rotation: Rotation): number {
  const start = labelStart(shape, axis, rotation);
  return start === shape[axis] ? map(start) : shape[axis] + map(start) - start;
}

export function extent(shape: Shape, axis: "x" | "y", rotation: Rotation): [number, number] {
  const i = axis === "x" ? 0 : 1;
  switch (shape.type) {
    case "arrow":
    case "line":
    case "freehand":
    case "highlighter": {
      const values = shape.points.filter((_, k) => k % 2 === i);
      if (shape.type === "arrow" || shape.type === "line") {
        if (isElbow(shape)) {
          const route = elbowRoute(shape);
          if (route.axis === axis) values.push(route.at);
        } else if (shape.control) {
          values.push(shape.control[i]);
        }
      }
      return [Math.min(...values), Math.max(...values)];
    }
    case "text": {
      const box = textSize(shape.text, shape.fontSize, shape.lineHeight);
      const start = labelStart(shape, axis, rotation);
      return [start, start + ((axis === "x") !== isQuarterTurned(rotation) ? box.width : box.height)];
    }
    case "callout": {
      const bubble = calloutBubble(shape, rotation);
      const [low, high] = axis === "x" ? [shape.x + bubble.x, shape.x + bubble.x + bubble.width] : [shape.y + bubble.y, shape.y + bubble.y + bubble.height];
      return [Math.min(low, shape.tail[axis]), Math.max(high, shape.tail[axis])];
    }
    case "step":
      return axis === "x" ? [shape.x - shape.radius, shape.x + shape.radius] : [shape.y - shape.radius, shape.y + shape.radius];
    case "stamp": {
      const box = stampBox(shape);
      const turn = (((shape.rotation ?? 0) - rotation) * Math.PI) / 180;
      const cos = Math.abs(Math.cos(turn));
      const sin = Math.abs(Math.sin(turn));
      const half = (axis === "x" ? box.width * cos + box.height * sin : box.width * sin + box.height * cos) / 2;
      const centre = axis === "x" ? shape.x : shape.y;
      return [centre - half, centre + half];
    }
    default: {
      const rect = normalizeRect(shape);
      return axis === "x" ? [rect.x, rect.x + rect.width] : [rect.y, rect.y + rect.height];
    }
  }
}

function mapShape(shape: Shape, axis: "x" | "y", map: (value: number) => number, rotation: Rotation): Shape {
  const i = axis === "x" ? 0 : 1;
  const pair = (values: [number, number]): [number, number] => (i === 0 ? [map(values[0]), values[1]] : [values[0], map(values[1])]);
  switch (shape.type) {
    case "arrow":
    case "line": {
      const points = shape.points.map((value, k) => (k % 2 === i ? map(value) : value));
      const moved = { ...shape, points };
      if (shape.control) moved.control = pair(shape.control);
      if (isElbow(shape)) {
        const route = elbowRoute(shape);
        moved.elbow = route.axis === axis ? { ...route, at: map(route.at) } : route;
      }
      return moved;
    }
    case "freehand":
    case "highlighter":
      return { ...shape, points: shape.points.map((value, k) => (k % 2 === i ? map(value) : value)) };
    case "text":
      return { ...shape, [axis]: mapLabel(shape, axis, map, rotation) };
    case "step":
    case "stamp":
      return axis === "x" ? { ...shape, x: map(shape.x) } : { ...shape, y: map(shape.y) };
    case "callout":
      return { ...shape, [axis]: mapLabel(shape, axis, map, rotation), tail: { ...shape.tail, [axis]: map(shape.tail[axis]) } };
    case "image":
      return axis === "x" ? { ...shape, x: map(shape.x) } : { ...shape, y: map(shape.y) };
    case "magnify": {
      const half = shape.width / 2;
      const centre = map((axis === "x" ? shape.x : shape.y) + half) - half;
      return { ...shape, ...(axis === "x" ? { x: centre } : { y: centre }), spot: pair(shape.spot) };
    }
    default: {
      const rect = normalizeRect(shape);
      if (axis === "x") {
        const x = map(rect.x);
        return { ...shape, ...rect, x, width: map(rect.x + rect.width) - x };
      }
      const y = map(rect.y);
      return { ...shape, ...rect, y, height: map(rect.y + rect.height) - y };
    }
  }
}

function mapRect(rect: Rect, axis: "x" | "y", map: (value: number) => number): Rect | null {
  if (axis === "x") {
    const x = map(rect.x);
    const width = map(rect.x + rect.width) - x;
    return width <= 0 ? null : { ...rect, x, width };
  }
  const y = map(rect.y);
  const height = map(rect.y + rect.height) - y;
  return height <= 0 ? null : { ...rect, y, height };
}

export function takesWholeCrop(cut: Cut, crop: Rect | null | undefined): boolean {
  return !!crop && mapRect(crop, cut.axis, (value) => shiftValue(value, cut)) === null;
}

export function cutAnnotations(doc: Annotations, cut: Cut): Annotations {
  const map = (value: number) => shiftValue(value, cut);
  const rotation = doc.rotation ?? 0;
  const shapes = doc.shapes
    .filter((shape) => {
      if (shape.type === "image") return true;
      const [low, high] = extent(shape, cut.axis, rotation);
      return !(low >= cut.start && high <= cut.end);
    })
    .map((shape) => mapShape(shape, cut.axis, map, rotation));
  return {
    ...doc,
    shapes,
    cuts: [...(doc.cuts ?? []), cut],
    crop: doc.crop ? mapRect(doc.crop, cut.axis, map) : (doc.crop ?? null),
    ...(doc.pointer ? { pointer: cutPointer(doc.pointer, cut) } : {}),
  };
}

export function restoreStrips(doc: Annotations): Annotations {
  const cuts = doc.cuts ?? [];
  if (cuts.length === 0) return doc;
  let shapes = doc.shapes;
  let crop = doc.crop ?? null;
  let pointer = doc.pointer;
  for (const cut of [...cuts].reverse()) {
    const map = (value: number) => restoreValue(value, cut);
    shapes = shapes.map((shape) => mapShape(shape, cut.axis, map, doc.rotation ?? 0));
    if (crop) crop = mapRect(crop, cut.axis, map);
    if (pointer) pointer = cut.axis === "x" ? { ...pointer, x: map(pointer.x) } : { ...pointer, y: map(pointer.y) };
  }
  const next: Annotations = { ...doc, shapes, crop, ...(pointer ? { pointer } : {}) };
  delete next.cuts;
  return next;
}

export type StripDirection = "horizontal" | "vertical";

export function stripBox(from: number, to: number, direction: StripDirection, shown: Size): Rect {
  const limit = direction === "horizontal" ? shown.height : shown.width;
  const low = Math.min(limit, Math.max(0, Math.round(Math.min(from, to))));
  const high = Math.min(limit, Math.max(low, Math.round(Math.max(from, to))));
  return direction === "horizontal"
    ? { x: 0, y: low, width: shown.width, height: high - low }
    : { x: low, y: 0, width: high - low, height: shown.height };
}

export function cutFromStrip(shown: Rect, size: Size, o: Orientation, edge: CutEdge, seed?: number): Cut | null {
  const rect = cropToCapture(shown, size, o);
  const axis = rect.width >= size.width && rect.height < size.height ? "y" : "x";
  const start = axis === "y" ? rect.y : rect.x;
  const end = axis === "y" ? rect.y + rect.height : rect.x + rect.width;
  const length = axis === "y" ? size.height : size.width;
  if (end - start < MIN_SIZE || start <= 0 || end >= length) return null;
  return { axis, start, end, edge, ...(edge === "torn" ? { seed: seed ?? newCutSeed() } : {}) };
}

export function rectsThroughCuts(rects: Rect[], cuts: Cut[] | undefined): Rect[] {
  let current = rects;
  for (const cut of cuts ?? []) {
    const map = (value: number) => shiftValue(value, cut);
    current = current.flatMap((rect) => {
      const moved = mapRect(rect, cut.axis, map);
      return moved ? [moved] : [];
    });
  }
  return current;
}

export function pointBeforeCuts(point: { x: number; y: number }, cuts: Cut[] | undefined): { x: number; y: number } {
  let { x, y } = point;
  for (const cut of [...(cuts ?? [])].reverse()) {
    if (cut.axis === "x") x = restoreValue(x, cut);
    else y = restoreValue(y, cut);
  }
  return { x, y };
}
