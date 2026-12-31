import { shortcutLabel } from "../hub/keys";
import { isMacPlatform } from "../settings/accelerator";

export function tip(name: string, accelerator: string): string {
  const mac = isMacPlatform();
  return `${name} (${shortcutLabel(accelerator.replace("Mod", mac ? "Cmd" : "Ctrl"), mac)})`;
}

export function splitTip(title: string): { name: string; key: string | null } {
  const found = /^(.+) \(([^\sa-z()][^\s()]*)\)$/.exec(title);
  return found ? { name: found[1], key: found[2] } : { name: title, key: null };
}

const EDGE_PX = 8;
const GAP_PX = 6;
const WIDE_PX = 240;

interface Box {
  left: number;
  top: number;
  bottom: number;
  width: number;
}

interface Size {
  width: number;
  height: number;
}

export function placeTip(of: Box, tip: Size, screen: Size, pointerX: number | null): { left: number; top: number } {
  const centre = of.width > WIDE_PX && pointerX !== null ? pointerX : of.left + of.width / 2;
  const left = Math.max(EDGE_PX, Math.min(centre - tip.width / 2, screen.width - EDGE_PX - tip.width));
  const below = of.bottom + GAP_PX;
  const top = below + tip.height <= screen.height - EDGE_PX ? below : of.top - GAP_PX - tip.height;
  return { left, top: Math.max(EDGE_PX, top) };
}
