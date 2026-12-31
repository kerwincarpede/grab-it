import type Konva from "konva";
import { describe, expect, it } from "vitest";
import { beginSetMove, shiftSet } from "./moveSet";

function node(id: string, x: number, y: number) {
  const at = { x, y };
  return { id: () => id, x: () => at.x, y: () => at.y, position: (to: typeof at) => Object.assign(at, to), at };
}

describe("moving a set", () => {
  it("shifts the nodes themselves, but for the one being dragged and those drawn again, and puts them back", () => {
    const nodes = [node("lead", 5, 5), node("line", 0, 0), node("text", 10, 20), node("lens", 1, 1), node("other", 7, 7)];
    const layer = { find: (keep: (node: unknown) => boolean) => nodes.filter(keep) } as unknown as Konva.Layer;
    const move = beginSetMove(layer, ["lead", "line", "text", "lens"], "lead", new Set(["lens"]));
    shiftSet(move, { x: 3, y: 4 });
    shiftSet(move, { x: 30, y: -4 });
    expect(nodes.map(({ at }) => [at.x, at.y])).toEqual([[5, 5], [30, -4], [40, 16], [1, 1], [7, 7]]);
    expect(move.by).toEqual({ x: 30, y: -4 });
    shiftSet(move, { x: 0, y: 0 });
    expect(nodes.map(({ at }) => [at.x, at.y])).toEqual([[5, 5], [0, 0], [10, 20], [1, 1], [7, 7]]);
    expect(beginSetMove(null, ["a"], null, new Set()).nodes).toEqual([]);
  });
});
