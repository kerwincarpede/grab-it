import type { Box } from "./geometry";
import type { Blocker } from "./scrollStart";

export type GuideEdge = "top" | "bottom";

function covered(area: Box, band: Blocker): number {
  const across = Math.min(area.x + area.width, band.right) - Math.max(area.x, band.left);
  const down = Math.min(area.y + area.height, band.bottom) - Math.max(area.y, band.top);
  return across > 0 && down > 0 ? across * down : 0;
}

export function nextGuideEdge(
  current: GuideEdge,
  area: Box | null,
  bands: Record<GuideEdge, Blocker>,
): GuideEdge {
  if (!area) return current;
  const here = covered(area, bands[current]);
  if (here === 0) return current;
  const other: GuideEdge = current === "top" ? "bottom" : "top";
  return covered(area, bands[other]) < here ? other : current;
}

export function showsGuide(held: boolean, heldElsewhere: boolean, pointerHere: boolean): boolean {
  if (heldElsewhere) return false;
  return held || pointerHere;
}
