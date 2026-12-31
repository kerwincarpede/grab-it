import type { Box, Size } from "./geometry";

export const GUIDE_SPOTS = ["bottom", "top", "left", "right"] as const;
export type GuideSpot = (typeof GUIDE_SPOTS)[number] | "inside";

export interface GuideRoom {
  view: Size;
  size: Size;
  top: number;
  bottom: number;
}

const SIDE_GAP = 16;
const HANDLE_ROOM = 10;
const CHIP_ROOM = 34;
const INSIDE_GAP = 56;

export function guideBox(spot: GuideSpot, area: Box | null, { view, size, top, bottom }: GuideRoom): Box {
  const centre = (view.width - size.width) / 2;
  const low = view.height - bottom - size.height;
  const at = (x: number, y: number): Box => ({ x, y, ...size });
  if (spot === "top") return at(centre, top);
  if (spot === "left") return at(SIDE_GAP, low);
  if (spot === "right") return at(view.width - SIDE_GAP - size.width, low);
  if (spot === "bottom" || !area) return at(centre, low);
  return at(centre, Math.max(Math.min(low, area.y + area.height - INSIDE_GAP - size.height), top));
}

function overlaps(a: Box, b: Box): boolean {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

export function nextGuideSpot(current: GuideSpot, area: Box | null, room: GuideRoom): GuideSpot {
  if (!area) return current === "inside" ? "bottom" : current;
  const kept = {
    x: area.x - HANDLE_ROOM,
    y: area.y - HANDLE_ROOM,
    width: area.width + HANDLE_ROOM * 2,
    height: area.height + HANDLE_ROOM + CHIP_ROOM,
  };
  const clear = (spot: GuideSpot) => !overlaps(kept, guideBox(spot, area, room));
  if (current !== "inside" && clear(current)) return current;
  return GUIDE_SPOTS.find(clear) ?? "inside";
}

export function showsGuide(held: boolean, heldElsewhere: boolean, pointerHere: boolean): boolean {
  if (heldElsewhere) return false;
  return held || pointerHere;
}
