import type Konva from "konva";
import { describe, expect, it } from "vitest";
import { pixelateFilter, smoothFilter } from "./blurFilters";

const node = { blurRadius: () => 12, pixelSize: () => 12 } as unknown as Konva.Node;

function halfClear(width: number, height: number): ImageData {
  const data = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) data.set(x < width / 2 ? [x % 2 ? 0 : 255, 0, 0, 255] : [0, 0, 0, 0], (y * width + x) * 4);
  }
  return { width, height, data } as unknown as ImageData;
}

describe.each([
  ["Smooth", smoothFilter],
  ["Pixelate", pixelateFilter],
])("%s", (_, filter) => {
  it("stays solid over solid pixels next to clear ones, so nothing sharp shows through", () => {
    const image = halfClear(40, 20);
    const before = Array.from(image.data);
    filter.call(node, image);
    expect(Array.from(image.data).filter((_value, i) => i % 4 === 3)).toEqual(before.filter((_value, i) => i % 4 === 3));
    const row = Array.from({ length: 19 }, (_value, x) => Math.abs(image.data[x * 4] - image.data[(x + 1) * 4]));
    expect(Math.max(...row)).toBeLessThan(60);
  });
});
