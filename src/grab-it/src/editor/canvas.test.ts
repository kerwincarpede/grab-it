import { describe, expect, it } from "vitest";
import { docCanvas, drawnBox, fitMargin, isOutside, pictureIn, reachesOut, withFitCanvas } from "./canvas";
import type { ArrowStyle } from "./arrowStyles";
import { emptyAnnotations, type LineShape, type Rect, type Shape } from "./model";

const size = { width: 96, height: 64 };
const capture = { x: 0, y: 0, ...size };
const doc = (shapes: Shape[], fitCanvas?: boolean) => ({ ...emptyAnnotations(), shapes, ...(fitCanvas ? { fitCanvas } : {}) });
const arrow = (points: number[], more: Partial<LineShape> = {}): LineShape => ({ id: "a", type: "arrow", color: "#e5484d", strokeWidth: 4, points, ...more });
const rect: Shape = { id: "r", type: "rect", color: "#e5484d", strokeWidth: 4, x: -20, y: 10, width: 60, height: 100 };
const edges = ({ x, y, width, height }: Rect) => ({ left: x, top: y, right: x + width, bottom: y + height });

describe("docCanvas", () => {
  it("leaves shapes past the edge out unless asked to fit them", () => {
    expect(docCanvas(size, doc([rect]))).toEqual(capture);
    expect(docCanvas(size, doc([]))).toEqual(capture);
    expect(docCanvas(size, doc([], true))).toEqual(capture);
  });

  it("fits what a shape draws, stroke and all, in whole pixels, with a small margin on the sides that grow", () => {
    expect(docCanvas(size, doc([rect], true))).toEqual({ x: -30, y: 0, width: 126, height: 120 });
    const step: Shape = { id: "s", type: "step", color: "#e5484d", x: 96, y: 10, radius: 20 };
    expect(docCanvas(size, doc([step], true))).toEqual({ x: 0, y: -19, width: 125, height: 83 });
  });

  it("keeps the margin in proportion to the capture", () => {
    expect([size, { width: 1600, height: 1000 }, { width: 5120, height: 2880 }].map(fitMargin)).toEqual([8, 20, 48]);
  });

  it("tells the capture and added images from the room for annotations", () => {
    const image: Shape = { id: "i", type: "image", src: "a.png", x: 90, y: 0, width: 40, height: 40 };
    const picture = (of: ReturnType<typeof doc>) => pictureIn(size, of, docCanvas(size, of));
    expect(picture(doc([rect], true))).toEqual(capture);
    expect(picture(doc([rect, image], true))).toEqual({ x: 0, y: 0, width: 130, height: 64 });
    expect(picture(doc([rect, image]))).toEqual({ x: 0, y: 0, width: 130, height: 64 });
    expect(picture({ ...doc([rect], true), crop: { x: -20, y: 10, width: 60, height: 90 } })).toEqual({ x: 0, y: 10, width: 40, height: 54 });
    expect(picture({ ...doc([rect], true), crop: { x: -20, y: 70, width: 60, height: 20 } })).toBeNull();
  });

  it("takes no room for a blur or spotlight, which draw nothing past the capture", () => {
    const blur: Shape = { id: "b", type: "blur", x: 80, y: 0, width: 200, height: 40, pixelSize: 12 };
    const spotlight: Shape = { id: "l", type: "spotlight", x: -50, y: 0, width: 80, height: 40 };
    expect(docCanvas(size, doc([blur, spotlight], true))).toEqual(capture);
  });

  it("does not grow for an arrow that stays inside, however close to the edge", () => {
    expect(docCanvas(size, doc([arrow([10, 32, 95, 32])], true))).toEqual(capture);
    expect(drawnBox(arrow([5, 5, 5, 5]))).toEqual({ x: 5, y: 5, width: 0, height: 0 });
  });

  it("is turned on and off without leaving a trace", () => {
    const plain = doc([rect]);
    expect(withFitCanvas(plain, true)).toEqual({ ...plain, fitCanvas: true });
    expect(withFitCanvas(withFitCanvas(plain, true), false)).toEqual(plain);
  });
});

describe("drawnBox", () => {
  it("follows an arrow's head and the curve of its shaft", () => {
    const straight = edges(drawnBox(arrow([0, 0, 200, 0])));
    expect(straight.right).toBe(200);
    expect(straight.bottom).toBeCloseTo(9);
    const bent = edges(drawnBox(arrow([0, 0, 200, 0], { control: [100, 100] })));
    expect(bent.bottom).toBeCloseTo(52);
  });

  it.each<ArrowStyle>(["block", "dot-tail", "double-ended", "elbow"])("covers a %s arrow", (arrowStyle) => {
    const box = edges(drawnBox(arrow([0, 0, 200, 80], { arrowStyle })));
    expect(box.left).toBeLessThanOrEqual(0);
    expect(box.top).toBeLessThan(0);
    expect(box.right).toBeGreaterThanOrEqual(200);
    expect(box.bottom).toBeGreaterThanOrEqual(80);
    expect(box.bottom).toBeLessThan(110);
  });

  it("covers a line, a lens with its spot, and each look of a text", () => {
    expect(drawnBox({ ...arrow([10, 10, 30, 10]), type: "line" })).toEqual({ x: 8, y: 8, width: 24, height: 4 });
    const lens: Shape = { id: "m", type: "magnify", color: "#e5484d", strokeWidth: 4, x: 0, y: 0, width: 40, height: 40, spot: [100, 20], zoom: 2 };
    expect(edges(drawnBox(lens)).right).toBe(42);
    expect(edges(drawnBox({ ...lens, line: true })).right).toBe(102);
    const text: Shape = { id: "t", type: "text", color: "#e5484d", x: 100, y: 100, text: "Hi", fontSize: 100 };
    const left = (shape: Shape) => 100 - drawnBox(shape).x;
    expect(left(text)).toBe(0);
    expect(left({ ...text, background: true })).toBe(35);
    expect(left({ ...text, textStyle: "outline" })).toBe(6);
    expect(left({ ...text, textStyle: "shadow" })).toBeCloseTo(38);
  });

  it("covers a callout's bubble and tip", () => {
    const callout: Shape = { id: "c", type: "callout", color: "#e5484d", x: 50, y: 50, text: "Hi", fontSize: 24, tail: { x: 10, y: 120 } };
    expect(edges(drawnBox(callout))).toMatchObject({ left: 9, bottom: 121 });
    expect(edges(drawnBox({ ...callout, background: true }))).toMatchObject({ left: 10, bottom: 120 });
  });
});

describe("what lies past the edge", () => {
  it("tells a shape that reaches out from one wholly outside", () => {
    expect(reachesOut(rect, capture)).toBe(true);
    expect(isOutside(drawnBox(rect), capture)).toBe(false);
    expect(reachesOut(arrow([40, 30, 60, 34]), { x: 0, y: 0, width: 400, height: 300 })).toBe(false);
    expect(reachesOut(arrow([20, 5, 60, 5], { strokeWidth: 12 }), capture)).toBe(true);
    expect(isOutside(drawnBox(arrow([200, 5, 260, 5])), capture)).toBe(true);
  });
});
