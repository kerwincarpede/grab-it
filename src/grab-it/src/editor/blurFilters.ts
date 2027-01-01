import type Konva from "konva";

type Filter = (this: Konva.Node, image: ImageData) => void;
type Level = (x: number, y: number) => number;

const TONE_STEP = 5;
const MID_TONE = 128;
export const DEPTH = { blocks: 0.4, clouds: 0.25 };

function middleOf(counts: Float64Array, total: number): number {
  let seen = 0;
  const middle = counts.findIndex((count) => (seen += count) * 2 >= total);
  return Math.round(middle / TONE_STEP) * TONE_STEP;
}

export function toneOf({ data }: ImageData): number[] | null {
  const counts = [0, 1, 2].map(() => new Float64Array(256));
  let total = 0;
  for (let i = 0; i < data.length; i += 4) {
    const alpha = data[i + 3];
    total += alpha;
    for (let channel = 0; channel < 3; channel += 1) counts[channel][data[i + channel]] += alpha;
  }
  return total > 0 ? counts.map((channel) => middleOf(channel, total)) : null;
}

export function scattered(left: number, top: number): Level {
  const seed = Math.imul(left + 1, 73856093) ^ Math.imul(top + 1, 19349663);
  return (x, y) => {
    let hash = seed ^ Math.imul(x + 1, 374761393) ^ Math.imul(y + 1, 668265263);
    hash = Math.imul(hash ^ (hash >>> 15), 2246822519);
    hash = Math.imul(hash ^ (hash >>> 13), 3266489917);
    return ((hash ^ (hash >>> 16)) >>> 0) / 2 ** 32;
  };
}

const eased = (part: number) => part * part * (3 - 2 * part);
const between = (from: number, to: number, part: number) => from + (to - from) * part;

function blocks(level: Level, size: number): Level {
  return (x, y) => level(Math.floor(x / size), Math.floor(y / size));
}

function clouds(level: Level, size: number): Level {
  return (x, y) => {
    const column = Math.floor(x / size);
    const row = Math.floor(y / size);
    const across = eased(x / size - column);
    const upper = between(level(column, row), level(column + 1, row), across);
    const lower = between(level(column, row + 1), level(column + 1, row + 1), across);
    return between(upper, lower, eased(y / size - row));
  };
}

export function shade({ data, width }: ImageData, tone: number[], level: Level, most: number): void {
  const towards = (tone[0] + tone[1] + tone[2]) / 3 < MID_TONE ? 255 : 0;
  for (let i = 0; i < data.length; i += 4) {
    const pixel = i / 4;
    const depth = level(pixel % width, Math.floor(pixel / width)) * most;
    for (let channel = 0; channel < 3; channel += 1) data[i + channel] = between(tone[channel], towards, depth);
    data[i + 3] = 255;
  }
}

export const cellSize = (strength: number) => Math.max(1, Math.round(strength));

function covering(pattern: (level: Level, size: number) => Level, most: number): Filter {
  return function (image) {
    const tone = toneOf(image);
    if (!tone) return;
    const { x, y } = (this as Konva.Image).crop();
    shade(image, tone, pattern(scattered(x, y), cellSize(this.pixelSize())), most);
  };
}

export const smoothFilter = covering(clouds, DEPTH.clouds);
export const pixelateFilter = covering(blocks, DEPTH.blocks);
