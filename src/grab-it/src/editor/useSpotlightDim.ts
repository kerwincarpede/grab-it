import { useMemo } from "react";
import type { Rect, Shape } from "./model";
import { spotlightDim } from "./tools";

export function useSpotlightDim(size: { width: number; height: number } | null, shapes: Shape[]): Rect[] {
  const key = JSON.stringify([
    size?.width ?? 0,
    size?.height ?? 0,
    ...shapes.flatMap((shape) => (shape.type === "spotlight" ? [[shape.x, shape.y, shape.width, shape.height]] : [])),
  ]);
  return useMemo(() => {
    const [width, height, ...holes] = JSON.parse(key) as [number, number, ...number[][]];
    return spotlightDim({ x: 0, y: 0, width, height }, holes.map((hole) => ({ x: hole[0], y: hole[1], width: hole[2], height: hole[3] })));
  }, [key]);
}
