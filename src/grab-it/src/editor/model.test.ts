import { describe, expect, it } from "vitest";
import { canvasBounds, cropInside, isGrown, sizeFor, toPixels, toPoints, type Shape } from "./model";

const capture = { width: 400, height: 300 };
const image = (x: number, y: number, width: number, height: number): Shape => ({ id: `${x},${y}`, type: "image", src: "a.png", x, y, width, height });

describe("canvasBounds", () => {
  it("is the capture alone without images past its edges", () => {
    const arrow: Shape = { id: "a", type: "arrow", points: [-50, -50, 900, 900], color: "#f00", strokeWidth: 4 };
    const alone = { x: 0, y: 0, width: 400, height: 300 };
    expect(canvasBounds(capture, [])).toEqual(alone);
    expect(canvasBounds(capture, [image(10, 10, 100, 100)])).toEqual(alone);
    expect(canvasBounds(capture, [arrow])).toEqual(alone);
  });

  it("grows to an image beside the capture, side by side", () => {
    expect(canvasBounds(capture, [image(400, 0, 400, 300)])).toEqual({ x: 0, y: 0, width: 800, height: 300 });
  });

  it("starts above and left of the capture for an image there, in whole pixels", () => {
    expect(canvasBounds(capture, [image(-20.5, -10.2, 60, 40), image(390, 280, 100.4, 50)])).toEqual({
      x: -21,
      y: -11,
      width: 512,
      height: 341,
    });
  });
});

describe("sizes in points", () => {
  it("are as many capture pixels as the screen had to a point", () => {
    expect([sizeFor({}, "arrow", 1), sizeFor({}, "arrow", 2), sizeFor({ text: 20 }, "text", 1.5)]).toEqual([4, 8, 30]);
    expect(toPixels(3, 1.1)).toBe(3.3);
    expect([toPoints(8, 2), toPoints(33.4, 1), toPoints(3.3, 1.1), toPoints(1, 3)]).toEqual([4, 33, 3, 1]);
  });
});

describe("cropInside", () => {
  const canvas = { x: 0, y: 0, width: 400, height: 300 };

  it("holds a crop to the canvas, and drops one over nothing", () => {
    const inside = { x: 10, y: 10, width: 50, height: 50 };
    expect(cropInside(inside, canvas)).toBe(inside);
    expect(cropInside({ x: 300, y: -20, width: 300, height: 100 }, canvas)).toEqual({ x: 300, y: 0, width: 100, height: 80 });
    expect(cropInside({ x: 450, y: 0, width: 100, height: 100 }, canvas)).toBeNull();
  });
});

describe("isGrown", () => {
  it("tells a canvas past the capture from one inside it", () => {
    expect(isGrown({ x: 0, y: 0, width: 400, height: 300 }, capture)).toBe(false);
    expect(isGrown({ x: 10, y: 10, width: 100, height: 100 }, capture)).toBe(false);
    expect(isGrown({ x: -1, y: 0, width: 401, height: 300 }, capture)).toBe(true);
    expect(isGrown({ x: 0, y: 0, width: 800, height: 300 }, capture)).toBe(true);
  });
});
