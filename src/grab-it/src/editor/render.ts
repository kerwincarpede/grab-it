import { BACKDROP_FILLS, isGrown, type Annotations, type Rect } from "./model";
import { docCanvas, pictureIn } from "./canvas";
import { displaySize, isIdentity, orientationOf, orientRect, type Orientation } from "./orient";
import { blurArea, fallbackScale, type View } from "./flatten";

export interface RenderPlan {
  stage: { width: number; height: number };
  view: View;
  canvas: Rect;
  picture?: Rect | null;
  orientation: Orientation;
  oriented: boolean;
  captureScale: number;
  crop: Rect;
  blurArea: Rect;
  shownBlurArea: Rect;
  measureBorders: boolean;
  blurredFill: boolean;
  backdropImage: string | null;
}

export function renderPlan(doc: Annotations, size: { width: number; height: number }, scaleFactor?: number | null): RenderPlan {
  const orientation = orientationOf(doc);
  const canvas = docCanvas(size, doc);
  const shownCanvas = orientRect(canvas, size, orientation);
  const crop = doc.crop ?? canvas;
  const backdrop = doc.backdrop ?? null;
  return {
    stage: { width: shownCanvas.width, height: shownCanvas.height },
    view: { scale: 1, x: -shownCanvas.x || 0, y: -shownCanvas.y || 0 },
    canvas,
    ...(doc.fitCanvas ? { picture: pictureIn(size, doc, canvas) } : {}),
    orientation,
    oriented: !isIdentity(orientation),
    captureScale: scaleFactor && Number.isFinite(scaleFactor) && scaleFactor > 0 ? scaleFactor : fallbackScale(),
    crop,
    blurArea: blurArea(crop, size),
    shownBlurArea: blurArea(orientRect(crop, size, orientation), displaySize(size, orientation)),
    measureBorders: backdrop?.balance === true && !isGrown(crop, size),
    blurredFill: backdrop?.fill === BACKDROP_FILLS.blur,
    backdropImage: backdrop?.fill === BACKDROP_FILLS.image ? (backdrop.image ?? null) : null,
  };
}
