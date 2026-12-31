import type { Pixels } from "./edges";
import type { Annotations, BlurMode, Rect } from "./model";
import { inkIn } from "./textBand";
import { blurMode, normalizeRect, wholePixels } from "./tools";

export const COVER_SHARE = { blocks: 0.55, smooth: 1.6 };
export const MAX_COVER = { blocks: 96, smooth: 240 };
const SCAN_PIXELS = 1_500_000;
const STROKE_CHANGES = 2;
const FULL_LINE = 3;

export function coverStrength(textHeight: number, atLeast: number, mode: BlurMode = "pixelate"): number {
  const kind = mode === "blur" ? "smooth" : "blocks";
  return Math.max(Math.round(atLeast), Math.min(MAX_COVER[kind], Math.ceil(textHeight * COVER_SHARE[kind])));
}

function longestRun(rows: number[], needed: number): number {
  let longest = 0;
  let run = 0;
  for (const changes of rows) {
    run = changes >= needed ? run + 1 : 0;
    longest = Math.max(longest, run);
  }
  return longest;
}

export function tallestText(pixels: Pixels): number {
  const { width, height } = pixels;
  if (width < 1 || height < 1) return 0;
  const isInk = inkIn(pixels, { x: 0, y: 0, width, height });
  const rows: number[] = [];
  for (let y = 0; y < height; y += 1) {
    let changes = 0;
    let before = false;
    for (let x = 0; x < width; x += 1) {
      const ink = isInk(x, y);
      if (ink !== before) changes += 1;
      before = ink;
    }
    rows.push(changes + (before ? 1 : 0));
  }
  const tallest = longestRun(rows, STROKE_CHANGES);
  if (tallest < height) return tallest;
  const within = longestRun(rows, Math.min(...rows) + STROKE_CHANGES);
  return within > 0 && within * FULL_LINE < height ? within : height;
}

export function imageTextHeight(image: CanvasImageSource & { width: number; height: number }, rect: Rect): number {
  const box = wholePixels(rect, image);
  if (!box) return 0;
  const shrink = Math.min(1, Math.sqrt(SCAN_PIXELS / (box.width * box.height)));
  const width = Math.max(1, Math.round(box.width * shrink));
  const height = Math.max(1, Math.round(box.height * shrink));
  try {
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) return 0;
    context.drawImage(image, box.x, box.y, box.width, box.height, 0, 0, width, height);
    return tallestText(context.getImageData(0, 0, width, height)) * (box.height / height);
  } catch {
    return 0;
  }
}

export function coverChanged(before: Annotations, after: Annotations, textHeight: (rect: Rect) => number, picked: number): Annotations {
  const old = new Map(before.shapes.map((shape) => [shape.id, shape]));
  let changed = false;
  const shapes = after.shapes.map((shape) => {
    const was = old.get(shape.id);
    if (shape.type !== "blur" || was?.type !== "blur" || was === shape) return shape;
    const mode = blurMode(shape);
    const strength = (rect: Rect, atLeast = 0) => coverStrength(textHeight(normalizeRect(rect)), atLeast, mode);
    const switched = mode !== blurMode(was);
    const needed = strength(shape, switched ? picked : 0);
    if (needed === shape.pixelSize || (!switched && (needed < shape.pixelSize || needed <= strength(was)))) return shape;
    changed = true;
    return { ...shape, pixelSize: needed };
  });
  return changed ? { ...after, shapes } : after;
}
