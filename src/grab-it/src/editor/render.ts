import { BACKDROP_FILLS, type Annotations, type Rect } from "./model";
import { displaySize, isIdentity, orientationOf, orientRect, type Orientation } from "./orient";
import { fallbackScale } from "./flatten";

export interface RenderPlan {
  stage: { width: number; height: number };
  orientation: Orientation;
  oriented: boolean;
  captureScale: number;
  crop: Rect;
  shownCrop: Rect;
  measureBorders: boolean;
  blurredFill: boolean;
  backdropImage: string | null;
}

export function renderPlan(doc: Annotations, size: { width: number; height: number }, scaleFactor?: number | null): RenderPlan {
  const orientation = orientationOf(doc);
  const crop = doc.crop ?? { x: 0, y: 0, ...size };
  const backdrop = doc.backdrop ?? null;
  return {
    stage: displaySize(size, orientation),
    orientation,
    oriented: !isIdentity(orientation),
    captureScale: scaleFactor && Number.isFinite(scaleFactor) && scaleFactor > 0 ? scaleFactor : fallbackScale(),
    crop,
    shownCrop: orientRect(crop, size, orientation),
    measureBorders: backdrop?.balance === true,
    blurredFill: backdrop?.fill === BACKDROP_FILLS.blur,
    backdropImage: backdrop?.fill === BACKDROP_FILLS.image ? (backdrop.image ?? null) : null,
  };
}
