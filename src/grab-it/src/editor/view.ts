import type { Point, Rect } from "./model";
import type { View } from "./flatten";

type Size = { width: number; height: number };

export const MIN_ZOOM = 0.05;
export const MAX_ZOOM = 16;
export const ZOOM_STEP = 1.2;
export const FIT_MARGIN = 16;
const PINCH_RATE = 0.01;
const PINCH_LIMIT = 50;
const NOTCH = 120;
const GESTURE_MS = 250;
const KEEP_VISIBLE = 64;

export const clampZoom = (scale: number, captureScale: number) =>
  Math.min(MAX_ZOOM / captureScale, Math.max(MIN_ZOOM / captureScale, scale));

export function fitView(bounds: Rect, size: Size, captureScale: number): View {
  const scale = clampZoom(
    Math.min(1 / captureScale, (size.width - FIT_MARGIN * 2) / bounds.width, (size.height - FIT_MARGIN * 2) / bounds.height),
    captureScale,
  );
  return {
    scale,
    x: Math.round((size.width - bounds.width * scale) / 2 - bounds.x * scale),
    y: Math.round((size.height - bounds.height * scale) / 2 - bounds.y * scale),
  };
}

export function zoomAt(view: View, at: Point, factor: number, captureScale: number): View {
  const scale = clampZoom(view.scale * factor, captureScale);
  const anchor = { x: (at.x - view.x) / view.scale, y: (at.y - view.y) / view.scale };
  return { scale, x: at.x - anchor.x * scale, y: at.y - anchor.y * scale };
}

export function panBy(view: View, dx: number, dy: number, bounds: Rect, size: Size): View {
  const hold = (value: number, start: number, length: number, room: number) =>
    Math.min(room - KEEP_VISIBLE - start * view.scale, Math.max(KEEP_VISIBLE - (start + length) * view.scale, value));
  return {
    scale: view.scale,
    x: hold(view.x - dx, bounds.x, bounds.width, size.width),
    y: hold(view.y - dy, bounds.y, bounds.height, size.height),
  };
}

export interface WheelInput {
  deltaX: number;
  deltaY: number;
  deltaMode: number;
  ctrlKey: boolean;
  metaKey: boolean;
  wheelDeltaY?: number;
}

export interface WheelGesture {
  kind: "notch" | "touch";
  at: number;
}

function isNotch(event: WheelInput, mac: boolean): boolean {
  if (event.deltaMode !== 0) return true;
  if (event.deltaX !== 0) return false;
  if (!event.wheelDeltaY) return true;
  return event.wheelDeltaY % NOTCH === 0 || (mac && !Number.isInteger(event.deltaY));
}

export function wheelGesture(before: WheelGesture | null, event: WheelInput, mac: boolean, now: number): WheelGesture {
  if (before && now - before.at < GESTURE_MS) return { kind: before.kind, at: now };
  return { kind: isNotch(event, mac) ? "notch" : "touch", at: now };
}

export function wheelZoom(kind: WheelGesture["kind"], event: WheelInput): number | null {
  if (event.deltaY === 0) return null;
  if (kind === "notch") {
    const turns = Math.min(3, Math.max(0.5, Math.abs(event.wheelDeltaY || NOTCH) / NOTCH));
    return ZOOM_STEP ** (event.deltaY < 0 ? turns : -turns);
  }
  if (!event.ctrlKey && !event.metaKey) return null;
  return Math.exp(-Math.min(PINCH_LIMIT, Math.max(-PINCH_LIMIT, event.deltaY)) * PINCH_RATE);
}

const HIT_PX = 12;

export function hitBandAt(scale: number): number {
  return HIT_PX / 2 ** (Math.floor(Math.log2(scale) * 2) / 2);
}

export const SMALL_SIDE_PX = 40;
const HANDLE_ROOM_PX = 44;
const MIN_GAP_PX = 8;

export function handleGap(box: { width: number; height: number }, scale: number): number {
  const side = Math.min(Math.abs(box.width), Math.abs(box.height)) * scale;
  return side < SMALL_SIDE_PX ? Math.max(MIN_GAP_PX, (HANDLE_ROOM_PX - side) / 2) : 0;
}
