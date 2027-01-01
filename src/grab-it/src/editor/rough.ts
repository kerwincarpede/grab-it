import { cellSize, DEPTH, scattered, shade, toneOf } from "./blurFilters";
import type { CaptureImage } from "./cut";
import type { Rect } from "./model";

const SAMPLES = 64;
const UNKNOWN_TONE = [128, 128, 128];

let sample: HTMLCanvasElement | null = null;
let cells: HTMLCanvasElement | null = null;

function roughTone(image: CaptureImage, box: Rect): number[] {
  sample ??= document.createElement("canvas");
  sample.width = Math.min(SAMPLES, box.width);
  sample.height = Math.min(SAMPLES, box.height);
  const context = sample.getContext("2d", { willReadFrequently: true });
  if (!context) return UNKNOWN_TONE;
  context.imageSmoothingEnabled = false;
  context.drawImage(image, box.x, box.y, box.width, box.height, 0, 0, sample.width, sample.height);
  return toneOf(context.getImageData(0, 0, sample.width, sample.height)) ?? UNKNOWN_TONE;
}

export function roughCells(image: CaptureImage, box: Rect, strength: number, smooth: boolean) {
  const size = cellSize(strength);
  const source = { x: smooth ? 0.5 : 0, y: smooth ? 0.5 : 0, width: box.width / size, height: box.height / size };
  cells ??= document.createElement("canvas");
  cells.width = Math.ceil(source.width) + (smooth ? 1 : 0);
  cells.height = Math.ceil(source.height) + (smooth ? 1 : 0);
  const tone = roughTone(image, box);
  const context = cells.getContext("2d");
  if (context) {
    const drawn = context.createImageData(cells.width, cells.height);
    shade(drawn, tone, scattered(box.x, box.y), smooth ? DEPTH.clouds : DEPTH.blocks);
    context.putImageData(drawn, 0, 0);
  }
  return { cells, source, tone: `rgb(${tone.join()})` };
}
