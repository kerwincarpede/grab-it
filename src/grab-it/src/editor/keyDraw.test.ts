import { describe, expect, it } from "vitest";
import { middleOf, neighbourId, resizeShape, seenPart, shapeIn, stepCropSize } from "./keyDraw";
import type { Shape, Style } from "./model";
import type { Orientation } from "./orient";

const size = { width: 400, height: 300 };
const upright: Orientation = { rotation: 0, flipX: false, flipY: false };
const turned: Orientation = { rotation: 90, flipX: false, flipY: false };
const style: Style = { color: "#e5484d", strokeWidth: 4 };

describe("seenPart", () => {
  const area = { x: 0, y: 0, width: 400, height: 300 };

  it("is what the window shows of the picture, or all of it when that is out of sight", () => {
    expect(seenPart(area, { scale: 2, x: -200, y: 20 }, { width: 400, height: 300 })).toEqual({ x: 100, y: 0, width: 200, height: 140 });
    expect(seenPart(area, { scale: 1, x: 900, y: 0 }, { width: 800, height: 600 })).toEqual(area);
  });
});

describe("middleOf", () => {
  it("never gives less than a shape needs", () => {
    expect(middleOf({ x: 0, y: 0, width: 300, height: 90 }, 1 / 3)).toEqual({ x: 100, y: 30, width: 100, height: 30 });
    expect(middleOf({ x: 0, y: 0, width: 5, height: 5 }, 1 / 3)).toEqual({ x: 1, y: 1, width: 3, height: 3 });
  });
});

describe("shapeIn", () => {
  it("draws in the box as it shows, also on a turned picture", () => {
    const line = shapeIn("line", { x: 10, y: 20, width: 100, height: 40 }, style, size, turned);
    expect(line).toMatchObject({ type: "line", points: [40, 290, 40, 190] });
    expect(shapeIn("freehand", { x: 10, y: 20, width: 100, height: 40 }, style, size, upright)).toBeNull();
  });
});

describe("resizeShape", () => {
  const box = (over: object): Shape => ({ id: "r", type: "rect", color: "#000000", strokeWidth: 2, x: 50, y: 60, width: 100, height: 40, ...over }) as Shape;

  it("moves the right and bottom sides as they show", () => {
    expect(resizeShape(box({}), { x: 10, y: 0 }, size, upright)).toMatchObject({ x: 50, y: 60, width: 110, height: 40 });
    expect(resizeShape(box({}), { x: 10, y: 0 }, size, turned)).toMatchObject({ x: 50, y: 50, width: 100, height: 50 });
  });

  it("stops at the smallest size, without a change", () => {
    const smallest = box({ width: 3 });
    expect(resizeShape(smallest, { x: -1, y: 0 }, size, upright)).toBe(smallest);
  });

  it("keeps the shape of a lens and an image, and moves the end of a line", () => {
    const lens = box({ type: "magnify", width: 40, height: 40, spot: [70, 80], zoom: 2 });
    expect(resizeShape(lens, { x: 0, y: 10 }, size, upright)).toMatchObject({ x: 50, y: 60, width: 50, height: 50, spot: [70, 80] });
    expect(resizeShape(box({ type: "image", src: "a.png" }), { x: 50, y: 0 }, size, upright)).toMatchObject({ width: 150, height: 60 });
    const arrow: Shape = { id: "a", type: "arrow", color: "#000000", strokeWidth: 2, points: [0, 0, 10, 10] };
    expect(resizeShape(arrow, { x: 1, y: 0 }, size, turned)).toMatchObject({ points: [0, 0, 10, 9] });
  });

  it("leaves shapes with a size of their own alone", () => {
    const step: Shape = { id: "s", type: "step", color: "#000000", x: 1, y: 1, radius: 16 };
    expect(resizeShape(step, { x: 1, y: 0 }, size, upright)).toBe(step);
  });
});

describe("stepCropSize", () => {
  const crop = { x: 100, y: 100, width: 160, height: 90 };

  it("stays on the canvas and above the smallest size", () => {
    expect(stepCropSize(crop, { x: 900, y: 0 }, size, null)).toEqual({ ...crop, width: 300 });
    expect(stepCropSize(crop, { x: 0, y: -900 }, size, null)).toEqual({ ...crop, height: 3 });
  });

  it("shrinks and grows by single pixels with a ratio, and stops at the edge", () => {
    expect(stepCropSize(crop, { x: -1, y: 0 }, size, 16 / 9)).toEqual({ ...crop, width: 159, height: 89 });
    expect(stepCropSize(crop, { x: 0, y: 1 }, size, 16 / 9)).toEqual({ ...crop, width: 162, height: 91 });
    expect(stepCropSize(crop, { x: 300, y: 0 }, size, 16 / 9)).toBe(crop);
  });
});

describe("neighbourId", () => {
  it("goes round, and starts at either end", () => {
    expect(neighbourId([], null, 1)).toBeNull();
    expect(neighbourId(["a", "b"], null, 1)).toBe("a");
    expect(neighbourId(["a", "b"], null, -1)).toBe("b");
    expect(neighbourId(["a", "b"], "b", 1)).toBe("a");
  });
});
