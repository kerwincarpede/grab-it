import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CaptureImage } from "./cut";
import { coveredBox, roughCells } from "./rough";

type Pixel = [number, number, number, number];

const WHITE: Pixel = [255, 255, 255, 255];
const CLEAR: Pixel = [0, 0, 0, 0];
const SEGMENTS = ["1110111", "0010010", "1011101", "1011011", "0111010", "1101011", "1101111", "1010010", "1111111", "1111011"];
const BARS = [[1, 0, 7, 2], [0, 1, 2, 8], [7, 1, 2, 8], [1, 8, 7, 2], [0, 9, 2, 8], [7, 9, 2, 8], [1, 16, 7, 2]];

const pixels = new WeakMap<object, { width: number; height: number; data: Uint8ClampedArray }>();

function pixelsOf(canvas: HTMLCanvasElement) {
  const known = pixels.get(canvas);
  if (known && known.width === canvas.width && known.height === canvas.height) return known;
  const made = { width: canvas.width, height: canvas.height, data: new Uint8ClampedArray(canvas.width * canvas.height * 4) };
  pixels.set(canvas, made);
  return made;
}

function contextOf(canvas: HTMLCanvasElement) {
  return {
    imageSmoothingEnabled: true,
    drawImage(source: HTMLCanvasElement, ...at: number[]) {
      const [sx, sy, sw, sh, dx, dy, dw, dh] = at.length === 8 ? at : [0, 0, source.width, source.height, ...at];
      const from = pixelsOf(source);
      const to = pixelsOf(canvas);
      for (let y = 0; y < Math.round(dh); y += 1) {
        for (let x = 0; x < Math.round(dw); x += 1) {
          const sum = [0, 0, 0, 0];
          let count = 0;
          const left = sx + (x * sw) / dw;
          const top = sy + (y * sh) / dh;
          const across = this.imageSmoothingEnabled ? Math.max(1, Math.round(sw / dw)) : 1;
          const down = this.imageSmoothingEnabled ? Math.max(1, Math.round(sh / dh)) : 1;
          for (let v = Math.floor(top); v < Math.min(from.height, Math.floor(top) + down); v += 1) {
            for (let u = Math.floor(left); u < Math.min(from.width, Math.floor(left) + across); u += 1) {
              for (let channel = 0; channel < 4; channel += 1) sum[channel] += from.data[(v * from.width + u) * 4 + channel];
              count += 1;
            }
          }
          if (count > 0) to.data.set(sum.map((value) => value / count), ((y + dy) * to.width + x + dx) * 4);
        }
      }
    },
    clearRect: () => pixelsOf(canvas).data.fill(0),
    createImageData: (width: number, height: number) => ({ width, height, data: new Uint8ClampedArray(width * height * 4) }),
    getImageData: () => ({ ...pixelsOf(canvas), data: pixelsOf(canvas).data.slice() }),
    putImageData: (image: ImageData) => pixelsOf(canvas).data.set(image.data),
  };
}

function written(digits: string, ink: Pixel, page: Pixel): CaptureImage {
  const canvas = Object.assign(document.createElement("canvas"), { width: 240, height: 48 });
  const { data } = pixelsOf(canvas);
  for (let i = 0; i < data.length; i += 4) data.set(page, i);
  [...digits].forEach((digit, place) => {
    BARS.forEach(([left, top, width, height], bar) => {
      if (SEGMENTS[Number(digit)][bar] === "0") return;
      for (let y = top; y < top + height; y += 1) {
        for (let x = left; x < left + width; x += 1) data.set(ink, ((y + 14) * 240 + x + 8 + place * 14) * 4);
      }
    });
  });
  return canvas;
}

describe("the stand-in for a blur", () => {
  const box = { x: 4, y: 8, width: 232, height: 30 };

  beforeEach(() => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (this: HTMLCanvasElement) {
      return contextOf(this) as unknown as null;
    });
  });
  afterEach(() => vi.restoreAllMocks());

  it.each<[string, Pixel, Pixel]>([
    ["black on white", [0, 0, 0, 255], WHITE],
    ["white on black", WHITE, [0, 0, 0, 255]],
    ["black on a clear background", [0, 0, 0, 255], CLEAR],
  ])("shows nothing of the text under it, %s, in either style at any strength", (_name, ink, page) => {
    for (const smooth of [false, true]) {
      for (const strength of [1, 8, 12, 23, 192]) {
        const drawn = (digits: string) => Array.from(pixelsOf(roughCells(written(digits, ink, page), box, strength, smooth).cells).data);
        const one = drawn("4539148803436467");
        expect(drawn("1111111111111111").every((value, i) => value === one[i])).toBe(true);
        expect(one.every((value, i) => i % 4 !== 3 || value === 255)).toBe(true);
      }
    }
  });

  it("covers the whole box in the blocks of the finished blur, even where it finds nothing", () => {
    const { cells, source } = roughCells(written("", CLEAR, CLEAR), box, 12, false);
    expect([cells.width, cells.height]).toEqual([20, 3]);
    expect([source.width * 12, source.height * 12]).toEqual([box.width, box.height]);
    expect(pixelsOf(cells).data.every((value, i) => i % 4 !== 3 || value === 255)).toBe(true);
  });

  it("covers what a blur reaches when it is moved or resized from past the edge", () => {
    const image = { width: 240, height: 48 } as CaptureImage;
    const size = { width: 100, height: 40 };
    const still = { scaleX: 1, scaleY: 1 };
    expect(coveredBox(size, { x: -60, y: 0, ...still }, image)).toEqual({ box: { x: 0, y: 0, width: 40, height: 40 }, x: 60, y: 0, width: 40, height: 40 });
    expect(coveredBox(size, { x: 20, y: 4, ...still }, image)).toEqual({ box: { x: 20, y: 4, width: 100, height: 40 }, x: 0, y: 0, width: 100, height: 40 });
    expect(coveredBox(size, { x: 20, y: 4, scaleX: 2, scaleY: 0.5 }, image)).toEqual({ box: { x: 20, y: 4, width: 200, height: 20 }, x: 0, y: 0, width: 100, height: 40 });
    expect(coveredBox(size, { x: 120, y: 4, scaleX: -1, scaleY: 1 }, image)).toMatchObject({ box: { x: 20, y: 4, width: 100, height: 40 }, x: 100, width: -100 });
    expect(coveredBox(size, { x: 300, y: 4, ...still }, image)).toBeNull();
  });
});
