import type { Point } from "./geometry";

export const REST_MS = 150;

export interface PointerTrail {
  last: { point: Point; at: number } | null;
  rested: Point | null;
  onToolbar: boolean;
}

export const EMPTY_TRAIL: PointerTrail = { last: null, rested: null, onToolbar: false };

function settle(trail: PointerTrail, at: number): Point | null {
  return trail.last && at - trail.last.at >= REST_MS ? trail.last.point : trail.rested;
}

export function movedTo(trail: PointerTrail, point: Point, at: number): PointerTrail {
  const rested = trail.onToolbar ? trail.rested : settle(trail, at);
  return { last: { point, at }, rested, onToolbar: false };
}

export function reachedToolbar(trail: PointerTrail, at: number): PointerTrail {
  if (trail.onToolbar) return trail;
  return { ...trail, rested: settle(trail, at), onToolbar: true };
}

export function pointedAt(trail: PointerTrail): Point | null {
  return trail.rested ?? trail.last?.point ?? null;
}
