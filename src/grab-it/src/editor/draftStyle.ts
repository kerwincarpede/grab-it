import type { CSSProperties } from "react";
import { calloutOutline, labelPadding, labelRadius } from "./callout";
import type { Point, TextLook } from "./model";
import { LINE_HEIGHT, textSize } from "./orient";
import { contrastColor, textShadowColor } from "./tools";

export interface DraftLook {
  kind: "text" | "callout" | "keycap";
  color: string;
  fontSize: number;
  look: TextLook;
}

const MIN_FONT_PX = 12;

export function draftStyle({ kind, color, fontSize, look, value, at, scale }: DraftLook & { value: string; at: Point; scale: number }): CSSProperties {
  const font = Math.max(MIN_FONT_PX, fontSize * scale);
  const lineHeight = value.includes("\n") ? LINE_HEIGHT : 1;
  const { width, height } = textSize(value, font, lineHeight);
  const filled = kind === "keycap" || look === "pill";
  const boxed = filled || kind === "callout";
  const padding = boxed ? labelPadding(font) : 0;
  const style: CSSProperties = {
    left: at.x - padding,
    top: at.y - padding,
    width: Math.ceil(width + font * 0.6 + padding * 2),
    height: Math.ceil(height + padding * 2),
    padding,
    fontSize: font,
    lineHeight,
    color: filled ? contrastColor(color) : color,
  };
  if (boxed) style.borderRadius = labelRadius(font);
  if (filled) style.background = color;
  else if (kind === "callout") {
    style.background = "#ffffff";
    style.boxShadow = `0 0 0 ${calloutOutline(font) / 2}px ${color}`;
  } else if (look === "outline") {
    style.WebkitTextStroke = `${Math.max(2, font * 0.12)}px ${contrastColor(color)}`;
    style.paintOrder = "stroke fill";
  } else if (look === "shadow") {
    style.textShadow = `0 ${font * 0.08}px ${font * 0.3}px ${textShadowColor(color)}`;
  }
  return style;
}
