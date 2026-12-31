import { MAX_BACKDROP_PRESETS, MAX_FAVORITE_COLORS, type BackdropPreset, type EditorPreferences } from "../settings/api";
import { COLORS, TOOLS, widthKind, type Backdrop, type BlurMode, type Style, type Tool, type Widths } from "./model";
import { parseBackdrop } from "./sidecar";
import { stampPick } from "./stamps";
import { textLook } from "./tools";

export const PREFERENCES_DELAY_MS = 300;

export interface EditorChoices {
  tool: Tool;
  style: Pick<Style, "color" | "fill" | "background" | "textStyle" | "blurMode" | "stamp">;
  highlighterColor?: string;
  widths: Widths;
  backdrop: Backdrop | null;
  autoBackdrop?: boolean;
  showPointer?: boolean;
  backdropPresets?: SavedBackdrop[];
  favoriteColors?: string[];
}

export type SavedBackdrop = BackdropPreset<Backdrop>;

export const DEFAULT_CHOICES: EditorChoices = { tool: "arrow", style: { color: COLORS[0] }, widths: {}, backdrop: null };

const MAX_STORED_WIDTH = 200;
const BLUR_MODES: BlurMode[] = ["pixelate", "blur", "solid"];

const isHex = (value: unknown): value is string => typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value);

export function parseBackdropPresets(value: unknown): SavedBackdrop[] {
  if (!Array.isArray(value)) return [];
  const presets: SavedBackdrop[] = [];
  for (const entry of value as unknown[]) {
    if (typeof entry !== "object" || entry === null) continue;
    const { id, name, backdrop } = entry as Record<string, unknown>;
    const parsed = parseBackdrop(backdrop);
    if (typeof id !== "string" || typeof name !== "string" || !parsed) continue;
    presets.push({ id, name, backdrop: parsed });
  }
  return presets.slice(0, MAX_BACKDROP_PRESETS);
}

export function parseFavoriteColors(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const colors: string[] = [];
  for (const entry of value as unknown[]) {
    if (!isHex(entry)) continue;
    const color = entry.toLowerCase();
    if (!colors.includes(color)) colors.push(color);
    if (colors.length === MAX_FAVORITE_COLORS) break;
  }
  return colors;
}

export function canSaveFavorite(favorites: string[], color: string): boolean {
  const normal = color.toLowerCase();
  return isHex(color) && !COLORS.includes(normal) && !favorites.includes(normal) && favorites.length < MAX_FAVORITE_COLORS;
}

export function fromPreferences(stored: EditorPreferences | null | undefined): EditorChoices {
  const prefs = stored ?? {};
  const tool = TOOLS.find((entry) => entry.tool === prefs.tool && entry.tool !== "crop" && entry.tool !== "cut")?.tool ?? DEFAULT_CHOICES.tool;
  const style: EditorChoices["style"] = { color: isHex(prefs.color) ? prefs.color.toLowerCase() : DEFAULT_CHOICES.style.color };
  if (prefs.fill === true) style.fill = true;
  if (prefs.textBackground === true) style.background = true;
  else if (prefs.textStyle === "outline" || prefs.textStyle === "shadow") style.textStyle = prefs.textStyle;
  if (BLUR_MODES.some((mode) => mode === prefs.blurMode)) style.blurMode = prefs.blurMode as BlurMode;
  if (stampPick(prefs.stamp)) style.stamp = prefs.stamp;
  const widths: Widths = {};
  for (const [name, width] of Object.entries(prefs.widths ?? {})) {
    const entry = TOOLS.find((candidate) => candidate.tool === name);
    if (!entry || !widthKind(entry.tool)) continue;
    if (typeof width !== "number" || !Number.isFinite(width) || width < 1 || width > MAX_STORED_WIDTH) continue;
    widths[entry.tool] = Math.round(width);
  }
  const choices: EditorChoices = { tool, style, widths, backdrop: parseBackdrop(prefs.backdrop) };
  if (isHex(prefs.highlighterColor)) choices.highlighterColor = prefs.highlighterColor.toLowerCase();
  if (prefs.autoBackdrop === true) choices.autoBackdrop = true;
  if (prefs.showPointer === true) choices.showPointer = true;
  const presets = parseBackdropPresets(prefs.backdropPresets);
  if (presets.length > 0) choices.backdropPresets = presets;
  const favorites = parseFavoriteColors(prefs.favoriteColors);
  if (favorites.length > 0) choices.favoriteColors = favorites;
  return choices;
}

export function toPreferences(choices: EditorChoices): EditorPreferences {
  const look = textLook(choices.style);
  const widths: Record<string, number> = {};
  for (const [tool, width] of Object.entries(choices.widths)) {
    if (typeof width === "number") widths[tool] = Math.round(width);
  }
  return {
    color: choices.style.color,
    ...(choices.highlighterColor ? { highlighterColor: choices.highlighterColor } : {}),
    tool: choices.tool,
    widths,
    fill: Boolean(choices.style.fill),
    textBackground: look === "pill",
    ...(look === "outline" || look === "shadow" ? { textStyle: look } : {}),
    blurMode: choices.style.blurMode ?? "pixelate",
    ...(choices.style.stamp ? { stamp: choices.style.stamp } : {}),
    ...(choices.backdrop ? { backdrop: choices.backdrop } : {}),
  };
}

export function presetName(presets: SavedBackdrop[]): string {
  const taken = new Set(presets.map((preset) => preset.name));
  let n = presets.length + 1;
  while (taken.has(`Preset ${n}`)) n += 1;
  return `Preset ${n}`;
}
