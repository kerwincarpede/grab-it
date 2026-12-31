import { describe, expect, it } from "vitest";
import { COVER_SHARE, coverChanged, coverStrength, imageTextHeight, MAX_COVER, tallestText } from "./cover";
import type { Annotations, BlurShape, Rect } from "./model";

function picture(width: number, height: number, ink: (x: number, y: number) => boolean) {
  const data = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const at = (y * width + x) * 4;
      data.fill(ink(x, y) ? 20 : 250, at, at + 3);
      data[at + 3] = 255;
    }
  }
  return { data, width, height };
}

const letters = (top: number, height: number) => (x: number, y: number) => y >= top && y < top + height && x > 10 && x < 180 && x % 10 < 3;

describe("how strong a blur has to be", () => {
  it("covers a good share of the text's height, never less than asked", () => {
    expect(coverStrength(16, 12)).toBe(12);
    expect(coverStrength(60, 12)).toBe(Math.ceil(60 * COVER_SHARE.blocks));
    expect(coverStrength(900, 12)).toBe(MAX_COVER.blocks);
    expect(coverStrength(0, 23.6)).toBe(24);
    expect(coverStrength(60, 12, "solid")).toBe(coverStrength(60, 12));
  });

  it("smooths far more than it pixelates, since soft letters stay readable", () => {
    expect(coverStrength(60, 12, "blur")).toBe(96);
    expect(coverStrength(900, 12, "blur")).toBe(MAX_COVER.smooth);
  });

  it("finds the tallest line of text", () => {
    expect(tallestText(picture(200, 100, letters(30, 40)))).toBe(40);
    const two = (x: number, y: number) => letters(10, 12)(x, y) || letters(50, 30)(x, y);
    expect(tallestText(picture(200, 100, two))).toBe(30);
  });

  it("finds nothing on a plain picture", () => {
    expect(tallestText(picture(50, 20, () => false))).toBe(0);
    expect(tallestText({ data: new Uint8ClampedArray(), width: 0, height: 0 })).toBe(0);
  });

  it("assumes text as tall as the box when it fills it", () => {
    expect(tallestText(picture(200, 40, letters(0, 40)))).toBe(40);
  });

  it("asks for nothing when the picture cannot be read or the box is off it", () => {
    const image = { width: 100, height: 100 } as HTMLImageElement;
    expect(imageTextHeight(image, { x: 200, y: 0, width: 10, height: 10 })).toBe(0);
    expect(imageTextHeight(image, { x: 0, y: 0, width: 10, height: 10 })).toBe(0);
  });
});

describe("a blur that is moved, resized or changed", () => {
  const blur = (fields: Partial<BlurShape> = {}): BlurShape => ({ id: "a", type: "blur", x: 0, y: 0, width: 100, height: 20, pixelSize: 12, ...fields });
  const doc = (shape: BlurShape): Annotations => ({ version: 1, shapes: [shape], crop: null });
  const textHeight = (rect: Rect) => (rect.y + rect.height > 50 ? 60 : 16);

  it("gets stronger over larger text", () => {
    const after = doc(blur({ height: 90 }));
    expect(coverChanged(doc(blur()), after, textHeight, 12).shapes[0]).toMatchObject({ height: 90, pixelSize: Math.ceil(60 * COVER_SHARE.blocks) });
  });

  it("keeps the strength it has when that is enough or was chosen for the same text", () => {
    for (const [before, after] of [
      [blur(), blur({ x: 5 })],
      [blur({ pixelSize: 64 }), blur({ height: 90, pixelSize: 64 })],
      [blur({ y: 60 }), blur({ y: 70 })],
    ]) {
      const next = doc(after);
      expect(coverChanged(doc(before), next, textHeight, 12)).toBe(next);
    }
  });

  it("takes the strength its new style needs, or the one picked for new blurs", () => {
    const pixelated = blur({ y: 60, pixelSize: 33 });
    const smooth = blur({ y: 60, pixelSize: 33, mode: "blur" });
    expect(coverChanged(doc(pixelated), doc(smooth), textHeight, 12).shapes[0]).toMatchObject({ pixelSize: 96 });
    expect(coverChanged(doc({ ...smooth, pixelSize: 96 }), doc({ ...pixelated, pixelSize: 96 }), textHeight, 12).shapes[0]).toMatchObject({ pixelSize: 33 });
    expect(coverChanged(doc(pixelated), doc(smooth), textHeight, 128).shapes[0]).toMatchObject({ pixelSize: 128 });
  });
});
