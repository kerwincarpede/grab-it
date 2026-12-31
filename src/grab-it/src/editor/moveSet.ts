import type Konva from "konva";
import type { Point } from "./model";

export interface SetMove {
  lead: string | null;
  ids: string[];
  by: Point;
  nodes: { node: Konva.Node; x: number; y: number }[];
}

export function beginSetMove(layer: Konva.Layer | null, ids: string[], lead: string | null, drawn: ReadonlySet<string>): SetMove {
  const shifted = new Set(ids.filter((id) => id !== lead && !drawn.has(id)));
  const nodes = layer?.find((node: Konva.Node) => shifted.has(node.id())) ?? [];
  return { lead, ids, by: { x: 0, y: 0 }, nodes: nodes.map((node) => ({ node, x: node.x(), y: node.y() })) };
}

export function shiftSet(move: SetMove, by: Point): void {
  move.by = by;
  for (const { node, x, y } of move.nodes) node.position({ x: x + by.x, y: y + by.y });
}
