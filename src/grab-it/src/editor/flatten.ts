import type Konva from "konva";
import {
  BACKDROP_ASPECTS,
  BACKDROP_FILLS,
  BACKDROP_MESHES,
  backdropColors,
  DEFAULT_GRADIENT,
  DEFAULT_SHADOW_SIZE,
  DEFAULT_SHADOW_STRENGTH,
  type Backdrop,
  type BackdropAspect,
  type Point,
  type Rect,
} from "./model";
import { displaySize, IDENTITY, isIdentity, orientationOf, orientedCanvas, orientRect, scaledSize, type Orientation } from "./orient";

export interface View {
  scale: number;
  x: number;
  y: number;
}

export type ExportFormat = "png" | "jpg" | "webp" | "gif" | "tiff" | "bmp" | "pdf";

const EXPORT_ENDINGS: [ExportFormat, string[]][] = [
  ["png", [".png"]],
  ["jpg", [".jpg", ".jpeg"]],
  ["webp", [".webp"]],
  ["gif", [".gif"]],
  ["tiff", [".tif", ".tiff"]],
  ["bmp", [".bmp"]],
  ["pdf", [".pdf"]],
];

export function exportsOnWhite(format: ExportFormat): boolean {
  return format === "jpg" || format === "gif" || format === "bmp" || format === "pdf";
}

export function exportMime(format: ExportFormat): "image/jpeg" | "image/png" {
  return format === "jpg" ? "image/jpeg" : "image/png";
}

function wholeSpan(pixels: number, scale: number): number {
  const span = pixels * scale;
  return Math.floor(span * (1 / scale)) < Math.floor(pixels) ? span * (1 + 1e-9) : span;
}

export function exportArea(
  crop: Rect | null | undefined,
  image: { width: number; height: number },
  view: View,
  orientation: Orientation = IDENTITY,
  canvas: Rect = { x: 0, y: 0, width: image.width, height: image.height },
) {
  const area = orientRect(crop ?? canvas, image, orientation);
  return {
    x: view.x + area.x * view.scale,
    y: view.y + area.y * view.scale,
    width: wholeSpan(area.width, view.scale),
    height: wholeSpan(area.height, view.scale),
    pixelRatio: 1 / view.scale,
  };
}

export function exportTarget(path: string): { path: string; format: ExportFormat } {
  const lower = path.toLowerCase();
  for (const [format, endings] of EXPORT_ENDINGS) {
    if (endings.some((ending) => lower.endsWith(ending))) return { path, format };
  }
  return { path: `${path}.png`, format: "png" };
}

export interface BackdropLayout {
  width: number;
  height: number;
  x: number;
  y: number;
  radius: number;
  shadow: { blur: number; offsetY: number; opacity: number } | null;
}

export function fallbackScale(): number {
  const ratio = typeof window === "undefined" ? 1 : window.devicePixelRatio;
  return Number.isFinite(ratio) && ratio > 0 ? ratio : 1;
}

export function aspectRatio(aspect: BackdropAspect | undefined): number | null {
  return BACKDROP_ASPECTS.find((entry) => entry.aspect === aspect)?.ratio ?? null;
}

export interface PlainBorders {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export const NO_BORDERS: PlainBorders = { top: 0, right: 0, bottom: 0, left: 0 };

export const PLAIN_TOLERANCE = 8;

export function plainBorders(data: ImageData): PlainBorders {
  const { width, height } = data;
  const px = data.data;
  if (width <= 0 || height <= 0) return NO_BORDERS;
  const at = (x: number, y: number) => (y * width + x) * 4;
  const near = (offset: number, ref: number) =>
    Math.abs(px[offset] - px[ref]) <= PLAIN_TOLERANCE &&
    Math.abs(px[offset + 1] - px[ref + 1]) <= PLAIN_TOLERANCE &&
    Math.abs(px[offset + 2] - px[ref + 2]) <= PLAIN_TOLERANCE &&
    Math.abs(px[offset + 3] - px[ref + 3]) <= PLAIN_TOLERANCE;
  const plainRow = (y: number, ref: number) => {
    for (let x = 0; x < width; x++) if (!near(at(x, y), ref)) return false;
    return true;
  };
  const plainColumn = (x: number, from: number, to: number, ref: number) => {
    for (let y = from; y < to; y++) if (!near(at(x, y), ref)) return false;
    return true;
  };

  let top = 0;
  const topRef = at(0, 0);
  while (top < height && plainRow(top, topRef)) top++;
  if (top === height) return NO_BORDERS;
  let bottom = 0;
  const bottomRef = at(0, height - 1);
  while (bottom < height - top && plainRow(height - 1 - bottom, bottomRef)) bottom++;

  const from = top;
  const to = height - bottom;
  let left = 0;
  const leftRef = at(0, from);
  while (left < width && plainColumn(left, from, to, leftRef)) left++;
  if (left === width) return NO_BORDERS;
  let right = 0;
  const rightRef = at(width - 1, from);
  while (right < width - left && plainColumn(width - 1 - right, from, to, rightRef)) right++;
  return { top, right, bottom, left };
}

export function measureBorders(
  image: CanvasImageSource,
  area: Rect,
  size: { width: number; height: number },
  orientation: Orientation = IDENTITY,
): PlainBorders | null {
  if (Math.round(area.width) <= 0 || Math.round(area.height) <= 0) return null;
  try {
    const canvas = isIdentity(orientation) ? croppedCanvas(image, area) : orientedCanvas(image, area, size, orientation);
    const ctx = canvas?.getContext("2d", { willReadFrequently: true });
    if (!canvas || !ctx) return null;
    return plainBorders(ctx.getImageData(0, 0, canvas.width, canvas.height));
  } catch {
    return null;
  }
}

function croppedCanvas(image: CanvasImageSource, area: Rect): HTMLCanvasElement | null {
  const width = Math.round(area.width);
  const height = Math.round(area.height);
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return null;
  ctx.drawImage(image, Math.round(area.x), Math.round(area.y), width, height, 0, 0, width, height);
  return canvas;
}

function axisGaps(padding: number, before: number, after: number, balance: boolean): [number, number] {
  if (!balance) return [padding, padding];
  const difference = after - before;
  if (Math.abs(difference) > padding * 2) return difference > 0 ? [difference, 0] : [0, -difference];
  const lead = Math.round(padding + difference / 2);
  return [lead, padding * 2 - lead];
}

export function backdropLayout(
  size: { width: number; height: number },
  backdrop: Backdrop | null | undefined,
  scale = 1,
  borders?: PlainBorders | null,
  picture: { width: number; height: number } | null = size,
): BackdropLayout {
  if (!backdrop) return { width: size.width, height: size.height, x: 0, y: 0, radius: 0, shadow: null };
  const padding = Math.max(0, Math.round(backdrop.padding));
  const balance = backdrop.balance === true && !!borders;
  const measured = borders ?? NO_BORDERS;
  const [left, right] = axisGaps(padding, measured.left, measured.right, balance);
  const [top, bottom] = axisGaps(padding, measured.top, measured.bottom, balance);
  const baseWidth = size.width + left + right;
  const baseHeight = size.height + top + bottom;
  let width = baseWidth;
  let height = baseHeight;
  const ratio = aspectRatio(backdrop.aspect);
  if (ratio !== null && height > 0) {
    if (width / height < ratio) width = Math.round(height * ratio);
    else if (width / height > ratio) height = Math.round(width / ratio);
  }
  return {
    width,
    height,
    x: left + Math.round((width - baseWidth) / 2),
    y: top + Math.round((height - baseHeight) / 2),
    radius: picture ? cornerRadius(backdrop, picture, scale) : 0,
    shadow: picture ? backdropShadow(backdrop, Math.min(picture.width, picture.height)) : null,
  };
}

function cornerRadius(backdrop: Backdrop, picture: { width: number; height: number }, scale: number): number {
  const pixelsPerPoint = backdrop.radiusUnit === "pt" && Number.isFinite(scale) && scale > 0 ? scale : 1;
  return Math.max(0, Math.min(backdrop.radius * pixelsPerPoint, picture.width / 2, picture.height / 2));
}

export function backdropShadow(backdrop: Backdrop, shorter: number): BackdropLayout["shadow"] {
  const strength = backdrop.shadowStrength ?? DEFAULT_SHADOW_STRENGTH;
  if (!backdrop.shadow || strength <= 0) return null;
  const size = backdrop.shadowSize ?? DEFAULT_SHADOW_SIZE;
  const blur = Math.round((Math.max(12, shorter * 0.06) * size) / DEFAULT_SHADOW_SIZE);
  return { blur, offsetY: Math.round(blur / 3), opacity: Math.min(1, strength / 100) };
}

export const ADDED_IMAGE = "added-image";
const PICTURES = `.capture, .${ADDED_IMAGE}`;

type PathContext = Pick<CanvasRenderingContext2D, "moveTo" | "lineTo" | "arcTo" | "closePath">;

export function roundedRectPath(ctx: PathContext, rect: Rect, radius: number): void {
  const { x, y, width, height } = rect;
  const r = Math.max(0, Math.min(radius, width / 2, height / 2));
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + width - r, y);
  ctx.arcTo(x + width, y, x + width, y + r, r);
  ctx.lineTo(x + width, y + height - r);
  ctx.arcTo(x + width, y + height, x + width - r, y + height, r);
  ctx.lineTo(x + r, y + height);
  ctx.arcTo(x, y + height, x, y + height - r, r);
  ctx.lineTo(x, y + r);
  ctx.arcTo(x, y, x + r, y, r);
  ctx.closePath();
}

export function gradientStops(colors: string[]): (number | string)[] {
  return colors.flatMap((color, i) => [colors.length > 1 ? i / (colors.length - 1) : 0, color]);
}

export function angleLine(angle: number, width: number, height: number): { start: Point; end: Point } {
  const radians = (angle * Math.PI) / 180;
  const dx = Math.sin(radians);
  const dy = -Math.cos(radians);
  const half = (Math.abs(width * dx) + Math.abs(height * dy)) / 2;
  return {
    start: { x: width / 2 - dx * half, y: height / 2 - dy * half },
    end: { x: width / 2 + dx * half, y: height / 2 + dy * half },
  };
}

export type PaintLayer =
  | { kind: "solid"; color: string }
  | { kind: "linear"; start: Point; end: Point; stops: (number | string)[] }
  | { kind: "radial"; center: Point; radius: number; stops: (number | string)[] }
  | { kind: "blurred" }
  | { kind: "image" };

export const BACKDROP_UNDERLAY = "#8a919c";

export function backdropPaint(backdrop: Backdrop, size: { width: number; height: number }): PaintLayer[] {
  const { width, height } = size;
  switch (backdrop.fill) {
    case BACKDROP_FILLS.transparent:
      return [];
    case BACKDROP_FILLS.blur:
      return [{ kind: "solid", color: BACKDROP_UNDERLAY }, { kind: "blurred" }];
    case BACKDROP_FILLS.image:
      return [{ kind: "solid", color: BACKDROP_UNDERLAY }, { kind: "image" }];
    case BACKDROP_FILLS.custom: {
      const gradient = backdrop.gradient ?? DEFAULT_GRADIENT;
      return [{ kind: "linear", ...angleLine(gradient.angle, width, height), stops: gradientStops([gradient.from, gradient.to]) }];
    }
  }
  const mesh = BACKDROP_MESHES.find((entry) => entry.id === backdrop.fill);
  if (mesh) {
    const reach = Math.max(width, height);
    return [
      { kind: "solid", color: mesh.base },
      ...mesh.blobs.map(
        (blob): PaintLayer => ({
          kind: "radial",
          center: { x: blob.x * width, y: blob.y * height },
          radius: blob.radius * reach,
          stops: [0, blob.color, 1, `${blob.color}00`],
        }),
      ),
    ];
  }
  const colors = backdropColors(backdrop.fill);
  if (colors.length > 1) return [{ kind: "linear", start: { x: 0, y: 0 }, end: { x: width, y: height }, stops: gradientStops(colors) }];
  return [{ kind: "solid", color: colors[0] }];
}

export function coverCrop(source: Rect, target: { width: number; height: number }): Rect {
  const scale = Math.max(target.width / source.width, target.height / source.height);
  const width = target.width / scale;
  const height = target.height / scale;
  return { x: source.x + (source.width - width) / 2, y: source.y + (source.height - height) / 2, width, height };
}

export const BLURRED_SIZE = 320;
const BLUR_AMOUNT = 0.05;

export function blurredGeometry(size: { width: number; height: number }) {
  const shrink = Math.min(1, BLURRED_SIZE / Math.max(1, size.width, size.height));
  const width = Math.max(1, Math.round(size.width * shrink));
  const height = Math.max(1, Math.round(size.height * shrink));
  const blur = Math.max(2, Math.round(Math.max(width, height) * BLUR_AMOUNT));
  const margin = blur * 2;
  return {
    blur,
    canvas: { width: width + margin * 2, height: height + margin * 2 },
    crop: { x: margin, y: margin, width, height },
  };
}

export function blurredBackdrop(
  source: CanvasImageSource,
  area: Rect,
  size: { width: number; height: number },
): { canvas: HTMLCanvasElement; crop: Rect } | null {
  const geometry = blurredGeometry(size);
  const sharp = document.createElement("canvas");
  sharp.width = geometry.canvas.width;
  sharp.height = geometry.canvas.height;
  const sharpCtx = sharp.getContext("2d");
  if (!sharpCtx || area.width <= 0 || area.height <= 0) return null;
  const from = coverCrop(area, geometry.canvas);
  sharpCtx.drawImage(source, from.x, from.y, from.width, from.height, 0, 0, sharp.width, sharp.height);

  const canvas = document.createElement("canvas");
  canvas.width = sharp.width;
  canvas.height = sharp.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  if (typeof ctx.filter === "string") {
    ctx.filter = `blur(${geometry.blur}px)`;
    ctx.drawImage(sharp, 0, 0);
    ctx.filter = "none";
  } else {
    const tiny = document.createElement("canvas");
    tiny.width = Math.max(1, Math.round(sharp.width / geometry.blur));
    tiny.height = Math.max(1, Math.round(sharp.height / geometry.blur));
    const tinyCtx = tiny.getContext("2d");
    if (!tinyCtx) return null;
    tinyCtx.imageSmoothingQuality = "high";
    tinyCtx.drawImage(sharp, 0, 0, tiny.width, tiny.height);
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(tiny, 0, 0, canvas.width, canvas.height);
  }
  return { canvas, crop: geometry.crop };
}

export interface BackdropSources {
  capture?: { image: CanvasImageSource; area: Rect } | null;
  image?: HTMLImageElement | null;
}

type PaintContext = Pick<
  CanvasRenderingContext2D,
  "fillStyle" | "fillRect" | "createLinearGradient" | "createRadialGradient" | "drawImage"
>;

export function paintBackdrop(ctx: PaintContext, layers: PaintLayer[], size: { width: number; height: number }, sources: BackdropSources): void {
  const addStops = (gradient: CanvasGradient, stops: (number | string)[]) => {
    for (let i = 0; i < stops.length; i += 2) gradient.addColorStop(stops[i] as number, stops[i + 1] as string);
    return gradient;
  };
  for (const layer of layers) {
    switch (layer.kind) {
      case "solid":
        ctx.fillStyle = layer.color;
        ctx.fillRect(0, 0, size.width, size.height);
        break;
      case "linear":
        ctx.fillStyle = addStops(ctx.createLinearGradient(layer.start.x, layer.start.y, layer.end.x, layer.end.y), layer.stops);
        ctx.fillRect(0, 0, size.width, size.height);
        break;
      case "radial":
        ctx.fillStyle = addStops(ctx.createRadialGradient(layer.center.x, layer.center.y, 0, layer.center.x, layer.center.y, layer.radius), layer.stops);
        ctx.fillRect(0, 0, size.width, size.height);
        break;
      case "blurred": {
        const blurred = sources.capture ? blurredBackdrop(sources.capture.image, sources.capture.area, size) : null;
        if (blurred) {
          const { crop } = blurred;
          ctx.drawImage(blurred.canvas, crop.x, crop.y, crop.width, crop.height, 0, 0, size.width, size.height);
        }
        break;
      }
      case "image": {
        const image = sources.image;
        if (image && image.width > 0 && image.height > 0) {
          const from = coverCrop({ x: 0, y: 0, width: image.width, height: image.height }, size);
          ctx.drawImage(image, from.x, from.y, from.width, from.height, 0, 0, size.width, size.height);
        }
        break;
      }
    }
  }
}

export interface FittedPicture {
  area: Rect | null;
  cast: HTMLCanvasElement | null;
}

export interface ComposeOptions extends BackdropSources {
  scale?: number;
  borders?: PlainBorders | null;
  seeThrough?: boolean;
  clear?: boolean;
  fitted?: FittedPicture;
}

export function reachesPast(area: Rect, image: { width: number; height: number }, orientation: Orientation = IDENTITY): boolean {
  const shown = displaySize(image, orientation);
  return area.x < 0 || area.y < 0 || area.x + area.width > shown.width || area.y + area.height > shown.height;
}

export function shadowPlate(source: CanvasImageSource, size: { width: number; height: number }, radius: number): HTMLCanvasElement | null {
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(size.width));
  canvas.height = Math.max(1, Math.round(size.height));
  let ctx: CanvasRenderingContext2D | null;
  try {
    ctx = canvas.getContext("2d");
  } catch {
    return null;
  }
  if (!ctx) return null;
  ctx.beginPath();
  roundedRectPath(ctx, { x: 0, y: 0, width: size.width, height: size.height }, radius);
  ctx.clip();
  ctx.drawImage(source, 0, 0, size.width, size.height);
  ctx.globalCompositeOperation = "source-in";
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, size.width, size.height);
  return canvas;
}

export function shadowShift(right: number, blur: number): number {
  return Math.ceil(right + blur * 3 + 1);
}

export function blurArea(area: Rect, capture: { width: number; height: number }): Rect {
  const left = Math.max(0, area.x);
  const top = Math.max(0, area.y);
  const right = Math.min(capture.width, area.x + area.width);
  const bottom = Math.min(capture.height, area.y + area.height);
  if (right <= left || bottom <= top) return { x: 0, y: 0, width: capture.width, height: capture.height };
  return { x: left, y: top, width: right - left, height: bottom - top };
}

function castShadow(
  ctx: CanvasRenderingContext2D,
  shadow: NonNullable<BackdropLayout["shadow"]>,
  picture: Rect,
  radius: number,
  plate: HTMLCanvasElement | null,
): void {
  ctx.save();
  ctx.shadowColor = `rgba(0, 0, 0, ${shadow.opacity})`;
  ctx.shadowBlur = shadow.blur;
  ctx.shadowOffsetY = shadow.offsetY;
  if (plate) {
    const shift = shadowShift(picture.x + picture.width, shadow.blur);
    ctx.shadowOffsetX = shift;
    ctx.drawImage(plate, picture.x - shift, picture.y);
  } else {
    ctx.fillStyle = "#000000";
    ctx.beginPath();
    roundedRectPath(ctx, picture, radius);
    ctx.fill();
  }
  ctx.restore();
}

export function composeBackdrop(source: HTMLCanvasElement, backdrop: Backdrop, options: ComposeOptions = {}): HTMLCanvasElement {
  const { fitted } = options;
  const layout = backdropLayout({ width: source.width, height: source.height }, backdrop, options.scale, options.borders, fitted ? fitted.area : source);
  const canvas = document.createElement("canvas");
  canvas.width = layout.width;
  canvas.height = layout.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("could not draw the backdrop");

  const capture = options.capture ?? { image: source, area: { x: 0, y: 0, width: source.width, height: source.height } };
  paintBackdrop(ctx, backdropPaint(backdrop, layout), layout, { capture, image: options.image });

  const place = { x: layout.x, y: layout.y, width: source.width, height: source.height };
  if (fitted) {
    if (fitted.area && layout.shadow) {
      const picture = { ...fitted.area, x: layout.x + fitted.area.x, y: layout.y + fitted.area.y };
      castShadow(ctx, layout.shadow, picture, layout.radius, fitted.cast && shadowPlate(fitted.cast, picture, layout.radius));
    }
    ctx.drawImage(source, layout.x, layout.y);
    return canvas;
  }
  if (layout.shadow && options.seeThrough) {
    const rounded = document.createElement("canvas");
    rounded.width = source.width;
    rounded.height = source.height;
    const own = rounded.getContext("2d");
    if (own) {
      own.beginPath();
      roundedRectPath(own, { x: 0, y: 0, width: source.width, height: source.height }, layout.radius);
      own.clip();
      own.drawImage(source, 0, 0);
      ctx.save();
      ctx.shadowColor = `rgba(0, 0, 0, ${layout.shadow.opacity})`;
      ctx.shadowBlur = layout.shadow.blur;
      ctx.shadowOffsetY = layout.shadow.offsetY;
      ctx.drawImage(rounded, layout.x, layout.y);
      ctx.restore();
      return canvas;
    }
  }
  if (layout.shadow) castShadow(ctx, layout.shadow, place, layout.radius, options.clear ? shadowPlate(source, source, layout.radius) : null);
  ctx.save();
  ctx.beginPath();
  roundedRectPath(ctx, place, layout.radius);
  ctx.clip();
  ctx.drawImage(source, layout.x, layout.y);
  ctx.restore();
  return canvas;
}

export function resample(source: HTMLCanvasElement, scale: number): HTMLCanvasElement {
  if (!Number.isFinite(scale) || scale <= 0 || scale === 1) return source;
  const target = scaledSize(source, scale);
  let current = source;
  while (current.width / 2 >= target.width && current.height / 2 >= target.height) {
    const half = drawResized(current, { width: Math.round(current.width / 2), height: Math.round(current.height / 2) });
    if (!half) return current;
    current = half;
  }
  if (current.width === target.width && current.height === target.height) return current;
  return drawResized(current, target) ?? current;
}

function drawResized(source: HTMLCanvasElement, size: { width: number; height: number }): HTMLCanvasElement | null {
  const canvas = document.createElement("canvas");
  canvas.width = size.width;
  canvas.height = size.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(source, 0, 0, size.width, size.height);
  return canvas;
}

export function onWhite(source: HTMLCanvasElement): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.width = source.width;
  canvas.height = source.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return source;
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(source, 0, 0);
  return canvas;
}

function atFullSize(layer: Konva.Layer, area: Rect): HTMLCanvasElement {
  const stage = layer.getStage();
  const shown = { x: stage.x(), y: stage.y(), scaleX: stage.scaleX(), scaleY: stage.scaleY() };
  stage.setAttrs({ x: 0, y: 0, scaleX: 1, scaleY: 1 });
  try {
    return layer.toCanvas({ ...area, pixelRatio: 1 });
  } finally {
    stage.setAttrs(shown);
  }
}

export const ROUNDED = "rounded";

export type Clip = (ctx: Konva.Context) => void;

export function roundedClip(picture: Rect, radius: number): Clip {
  return (ctx) => roundedRectPath(ctx, picture, radius);
}

function withRounding<T>(layer: Konva.Layer, clip: Clip, draw: () => T): T {
  const nodes = layer.find<Konva.Group>(`.${ROUNDED}`).map((node) => ({ node, clip: node.clipFunc() }));
  for (const { node } of nodes) node.clipFunc(clip);
  try {
    return draw();
  } finally {
    for (const { node, clip: own } of nodes) node.clipFunc(own);
  }
}

export function drawPictures<T>(layer: Konva.Layer, draw: () => T): T {
  const others = layer
    .find<Konva.Shape>((node: Konva.Node) => node.getType() === "Shape" && !node.findAncestor(PICTURES, true))
    .map((node) => ({ node, visible: node.visible() }));
  for (const { node } of others) node.visible(false);
  try {
    return draw();
  } finally {
    for (const { node, visible } of others) node.visible(visible);
  }
}

export interface FlattenOptions extends Omit<ComposeOptions, "clear" | "fitted"> {
  canvas?: Rect;
  picture?: Rect | null;
}

export async function flatten(
  layer: Konva.Layer,
  doc: { crop?: Rect | null; backdrop?: Backdrop | null; rotation?: Orientation["rotation"]; flipX?: boolean; flipY?: boolean; scale?: number },
  image: { width: number; height: number },
  format: ExportFormat,
  options: FlattenOptions = {},
): Promise<Uint8Array> {
  const { canvas: whole, picture, ...compose } = options;
  const orientation = orientationOf(doc);
  const area = orientRect(doc.crop ?? whole ?? { x: 0, y: 0, width: image.width, height: image.height }, image, orientation);
  const drawn = () => {
    if (!doc.backdrop) return atFullSize(layer, area);
    if (picture === undefined) return composeBackdrop(atFullSize(layer, area), doc.backdrop, { ...compose, clear: reachesPast(area, image, orientation) });
    if (!picture) return composeBackdrop(atFullSize(layer, area), doc.backdrop, { ...compose, fitted: { area: null, cast: null } });
    const shown = orientRect(picture, image, orientation);
    const flat = withRounding(layer, roundedClip(picture, cornerRadius(doc.backdrop, picture, options.scale ?? 1)), () => atFullSize(layer, area));
    const uneven = options.seeThrough || reachesPast(shown, image, orientation);
    const cast = uneven ? drawPictures(layer, () => atFullSize(layer, shown)) : null;
    return composeBackdrop(flat, doc.backdrop, { ...compose, fitted: { area: { ...shown, x: shown.x - area.x, y: shown.y - area.y }, cast } });
  };
  const framed = drawn();
  const resized = resample(framed, doc.scale ?? 1);
  const canvas = exportsOnWhite(format) ? onWhite(resized) : resized;
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, exportMime(format), 0.92));
  if (!blob) throw new Error("could not encode the image");
  return new Uint8Array(await blob.arrayBuffer());
}
