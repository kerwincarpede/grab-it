import type { Annotations, Backdrop, Cut, PointerEdit, Rect, Shape } from "./model";
import { BACKDROP_ASPECTS, BACKDROP_MAX_PADDING, BACKDROP_MAX_RADIUS, emptyAnnotations } from "./model";
import { arrowStyle } from "./arrowStyles";
import { clampScale, normalizeRotation } from "./orient";
import { clampPointerScale, isPointerLook } from "./pointer";
import { isStampName, MAX_KEYCAP_LABEL } from "./stamps";

export class SidecarError extends Error {}

const isNum = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);
const isStr = (value: unknown): value is string => typeof value === "string";
const isBool = (value: unknown): value is boolean => typeof value === "boolean";
const isCount = (value: unknown) => isNum(value) && Number.isInteger(value) && value > 0;
const isOptional = (value: unknown, check: (value: unknown) => boolean) => value === undefined || check(value);
const isPoints = (value: unknown, min: number): value is number[] =>
  Array.isArray(value) && value.length >= min && value.length % 2 === 0 && value.every(isNum);

function isRect(value: Record<string, unknown>): boolean {
  return isNum(value.x) && isNum(value.y) && isNum(value.width) && isNum(value.height);
}

const isSquare = (width: number, height: number) => Math.abs(width - height) <= width * 1e-6;

const isPoint = (value: unknown): boolean =>
  typeof value === "object" && value !== null && isNum((value as Record<string, unknown>).x) && isNum((value as Record<string, unknown>).y);

function isTextFields(shape: Record<string, unknown>): boolean {
  return (
    isStr(shape.color) &&
    isNum(shape.x) &&
    isNum(shape.y) &&
    isStr(shape.text) &&
    isNum(shape.fontSize) &&
    isOptional(shape.lineHeight, (height) => isNum(height) && height > 0) &&
    isOptional(shape.background, isBool)
  );
}

export function isShape(value: unknown): value is Shape {
  if (typeof value !== "object" || value === null) return false;
  const shape = value as Record<string, unknown>;
  if (!isStr(shape.id)) return false;
  const stroked = isStr(shape.color) && isNum(shape.strokeWidth);
  switch (shape.type) {
    case "arrow":
    case "line":
      return (
        stroked &&
        isPoints(shape.points, 4) &&
        isOptional(shape.control, (control) => isPoints(control, 2) && control.length === 2)
      );
    case "freehand":
      return stroked && isPoints(shape.points, 2);
    case "highlighter":
      return stroked && isPoints(shape.points, 2) && isOptional(shape.band, (band) => isNum(band) && band > 0);
    case "rect":
    case "ellipse":
      return stroked && isRect(shape) && isOptional(shape.fill, isBool);
    case "magnify":
      return (
        stroked && isRect(shape) && (shape.width as number) > 0 && isSquare(shape.width as number, shape.height as number) &&
        isPoints(shape.spot, 2) && shape.spot.length === 2 &&
        isNum(shape.zoom) && Number.isInteger(shape.zoom) && shape.zoom >= 2 && shape.zoom <= 6 &&
        isOptional(shape.lens, (lens) => lens === "square") && isOptional(shape.line, isBool)
      );
    case "blur":
      return (
        isRect(shape) &&
        isNum(shape.pixelSize) &&
        isOptional(shape.mode, (mode) => mode === "pixelate" || mode === "blur") &&
        isOptional(shape.solid, isBool)
      );
    case "spotlight":
      return isRect(shape);
    case "text":
      return isTextFields(shape) && isOptional(shape.textStyle, (textStyle) => textStyle === "outline" || textStyle === "shadow");
    case "callout":
      return isTextFields(shape) && isPoint(shape.tail);
    case "step":
      return (
        isStr(shape.color) &&
        isNum(shape.x) &&
        isNum(shape.y) &&
        isNum(shape.radius) &&
        isOptional(shape.number, isCount) &&
        isOptional(shape.order, isCount)
      );
    case "image":
      return isRect(shape) && (shape.width as number) > 0 && (shape.height as number) > 0 && isAssetName(shape.src) &&
        isOptional(shape.rotation, (rotation) => isNum(rotation) && normalizeRotation(rotation) === rotation) &&
        isOptional(shape.flipX, isBool) && isOptional(shape.flipY, isBool);
    case "stamp":
      return (
        isStampName(shape.name) &&
        isNum(shape.x) &&
        isNum(shape.y) &&
        isNum(shape.size) &&
        shape.size > 0 &&
        isOptional(shape.rotation, isNum) &&
        isOptional(shape.color, isStr) &&
        isOptional(shape.label, (label) => isStr(label) && label.length <= MAX_KEYCAP_LABEL)
      );
    default:
      return false;
  }
}

function isAssetName(value: unknown): value is string {
  return isStr(value) && value !== "" && value !== "." && value !== ".." && !/[/\\]/.test(value);
}

const clamp = (value: number, max: number) => Math.min(max, Math.max(0, value));
const isHex = (value: unknown): value is string => isStr(value) && /^#[0-9a-f]{6}$/i.test(value);

export function parseBackdrop(value: unknown): Backdrop | null {
  if (typeof value !== "object" || value === null) return null;
  const backdrop = value as Record<string, unknown>;
  if (!isStr(backdrop.fill) || !isNum(backdrop.padding) || !isNum(backdrop.radius) || !isBool(backdrop.shadow)) return null;
  const parsed: Backdrop = {
    fill: backdrop.fill,
    padding: clamp(backdrop.padding, BACKDROP_MAX_PADDING),
    radius: clamp(backdrop.radius, BACKDROP_MAX_RADIUS),
    shadow: backdrop.shadow,
  };
  if (backdrop.radiusUnit === "pt") parsed.radiusUnit = "pt";
  if (isNum(backdrop.shadowSize)) parsed.shadowSize = clamp(backdrop.shadowSize, 100);
  if (isNum(backdrop.shadowStrength)) parsed.shadowStrength = clamp(backdrop.shadowStrength, 100);
  const aspect = BACKDROP_ASPECTS.find((entry) => entry.aspect === backdrop.aspect);
  if (aspect) parsed.aspect = aspect.aspect;
  const gradient = backdrop.gradient as Record<string, unknown> | null | undefined;
  if (gradient && typeof gradient === "object" && isHex(gradient.from) && isHex(gradient.to) && isNum(gradient.angle)) {
    parsed.gradient = { from: gradient.from, to: gradient.to, angle: ((gradient.angle % 360) + 360) % 360 };
  }
  if (isStr(backdrop.image) && backdrop.image !== "") parsed.image = backdrop.image;
  if (backdrop.balance === true) parsed.balance = true;
  return parsed;
}

export function isCut(value: unknown): value is Cut {
  if (typeof value !== "object" || value === null) return false;
  const cut = value as Record<string, unknown>;
  return (
    (cut.axis === "x" || cut.axis === "y") &&
    isNum(cut.start) &&
    isNum(cut.end) &&
    Number.isInteger(cut.start) &&
    Number.isInteger(cut.end) &&
    cut.start > 0 &&
    cut.end > cut.start &&
    (cut.edge === "straight" || cut.edge === "zigzag" || cut.edge === "torn") &&
    isOptional(cut.seed, (seed) => isNum(seed) && Number.isInteger(seed))
  );
}

function cutsField(value: unknown): Pick<Annotations, "cuts"> {
  if (!Array.isArray(value)) return {};
  const cuts = value.filter(isCut).map((cut): Cut => ({
    axis: cut.axis,
    start: cut.start,
    end: cut.end,
    edge: cut.edge,
    ...(cut.seed !== undefined ? { seed: cut.seed } : {}),
  }));
  return cuts.length > 0 ? { cuts } : {};
}

function parseShape(shape: Shape): Shape {
  if (shape.type === "magnify") return { ...shape, height: shape.width };
  return parseArrowFields(shape);
}

function parseArrowFields(shape: Shape): Shape {
  if (shape.type !== "arrow") return shape;
  const { arrowStyle: savedStyle, elbow, ...base } = shape;
  const style = arrowStyle(savedStyle);
  return {
    ...base,
    ...(style === "classic" ? {} : { arrowStyle: style }),
    ...(style === "elbow" && elbow && (elbow.axis === "x" || elbow.axis === "y") && isNum(elbow.at)
      ? { elbow: { axis: elbow.axis, at: elbow.at } }
      : {}),
  };
}

export function parseAnnotations(value: unknown): Annotations {
  if (value === null || value === undefined) return emptyAnnotations();
  if (typeof value !== "object") throw new SidecarError("annotations are not an object");
  const doc = value as Record<string, unknown>;
  if (doc.version !== 1) throw new SidecarError(`unsupported annotations version ${String(doc.version)}`);
  if (!Array.isArray(doc.shapes)) throw new SidecarError("annotations need a shapes list");
  const crop = doc.crop as Record<string, unknown> | null | undefined;
  const backdrop = parseBackdrop(doc.backdrop);
  return {
    version: 1,
    shapes: doc.shapes.filter(isShape).map(parseShape),
    ...cutsField(doc.cuts),
    crop: crop && typeof crop === "object" && isRect(crop) ? (crop as unknown as Rect) : null,
    ...(backdrop ? { backdrop } : {}),
    ...orientationFields(doc),
    ...pointerField(doc.pointer),
    ...(doc.fitCanvas === true ? { fitCanvas: true } : {}),
  };
}

export function parsePointer(value: unknown): PointerEdit | null {
  if (typeof value !== "object" || value === null) return null;
  const pointer = value as Record<string, unknown>;
  if (!isBool(pointer.shown) || !isNum(pointer.x) || !isNum(pointer.y) || !isNum(pointer.scale) || pointer.scale <= 0) return null;
  const edit: PointerEdit = { shown: pointer.shown, x: pointer.x, y: pointer.y, scale: clampPointerScale(pointer.scale) };
  if (isPointerLook(pointer.look)) edit.look = pointer.look;
  return edit;
}

function pointerField(value: unknown): Pick<Annotations, "pointer"> {
  const pointer = parsePointer(value);
  return pointer ? { pointer } : {};
}

function orientationFields(doc: Partial<Record<keyof Annotations, unknown>>): Pick<Annotations, "rotation" | "flipX" | "flipY" | "scale"> {
  const fields: Pick<Annotations, "rotation" | "flipX" | "flipY" | "scale"> = {};
  const rotation = isNum(doc.rotation) ? normalizeRotation(doc.rotation) : null;
  if (rotation) fields.rotation = rotation;
  if (doc.flipX === true) fields.flipX = true;
  if (doc.flipY === true) fields.flipY = true;
  if (isNum(doc.scale) && doc.scale > 0) {
    const scale = clampScale(doc.scale);
    if (scale !== 1) fields.scale = scale;
  }
  return fields;
}

export function serializeAnnotations(doc: Annotations): Annotations {
  return {
    version: 1,
    shapes: doc.shapes,
    ...cutsField(doc.cuts),
    crop: doc.crop ?? null,
    ...(doc.backdrop ? { backdrop: doc.backdrop } : {}),
    ...orientationFields(doc),
    ...pointerField(doc.pointer),
    ...(doc.fitCanvas === true ? { fitCanvas: true } : {}),
  };
}
