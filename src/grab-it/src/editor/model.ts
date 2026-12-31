import type { ArrowStyle } from "./arrowStyles";

export type Tool =
  | "select"
  | "pan"
  | "arrow"
  | "rect"
  | "ellipse"
  | "line"
  | "freehand"
  | "text"
  | "callout"
  | "highlighter"
  | "blur"
  | "magnify"
  | "spotlight"
  | "step"
  | "stamp"
  | "crop"
  | "cut";

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

interface Stroked {
  id: string;
  color: string;
  strokeWidth: number;
}

export interface LineShape extends Stroked {
  type: "arrow" | "line";
  points: number[];
  control?: [number, number];
  arrowStyle?: ArrowStyle;
  elbow?: ElbowRoute;
}

export interface ElbowRoute {
  axis: "x" | "y";
  at: number;
}

export interface PathShape extends Stroked {
  type: "freehand" | "highlighter";
  points: number[];
  band?: number;
}

export interface BoxShape extends Stroked, Rect {
  type: "rect" | "ellipse";
  fill?: boolean;
}

export type BlurMode = "pixelate" | "blur" | "solid";

export interface BlurShape extends Rect {
  id: string;
  type: "blur";
  pixelSize: number;
  mode?: Exclude<BlurMode, "solid">;
  solid?: boolean;
}

export interface SpotlightShape extends Rect {
  id: string;
  type: "spotlight";
}

export type TextStyle = "outline" | "shadow";

export type TextLook = "plain" | "pill" | TextStyle;

export interface TextShape {
  id: string;
  type: "text";
  color: string;
  x: number;
  y: number;
  text: string;
  fontSize: number;
  lineHeight?: number;
  background?: boolean;
  textStyle?: TextStyle;
}

export interface CalloutShape extends Omit<TextShape, "type" | "textStyle"> {
  type: "callout";
  tail: Point;
}

export interface StepShape {
  id: string;
  type: "step";
  color: string;
  x: number;
  y: number;
  radius: number;
  number?: number;
  order?: number;
}

export interface MagnifyShape extends Stroked, Rect {
  type: "magnify";
  spot: [number, number];
  zoom: number;
  lens?: "square";
  line?: boolean;
}

export interface ImageShape extends Rect {
  id: string;
  type: "image";
  src: string;
  rotation?: Rotation;
  flipX?: boolean;
  flipY?: boolean;
}

export interface StampShape {
  id: string;
  type: "stamp";
  name: string;
  x: number;
  y: number;
  size: number;
  rotation?: number;
  color?: string;
  label?: string;
}

export type Shape =
  | LineShape
  | PathShape
  | BoxShape
  | MagnifyShape
  | BlurShape
  | SpotlightShape
  | TextShape
  | CalloutShape
  | StepShape
  | ImageShape
  | StampShape;
export type ShapeType = Shape["type"];

export type BackdropAspect = "auto" | "16:9" | "4:3" | "1:1" | "9:16";

export interface CustomGradient {
  from: string;
  to: string;
  angle: number;
}

export interface Backdrop {
  fill: string;
  padding: number;
  radius: number;
  shadow: boolean;
  radiusUnit?: "pt";
  shadowSize?: number;
  shadowStrength?: number;
  aspect?: BackdropAspect;
  gradient?: CustomGradient;
  image?: string;
  balance?: boolean;
}

export type CutEdge = "straight" | "zigzag" | "torn";

export interface Cut {
  axis: "x" | "y";
  start: number;
  end: number;
  edge: CutEdge;
  seed?: number;
}

export type Rotation = 0 | 90 | 180 | 270;

export interface Annotations {
  version: 1;
  shapes: Shape[];
  cuts?: Cut[];
  crop?: Rect | null;
  backdrop?: Backdrop | null;
  rotation?: Rotation;
  flipX?: boolean;
  flipY?: boolean;
  scale?: number;
  pointer?: PointerEdit;
  fitCanvas?: boolean;
}

export interface PointerEdit {
  shown: boolean;
  x: number;
  y: number;
  scale: number;
  look?: PointerLook;
}

export type PointerLook = "arrow" | "hand" | "text";

export interface Style {
  color: string;
  strokeWidth: number;
  captureScale?: number;
  arrowStyle?: ArrowStyle;
  fontSize?: number;
  stepRadius?: number;
  stampSize?: number;
  stamp?: string;
  fill?: boolean;
  background?: boolean;
  textStyle?: TextStyle;
  blurMode?: BlurMode;
  blurStrength?: number;
  zoom?: number;
  lens?: "round" | "square";
  lensLine?: boolean;
}

export const COLORS = ["#e5484d", "#f5a524", "#30a46c", "#0090ff", "#8e4ec6", "#1f2328", "#ffffff"];
export const STROKE_WIDTHS = [1, 2, 3, 4, 6, 8, 12, 16, 24];
export const DEFAULT_STROKE_WIDTH = 4;
export const FONT_SIZES = [12, 16, 20, 24, 30, 36, 48, 64, 96];
export const DEFAULT_FONT_SIZE = 30;
export const STEP_RADII = [10, 12, 14, 16, 20, 24, 30, 36, 48];
export const DEFAULT_STEP_RADIUS = 20;
export const STAMP_SIZES = [24, 32, 40, 48, 64, 80, 96, 128, 160];
export const DEFAULT_STAMP_SIZE = 48;
export const BLUR_STRENGTHS = [8, 12, 16, 24, 32, 48, 64, 96, 128, 192];
export const DEFAULT_PIXEL_SIZE = 12;
export const HIGHLIGHTER_COLOR = "#ffd60a";
export const SOLID_COVER = "#1f2328";
export const DEFAULT_STYLE: Style = { color: COLORS[0], strokeWidth: DEFAULT_STROKE_WIDTH };

export type Widths = Partial<Record<Tool, number>>;

export interface WidthKind {
  label: string;
  preview: "stroke" | "text" | "step" | "stamp" | "strength";
  presets: number[];
  fallback: number;
}

const STROKE_KIND: WidthKind = { label: "Width", preview: "stroke", presets: STROKE_WIDTHS, fallback: DEFAULT_STROKE_WIDTH };
const FONT_KIND: WidthKind = { label: "Text size", preview: "text", presets: FONT_SIZES, fallback: DEFAULT_FONT_SIZE };
const STEP_KIND: WidthKind = { label: "Badge size", preview: "step", presets: STEP_RADII, fallback: DEFAULT_STEP_RADIUS };
const STAMP_KIND: WidthKind = { label: "Stamp size", preview: "stamp", presets: STAMP_SIZES, fallback: DEFAULT_STAMP_SIZE };

const STRENGTH_KIND: WidthKind = { label: "Strength", preview: "strength", presets: BLUR_STRENGTHS, fallback: DEFAULT_PIXEL_SIZE };

export function widthKind(tool: Tool | ShapeType): WidthKind | null {
  switch (tool) {
    case "arrow":
    case "line":
    case "rect":
    case "ellipse":
    case "freehand":
    case "highlighter":
    case "magnify":
      return STROKE_KIND;
    case "text":
    case "callout":
      return FONT_KIND;
    case "step":
      return STEP_KIND;
    case "stamp":
      return STAMP_KIND;
    case "blur":
      return STRENGTH_KIND;
    default:
      return null;
  }
}

export function widthFor(widths: Widths, tool: Tool | ShapeType): number {
  const remembered = (widths as Partial<Record<Tool | ShapeType, number>>)[tool];
  return remembered ?? widthKind(tool)?.fallback ?? DEFAULT_STROKE_WIDTH;
}

export function toPixels(points: number, scale: number): number {
  return Math.round(points * scale * 100) / 100;
}

export function toPoints(pixels: number, scale: number): number {
  return Math.max(1, Math.round(pixels / scale));
}

export function sizeFor(widths: Widths, tool: Tool | ShapeType, scale: number): number {
  return toPixels(widthFor(widths, tool), scale);
}

export function nearestPreset(presets: number[], value: number): number {
  let best = 0;
  presets.forEach((preset, i) => {
    if (Math.abs(preset - value) < Math.abs(presets[best] - value)) best = i;
  });
  return best;
}

export const FILL_OPACITY = 0.25;
export const SPOTLIGHT_DIM = 0.55;

export const TOOLS: { tool: Tool; label: string; key: string; group: number }[] = [
  { tool: "select", label: "Select", key: "v", group: 0 },
  { tool: "pan", label: "Pan", key: "m", group: 0 },
  { tool: "arrow", label: "Arrow", key: "a", group: 1 },
  { tool: "line", label: "Line", key: "l", group: 1 },
  { tool: "rect", label: "Rectangle", key: "r", group: 1 },
  { tool: "ellipse", label: "Ellipse", key: "e", group: 1 },
  { tool: "freehand", label: "Freehand", key: "p", group: 1 },
  { tool: "text", label: "Text", key: "t", group: 2 },
  { tool: "callout", label: "Callout", key: "k", group: 2 },
  { tool: "step", label: "Step", key: "n", group: 2 },
  { tool: "stamp", label: "Stamp", key: "g", group: 2 },
  { tool: "highlighter", label: "Highlighter", key: "h", group: 2 },
  { tool: "blur", label: "Blur", key: "b", group: 3 },
  { tool: "magnify", label: "Magnify", key: "z", group: 3 },
  { tool: "spotlight", label: "Spotlight", key: "s", group: 3 },
  { tool: "crop", label: "Crop", key: "c", group: 4 },
  { tool: "cut", label: "Cut out", key: "x", group: 4 },
];

export const BACKDROP_MAX_PADDING = 200;
export const BACKDROP_MAX_RADIUS = 80;
export const DEFAULT_BACKDROP_RADIUS = 36;
export const DEFAULT_SHADOW_SIZE = 50;
export const DEFAULT_SHADOW_STRENGTH = 35;

export const BACKDROP_ASPECTS: { aspect: BackdropAspect; label: string; ratio: number | null }[] = [
  { aspect: "auto", label: "Auto", ratio: null },
  { aspect: "16:9", label: "16:9", ratio: 16 / 9 },
  { aspect: "4:3", label: "4:3", ratio: 4 / 3 },
  { aspect: "1:1", label: "1:1", ratio: 1 },
  { aspect: "9:16", label: "9:16", ratio: 9 / 16 },
];

export type CropAspect = "free" | "original" | "16:9" | "4:3" | "1:1" | "9:16";

export const CROP_ASPECTS: { aspect: CropAspect; label: string; ratio: number | null }[] = [
  { aspect: "free", label: "Free", ratio: null },
  { aspect: "original", label: "Original", ratio: null },
  { aspect: "16:9", label: "16:9", ratio: 16 / 9 },
  { aspect: "4:3", label: "4:3", ratio: 4 / 3 },
  { aspect: "1:1", label: "1:1", ratio: 1 },
  { aspect: "9:16", label: "9:16", ratio: 9 / 16 },
];

export const BACKDROP_PRESETS: { id: string; label: string; colors: string[] }[] = [
  { id: "ocean", label: "Ocean", colors: ["#4c8dff", "#7b5cff"] },
  { id: "sunset", label: "Sunset", colors: ["#ff9a5a", "#ff5e7e"] },
  { id: "aurora", label: "Aurora", colors: ["#3ddc97", "#2b8cff"] },
  { id: "grape", label: "Grape", colors: ["#a56bff", "#ff6ac1"] },
  { id: "peach", label: "Peach", colors: ["#ffd3a5", "#fd9bb0"] },
  { id: "mint", label: "Mint", colors: ["#c6f6d5", "#7fd8e8"] },
  { id: "dusk", label: "Dusk", colors: ["#2b3a67", "#7a4b94"] },
  { id: "slate", label: "Slate", colors: ["#525c6b", "#22272e"] },
  { id: "flamingo", label: "Flamingo", colors: ["#ffb199", "#ff6cab", "#7366ff"] },
  { id: "lagoon", label: "Lagoon", colors: ["#00c6fb", "#3ddc97", "#f9f871"] },
  { id: "ember", label: "Ember", colors: ["#f9d423", "#ff4e50", "#8e2de2"] },
  { id: "nebula", label: "Nebula", colors: ["#0f0c29", "#302b63", "#b06ab3"] },
];

export interface MeshBlob {
  x: number;
  y: number;
  radius: number;
  color: string;
}

export const BACKDROP_MESHES: { id: string; label: string; base: string; blobs: MeshBlob[] }[] = [
  {
    id: "mesh-bloom",
    label: "Bloom",
    base: "#ffb6c9",
    blobs: [
      { x: 0, y: 0, radius: 0.9, color: "#ffd36e" },
      { x: 1, y: 0.2, radius: 0.8, color: "#ff6ac1" },
      { x: 0.2, y: 1, radius: 0.8, color: "#8f7bff" },
    ],
  },
  {
    id: "mesh-lagoon",
    label: "Tide",
    base: "#3a7bd5",
    blobs: [
      { x: 0, y: 1, radius: 0.9, color: "#00d2a8" },
      { x: 1, y: 0, radius: 0.9, color: "#6a5cff" },
      { x: 0.6, y: 0.6, radius: 0.5, color: "#7fe7ff" },
    ],
  },
  {
    id: "mesh-sorbet",
    label: "Sorbet",
    base: "#ffe1c4",
    blobs: [
      { x: 0.1, y: 0.2, radius: 0.7, color: "#ff9a8b" },
      { x: 0.9, y: 0.9, radius: 0.8, color: "#ffd86f" },
      { x: 0.9, y: 0.1, radius: 0.6, color: "#a0e7ff" },
    ],
  },
  {
    id: "mesh-midnight",
    label: "Midnight",
    base: "#0b1026",
    blobs: [
      { x: 0.1, y: 0.1, radius: 0.8, color: "#3b2fa0" },
      { x: 1, y: 0.8, radius: 0.8, color: "#b0306a" },
      { x: 0.5, y: 1, radius: 0.5, color: "#1f6feb" },
    ],
  },
  {
    id: "mesh-meadow",
    label: "Meadow",
    base: "#c9f2c7",
    blobs: [
      { x: 0, y: 0, radius: 0.8, color: "#7ee8a9" },
      { x: 1, y: 0.4, radius: 0.8, color: "#fbe37b" },
      { x: 0.3, y: 1, radius: 0.7, color: "#5fc4e8" },
    ],
  },
  {
    id: "mesh-ember",
    label: "Glow",
    base: "#2a0a18",
    blobs: [
      { x: 0, y: 1, radius: 0.9, color: "#ff5e3a" },
      { x: 1, y: 0, radius: 0.8, color: "#ff2a68" },
      { x: 0.7, y: 0.8, radius: 0.5, color: "#ffb347" },
    ],
  },
];

export const BACKDROP_SOLIDS: { fill: string; label: string }[] = [
  { fill: "#ffffff", label: "White" },
  { fill: "#000000", label: "Black" },
];

export const BACKDROP_FILLS = { custom: "custom", blur: "blur", transparent: "transparent", image: "image" } as const;

export const DEFAULT_GRADIENT: CustomGradient = { from: "#4c8dff", to: "#ff6ac1", angle: 135 };

export const DEFAULT_BACKDROP: Backdrop = {
  fill: BACKDROP_PRESETS[0].id,
  padding: 64,
  radius: DEFAULT_BACKDROP_RADIUS,
  radiusUnit: "pt",
  shadow: true,
};

export function sameBackdrop(a: Backdrop | null | undefined, b: Backdrop | null | undefined): boolean {
  if (!a || !b) return !a && !b;
  return (
    a.fill === b.fill &&
    a.padding === b.padding &&
    a.radius === b.radius &&
    a.radiusUnit === b.radiusUnit &&
    a.shadow === b.shadow &&
    a.shadowSize === b.shadowSize &&
    a.shadowStrength === b.shadowStrength &&
    (a.aspect ?? "auto") === (b.aspect ?? "auto") &&
    a.gradient?.from === b.gradient?.from &&
    a.gradient?.to === b.gradient?.to &&
    a.gradient?.angle === b.gradient?.angle &&
    a.image === b.image &&
    (a.balance ?? false) === (b.balance ?? false)
  );
}

export function backdropColors(fill: string): string[] {
  return BACKDROP_PRESETS.find((preset) => preset.id === fill)?.colors ?? [fill];
}

export function canvasBounds(imageSize: { width: number; height: number }, shapes: Shape[]): Rect {
  let left = 0;
  let top = 0;
  let right = imageSize.width;
  let bottom = imageSize.height;
  for (const shape of shapes) {
    if (shape.type !== "image") continue;
    left = Math.min(left, Math.floor(shape.x));
    top = Math.min(top, Math.floor(shape.y));
    right = Math.max(right, Math.ceil(shape.x + shape.width));
    bottom = Math.max(bottom, Math.ceil(shape.y + shape.height));
  }
  return { x: left, y: top, width: right - left, height: bottom - top };
}

export function cropInside(crop: Rect, canvas: Rect): Rect | null {
  const x = Math.max(crop.x, canvas.x);
  const y = Math.max(crop.y, canvas.y);
  const width = Math.min(crop.x + crop.width, canvas.x + canvas.width) - x;
  const height = Math.min(crop.y + crop.height, canvas.y + canvas.height) - y;
  if (width === crop.width && height === crop.height) return crop;
  return width >= 1 && height >= 1 ? { x, y, width, height } : null;
}

export function isGrown(canvas: Rect, imageSize: { width: number; height: number }): boolean {
  return canvas.x < 0 || canvas.y < 0 || canvas.x + canvas.width > imageSize.width || canvas.y + canvas.height > imageSize.height;
}

export function emptyAnnotations(): Annotations {
  return { version: 1, shapes: [], crop: null };
}
