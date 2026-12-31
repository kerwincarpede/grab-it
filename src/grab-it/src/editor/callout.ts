import type { Point, Rect, Rotation } from "./model";
import { textSize } from "./orient";

export const labelPadding = (fontSize: number) => fontSize * 0.35;
export const labelRadius = (fontSize: number) => fontSize * 0.4;
export const calloutOutline = (fontSize: number) => Math.max(2, fontSize / 12);

export function calloutBubble(label: { text: string; fontSize: number; lineHeight?: number }, rotation: Rotation = 0): Rect {
  const box = textSize(label.text, label.fontSize, label.lineHeight);
  const padding = labelPadding(label.fontSize);
  const across = box.width + padding * 2;
  const down = box.height + padding * 2;
  const [width, height] = rotation === 90 || rotation === 270 ? [down, across] : [across, down];
  return { x: box.width / 2 - width / 2, y: box.height / 2 - height / 2, width, height };
}

export function calloutWedge(bubble: Rect, tip: Point, fontSize: number): number[] {
  const centre = { x: bubble.x + bubble.width / 2, y: bubble.y + bubble.height / 2 };
  const dx = tip.x - centre.x;
  const dy = tip.y - centre.y;
  const length = Math.hypot(dx, dy);
  if (length === 0) return [];
  const half = Math.min(fontSize * 0.45, (Math.min(bubble.width, bubble.height) / 2) * 0.8);
  const across = { x: (-dy / length) * half, y: (dx / length) * half };
  let a = { x: centre.x + across.x, y: centre.y + across.y };
  let b = { x: centre.x - across.x, y: centre.y - across.y };
  const area = a.x * tip.y - tip.x * a.y + (tip.x * b.y - b.x * tip.y) + (b.x * a.y - a.x * b.y);
  if (area < 0) [a, b] = [b, a];
  return [a.x, a.y, tip.x, tip.y, b.x, b.y];
}

export function defaultTailOffset(fontSize: number): Point {
  return { x: -fontSize, y: fontSize * 2.5 };
}
