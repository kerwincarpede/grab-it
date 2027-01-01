import type Konva from "konva";
import { describe, expect, it } from "vitest";
import { pixelateFilter, smoothFilter } from "./blurFilters";

type Pixel = [number, number, number, number];

const WIDTH = 240;
const HEIGHT = 30;
const WHITE: Pixel = [255, 255, 255, 255];
const BLACK: Pixel = [0, 0, 0, 255];
const CLEAR: Pixel = [0, 0, 0, 0];
const SEGMENTS = ["1110111", "0010010", "1011101", "1011011", "0111010", "1101011", "1101111", "1010010", "1111111", "1111011"];
const BARS = [[1, 0, 7, 2], [0, 1, 2, 8], [7, 1, 2, 8], [1, 8, 7, 2], [0, 9, 2, 8], [7, 9, 2, 8], [1, 16, 7, 2]];

const nodeAt = (strength: number, x = 0, y = 0) =>
  ({ blurRadius: () => strength, pixelSize: () => strength, crop: () => ({ x, y, width: WIDTH, height: HEIGHT }) }) as unknown as Konva.Node;

function written(digits: string, ink: Pixel, page: Pixel): ImageData {
  const data = new Uint8ClampedArray(WIDTH * HEIGHT * 4);
  for (let i = 0; i < data.length; i += 4) data.set(page, i);
  [...digits].forEach((digit, place) => {
    BARS.forEach(([left, top, width, height], bar) => {
      if (SEGMENTS[Number(digit)][bar] === "0") return;
      for (let y = top; y < top + height; y += 1) {
        for (let x = left; x < left + width; x += 1) data.set(ink, ((y + 6) * WIDTH + x + 8 + place * 14) * 4);
      }
    });
  });
  return { width: WIDTH, height: HEIGHT, data } as unknown as ImageData;
}

describe.each([
  ["Smooth", smoothFilter],
  ["Pixelate", pixelateFilter],
])("%s", (_, filter) => {
  const covered = (image: ImageData, strength = 12, x = 0, y = 0) => {
    filter.call(nodeAt(strength, x, y), image);
    return Array.from(image.data);
  };

  it.each<[string, Pixel, Pixel]>([
    ["black on white", BLACK, WHITE],
    ["white on black", WHITE, BLACK],
    ["black on a clear background", BLACK, CLEAR],
    ["white on a clear background", WHITE, CLEAR],
    ["black on a half-clear background", BLACK, [255, 255, 255, 128]],
  ])("gives the same picture whatever the text says, %s, at any strength", (_name, ink, page) => {
    for (const strength of [1, 8, 12, 16, 23, 47, 192]) {
      const one = covered(written("4539148803436467", ink, page), strength);
      const other = covered(written("1111111111111111", ink, page), strength);
      expect(other.every((value, i) => value === one[i])).toBe(true);
      expect(one.every((value, i) => i % 4 !== 3 || value === 255)).toBe(true);
    }
  });

  it("keeps the tone of what it covers, and varies so that it still looks like its style", () => {
    const image = written("4539148803436467", [20, 20, 20, 255], [240, 200, 40, 255]);
    const after = covered(image);
    const reds = after.filter((_value, i) => i % 4 === 0);
    const blues = after.filter((_value, i) => i % 4 === 2);
    expect(Math.max(...reds)).toBeGreaterThan(Math.max(...blues) + 100);
    expect(new Set(reds).size).toBeGreaterThan(20);
  });

  it("looks different in another place, and the same each time in one", () => {
    const at = (x: number, y: number) => covered(written("12", BLACK, WHITE), 12, x, y).join();
    expect(at(30, 40)).toBe(at(30, 40));
    expect(at(30, 64)).not.toBe(at(30, 40));
  });

  it("leaves an area with nothing in it clear", () => {
    expect(covered(written("", BLACK, CLEAR)).every((value) => value === 0)).toBe(true);
  });
});

it("draws Pixelate in flat blocks of its strength", () => {
  const image = written("4539", BLACK, WHITE);
  pixelateFilter.call(nodeAt(12), image);
  const red = (x: number, y: number) => image.data[(y * WIDTH + x) * 4];
  expect([red(0, 0), red(11, 0), red(0, 11), red(11, 11)]).toEqual(Array(4).fill(red(5, 5)));
  expect(new Set([red(0, 0), red(12, 0), red(24, 0), red(36, 0)]).size).toBeGreaterThan(1);
});

it("draws Smooth without hard edges", () => {
  const image = written("4539148803436467", BLACK, WHITE);
  smoothFilter.call(nodeAt(12), image);
  const steps = Array.from({ length: WIDTH - 1 }, (_value, x) => Math.abs(image.data[x * 4] - image.data[(x + 1) * 4]));
  expect(Math.max(...steps)).toBeLessThan(20);
});
