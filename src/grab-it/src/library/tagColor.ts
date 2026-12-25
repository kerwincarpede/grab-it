import type { CSSProperties } from "react";

export const TAG_HUES = [220, 265, 320, 100, 28, 45, 145, 185] as const;

export function tagHue(tag: string): number {
  let hash = 0x811c9dc5;
  for (const char of tag.trim().toLowerCase()) {
    hash ^= char.codePointAt(0) ?? 0;
    hash = Math.imul(hash, 0x01000193);
  }
  return TAG_HUES[(hash >>> 0) % TAG_HUES.length];
}

export const tagStyle = (tag: string) => ({ "--tag-hue": tagHue(tag) }) as CSSProperties;
