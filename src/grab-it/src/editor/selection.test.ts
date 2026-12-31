import { describe, expect, it } from "vitest";
import type { Annotations, Shape } from "./model";
import {
  deleteShapes, dragShapes, duplicateShapes, insides, isOutline, moveToEnd, nodeOrigin, nudgeShapes, outlineBox, reorderShapes, restyleShapes, shapeBox, shapesIn, sharedType, toggled,
} from "./selection";
import { stepNumbers } from "./tools";

const arrow: Shape = { id: "a", type: "arrow", color: "#e5484d", strokeWidth: 4, points: [10, 10, 110, 110] };
const rect: Shape = { id: "r", type: "rect", color: "#e5484d", strokeWidth: 4, x: 200, y: 20, width: 100, height: 60 };
const step: Shape = { id: "s", type: "step", color: "#e5484d", x: 50, y: 200, radius: 20 };
const text: Shape = { id: "t", type: "text", color: "#e5484d", x: 200, y: 200, text: "Hi", fontSize: 20 };
const doc: Annotations = { version: 1, shapes: [arrow, rect, step, text], crop: null };
const ids = (next: Annotations) => next.shapes.map((shape) => shape.id);
const area = (x: number, y: number, width: number, height: number) => ({ x, y, width, height });

describe("picking a set", () => {
  it("adds a shape, and takes it out again", () => {
    expect(toggled(["a"], "r")).toEqual(["a", "r"]);
    expect(toggled(["a", "r"], "a")).toEqual(["r"]);
  });

  it("takes what the marquee touches", () => {
    expect(shapesIn(doc.shapes, area(0, 0, 400, 400))).toEqual(["a", "r", "s", "t"]);
    expect(shapesIn(doc.shapes, area(190, 10, 20, 20))).toEqual(["r"]);
    expect(shapesIn(doc.shapes, area(45, 195, 4, 4))).toEqual(["s"]);
  });

  it("goes by an arrow's line, not the box around it", () => {
    expect(shapesIn(doc.shapes, area(80, 10, 30, 30))).toEqual([]);
    expect(shapesIn(doc.shapes, area(50, 50, 10, 10))).toEqual(["a"]);
  });

  it("follows a bent line and an elbow", () => {
    const bent: Shape = { ...arrow, id: "b", points: [0, 0, 100, 0], control: [50, 100] };
    expect(shapesIn([bent], area(45, 45, 10, 10))).toEqual(["b"]);
    expect(shapesIn([bent], area(45, -5, 10, 10))).toEqual([]);
    const elbow: Shape = { ...arrow, id: "e", points: [0, 0, 100, 100], arrowStyle: "elbow", elbow: { axis: "x", at: 50 } };
    expect(shapesIn([elbow], area(45, 45, 10, 10))).toEqual(["e"]);
    expect(shapesIn([elbow], area(20, 60, 10, 10))).toEqual([]);
  });

  it("takes a freehand dot", () => {
    const dot: Shape = { id: "f", type: "freehand", color: "#000000", strokeWidth: 4, points: [30, 30] };
    expect(shapesIn([dot], area(29, 29, 2, 2))).toEqual(["f"]);
    expect(shapesIn([dot], area(60, 60, 2, 2))).toEqual([]);
  });

  it("leaves an unfilled box or spotlight alone when drawn wholly inside it", () => {
    const inside = area(230, 40, 20, 20);
    expect(shapesIn([rect], inside)).toEqual([]);
    expect(shapesIn([{ ...rect, fill: true }], inside)).toEqual(["r"]);
    const spotlight: Shape = { id: "l", type: "spotlight", x: 0, y: 0, width: 100, height: 100 };
    expect(shapesIn([spotlight], area(40, 40, 10, 10))).toEqual([]);
    expect(shapesIn([spotlight], area(90, 40, 20, 10))).toEqual(["l"]);
    expect(shapesIn([spotlight], area(200, 40, 20, 10))).toEqual([]);
  });

  it("knows the box around a shape", () => {
    expect(shapeBox({ ...rect, strokeWidth: 0 })).toEqual(area(200, 20, 100, 60));
  });

  it("outlines a shape around its stroke, with a gap", () => {
    const highlight: Shape = { id: "h", type: "highlighter", color: "#ffd60a", strokeWidth: 20, points: [10, 50, 110, 50] };
    expect(outlineBox(highlight, 0, 2)).toEqual(area(-2, 38, 124, 24));
    expect(outlineBox(step, 0, 2)).toEqual(area(28, 178, 44, 44));
  });

  it("knows when a set is all of one kind", () => {
    expect(sharedType([])).toBeNull();
    expect(sharedType([rect, { ...rect, id: "r2" }])).toBe("rect");
    expect(sharedType([rect, arrow])).toBeNull();
  });
});

describe("insides", () => {
  const box = (id: string, width: number, height: number, more: object = {}) => ({ id, type: "rect", color: "#e5484d", strokeWidth: 4, x: 0, y: 0, width, height, ...more }) as Shape;

  it("lists unfilled boxes with the smallest on top, and leaves filled ones to their own fill", () => {
    const shapes = [box("small", 10, 10), box("flipped", -50, 50), box("filled", 30, 30, { fill: true }), box("round", 20, 20, { type: "ellipse" }), box("big", 90, 90)];
    expect(insides(shapes, null).map((shape) => shape.id)).toEqual(["big", "flipped", "round", "small"]);
  });

  it("has a spotlight only while it is picked, under every box", () => {
    const shapes = [box("a", 10, 10), { id: "lit", type: "spotlight", x: 0, y: 0, width: 5, height: 5 } as Shape];
    expect(insides(shapes, null).map((shape) => shape.id)).toEqual(["a"]);
    expect(insides(shapes, "lit").map((shape) => shape.id)).toEqual(["lit", "a"]);
  });
});

describe("isOutline", () => {
  it("is a shape hit on its line only", () => {
    const { points, ...rest } = { ...arrow, points: [0, 0, 5, 5] };
    expect(points).toHaveLength(4);
    expect([arrow, rect, { ...rest, type: "spotlight", ...area(0, 0, 9, 9) } as Shape].map(isOutline)).toEqual([true, true, true]);
    expect([{ ...rect, fill: true } as Shape, step, text].map(isOutline)).toEqual([false, false, false]);
  });
});

describe("changing a set", () => {
  it("drags every shape by the same amount, whatever its node starts from", () => {
    expect(nodeOrigin(arrow)).toEqual({ x: 0, y: 0 });
    expect(nodeOrigin({ ...rect, x: 300, width: -100 })).toEqual({ x: 200, y: 20 });
    expect(nodeOrigin(step)).toEqual({ x: 50, y: 200 });
    const moved = dragShapes(doc, ["a", "r", "s"], { x: 5, y: -10 }).shapes;
    expect(moved[0]).toMatchObject({ points: [15, 0, 115, 100] });
    expect(moved[1]).toMatchObject({ x: 205, y: 10, width: 100, height: 60 });
    expect(moved[2]).toMatchObject({ x: 55, y: 190 });
    expect(moved[3]).toBe(text);
    expect(dragShapes(doc, ["a"], { x: 0, y: 0 })).toBe(doc);
  });

  it("moves a callout's tip with its bubble", () => {
    const callout: Shape = { id: "c", type: "callout", color: "#000000", x: 10, y: 10, text: "Hi", fontSize: 20, tail: { x: 0, y: 60 } };
    expect(dragShapes({ ...doc, shapes: [callout] }, ["c"], { x: 3, y: 4 }).shapes[0]).toMatchObject({ x: 13, y: 14, tail: { x: 3, y: 64 } });
  });

  it("nudges and restyles the set, and leaves the rest", () => {
    expect(nudgeShapes(doc, ["r", "s"], { x: 1, y: 0 }).shapes.map((shape) => ("x" in shape ? shape.x : null))).toEqual([null, 201, 51, 200]);
    const restyled = restyleShapes(doc, ["a", "t"], { color: "#0090ff" }).shapes;
    expect(restyled.map((shape) => ("color" in shape ? shape.color : ""))).toEqual(["#0090ff", "#e5484d", "#e5484d", "#0090ff"]);
    expect(restyleShapes(doc, ["a"], { color: "#e5484d" })).toBe(doc);
    expect(restyleShapes(doc, ["gone"], { color: "#000000" })).toBe(doc);
  });

  it("deletes and duplicates the set", () => {
    expect(ids(deleteShapes(doc, ["a", "s"]))).toEqual(["r", "t"]);
    const copies = duplicateShapes(doc, ["s", "a"], { x: 10, y: 10 });
    expect(copies.doc.shapes).toHaveLength(6);
    expect(copies.ids).toEqual(ids(copies.doc).slice(4));
    expect(copies.doc.shapes[4]).toMatchObject({ type: "arrow", points: [20, 20, 120, 120] });
    expect(duplicateShapes(doc, [], { x: 1, y: 1 })).toEqual({ doc, ids: [] });
  });

  it("steps the set forward and back, keeping its own order", () => {
    expect(ids(reorderShapes(doc, ["a", "r"], 1))).toEqual(["s", "a", "r", "t"]);
    expect(ids(reorderShapes(doc, ["s", "t"], -1))).toEqual(["a", "s", "t", "r"]);
    expect(ids(reorderShapes(doc, ["a", "s"], 1))).toEqual(["r", "a", "t", "s"]);
    expect(reorderShapes(doc, ["s", "t"], 1)).toBe(doc);
  });

  it("takes the set all the way to the front or back, keeping its own order and every badge's number", () => {
    expect(ids(moveToEnd(doc, ["a", "r"], 1))).toEqual(["s", "t", "a", "r"]);
    expect(ids(moveToEnd(doc, ["s", "t"], -1))).toEqual(["s", "t", "a", "r"]);
    expect(moveToEnd(doc, ["s", "t"], 1)).toBe(doc);
    const second: Shape = { ...step, id: "s2" };
    const steps: Annotations = { ...doc, shapes: [step, second, rect] };
    const moved = moveToEnd(steps, ["s"], 1);
    expect(ids(moved)).toEqual(["s2", "r", "s"]);
    expect([...stepNumbers(moved.shapes)]).toEqual([["s2", 2], ["s", 1]]);
  });
});
