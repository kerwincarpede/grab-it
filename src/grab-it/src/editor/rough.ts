import type { CaptureImage } from "./cut";
import type { Rect } from "./model";

const KEPT_FROM = 3;
const LEVELS = 8;

const kept = new WeakMap<CaptureImage, HTMLCanvasElement[]>();
let cells: HTMLCanvasElement | null = null;

function halved(source: CanvasImageSource, width: number, height: number): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.ceil(width / 2));
  canvas.height = Math.max(1, Math.ceil(height / 2));
  canvas.getContext("2d")?.drawImage(source, 0, 0, width / 2, height / 2);
  return canvas;
}

function shrunk(image: CaptureImage): HTMLCanvasElement[] {
  const known = kept.get(image);
  if (known) return known;
  const levels: HTMLCanvasElement[] = [];
  let source: CanvasImageSource = image;
  for (let level = 1; level <= LEVELS; level++) {
    const half = halved(source, image.width / 2 ** (level - 1), image.height / 2 ** (level - 1));
    if (level >= KEPT_FROM) levels.push(half);
    source = half;
  }
  kept.set(image, levels);
  return levels;
}

export function averaged(image: CaptureImage, cell: number): { source: CanvasImageSource; shrink: number } {
  const level = Math.min(LEVELS, Math.floor(Math.log2(cell)));
  if (level < KEPT_FROM) return { source: image, shrink: 1 };
  return { source: shrunk(image)[level - KEPT_FROM], shrink: 2 ** level };
}

export function roughCells(image: CaptureImage, box: Rect, cell: number): HTMLCanvasElement {
  const { source, shrink } = averaged(image, cell);
  cells ??= document.createElement("canvas");
  cells.width = Math.max(1, Math.round(box.width / cell));
  cells.height = Math.max(1, Math.round(box.height / cell));
  cells.getContext("2d")?.drawImage(source, box.x / shrink, box.y / shrink, box.width / shrink, box.height / shrink, 0, 0, cells.width, cells.height);
  return cells;
}
