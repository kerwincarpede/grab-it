import type Konva from "konva";
import { describe, expect, it, vi } from "vitest";
import { FADED, outsideScene } from "./outsideScene";

const area = { x: 10, y: 20, width: 100, height: 50 };

function fakes(onLayer = true) {
  const calls: unknown[][] = [];
  const ctx = new Proxy({}, { get: (_, name) => (...args: unknown[]) => calls.push([name, ...args]) }) as Konva.Context;
  const canvas = { canvas: true };
  const stage = { stage: true };
  const self = { getLayer: () => (onLayer ? { getCanvas: () => canvas } : null), getStage: () => (onLayer ? stage : null) } as unknown as Konva.Shape;
  const node = { drawScene: (...args: unknown[]) => calls.push(["drawScene", ...args]) } as unknown as Konva.Node;
  return { calls, ctx, canvas, stage, self, node };
}

describe("outsideScene", () => {
  it("draws the live nodes faded, and only past the area", () => {
    const { calls, ctx, canvas, stage, self, node } = fakes();
    outsideScene(area, 0, () => [node])(ctx, self);
    expect(calls).toContainEqual(["moveTo", area.x, area.y]);
    const steps = calls.map(([name]) => name);
    expect([steps[0], steps[steps.length - 1]]).toEqual(["save", "restore"]);
    expect(calls.slice(-4, -1)).toEqual([["clip", "evenodd"], ["setAttr", "globalAlpha", FADED], ["drawScene", canvas, stage]]);
  });

  it("draws nothing until it is on a layer", () => {
    const { calls, ctx, self } = fakes(false);
    const find = vi.fn(() => []);
    outsideScene(area, 0, find)(ctx, self);
    expect(find).not.toHaveBeenCalled();
    expect(calls).toEqual([]);
  });
});
