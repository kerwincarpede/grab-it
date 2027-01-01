import type Konva from "konva";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { Group, Image as KonvaImage, Layer, Stage } from "react-konva";
import { backdropImage, type CapturedPointer } from "./api";
import { docCanvas } from "./canvas";
import { hasCutGaps, joinedImage, joinedSize, validCuts } from "./cut";
import { flatten, measureBorders, ROUNDED } from "./flatten";
import { cropInside, type Annotations, type Shape } from "./model";
import { groupTransform, orientedCanvas } from "./orient";
import { pointerBox, pointerImageSource, pointerSprite, pointerState } from "./pointer";
import { renderPlan } from "./render";
import { parseAnnotations } from "./sidecar";
import ShapeNode from "./ShapeNode";
import SpotlightDim from "./SpotlightDim";
import { spotlightDim, stepNumbers } from "./tools";
import { loadStampImages } from "./useStampImage";

const noop = () => {};

export interface CaptureParts {
  scaleFactor?: number | null;
  pointer?: CapturedPointer | null;
  showPointer?: boolean;
  asset?: (name: string) => Promise<ArrayBuffer>;
  whole?: boolean;
}

function requireEveryEdit(annotations: unknown, doc: Annotations) {
  const saved = (annotations ?? {}) as Partial<Annotations>;
  const kept = doc.shapes.length === (saved.shapes?.length ?? 0) && (doc.cuts?.length ?? 0) === (saved.cuts?.length ?? 0) && !doc.crop === !saved.crop;
  if (!kept) throw new Error("some of its edits are not ones this version of Grab-it knows");
}

function loadSource(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("could not load the capture"));
    img.src = src;
  });
}

async function loadImage(bytes: ArrayBuffer): Promise<HTMLImageElement> {
  const url = URL.createObjectURL(new Blob([bytes]));
  try {
    return await loadSource(url);
  } finally {
    URL.revokeObjectURL(url);
  }
}

async function loadAssets(shapes: Shape[], asset: CaptureParts["asset"]): Promise<ReadonlyMap<string, HTMLImageElement>> {
  const images = new Map<string, HTMLImageElement>();
  if (!asset) return images;
  const names = new Set(shapes.flatMap((shape) => (shape.type === "image" ? [shape.src] : [])));
  await Promise.all(
    [...names].map(async (name) => {
      const image = await asset(name).then(loadImage).catch(() => null);
      if (image) images.set(name, image);
    }),
  );
  return images;
}

const HIDDEN_FRAME_MS = 100;

function nextFrame(): Promise<void> {
  return new Promise((resolve) => {
    requestAnimationFrame(() => resolve());
    setTimeout(resolve, HIDDEN_FRAME_MS);
  });
}

export async function renderCapture(png: ArrayBuffer, annotations: unknown, parts: CaptureParts = {}): Promise<Uint8Array> {
  const doc = parseAnnotations(annotations);
  if (parts.whole) requireEveryEdit(annotations, doc);
  const original = await loadImage(png);
  if (doc.cuts) doc.cuts = validCuts(original, doc.cuts);
  const image = joinedImage(original, doc.cuts);
  const size = joinedSize({ width: original.naturalWidth || original.width, height: original.naturalHeight || original.height }, doc.cuts);
  if (doc.crop) doc.crop = cropInside(doc.crop, docCanvas(size, doc));
  const plan = renderPlan(doc, size, parts.scaleFactor);
  const fill = plan.backdropImage ? await backdropImage(plan.backdropImage).then(loadImage, () => null) : null;
  const captured = parts.pointer ?? null;
  const pointer = pointerState(doc, captured, parts.showPointer === true);
  const pointerSource = captured && pointer?.shown ? pointerImageSource(captured, pointer, plan.captureScale) : null;
  const [stampImages, assets, pointerImage] = await Promise.all([
    loadStampImages(doc.shapes),
    loadAssets(doc.shapes, parts.asset),
    pointerSource ? loadSource(pointerSource).catch(() => null) : null,
  ]);
  if (parts.whole && doc.shapes.some((shape) => shape.type === "image" && !assets.has(shape.src))) {
    throw new Error("an image added to it is missing");
  }
  const borders = plan.measureBorders ? measureBorders(image, plan.crop, size, plan.orientation) : null;
  const shown = plan.blurredFill && plan.oriented ? (orientedCanvas(image, { x: 0, y: 0, ...size }, size, plan.orientation) ?? image) : image;
  const badges = stepNumbers(doc.shapes);
  const spotlights = doc.shapes.filter((shape) => shape.type === "spotlight");
  const dim = spotlightDim({ x: 0, y: 0, ...size }, spotlights);

  const host = document.createElement("div");
  host.setAttribute("aria-hidden", "true");
  host.style.position = "fixed";
  host.style.left = "-100000px";
  host.style.top = "0";
  host.style.pointerEvents = "none";
  document.body.appendChild(host);
  const root = createRoot(host);
  let layer: Konva.Layer | null = null;
  try {
    flushSync(() =>
      root.render(
        <Stage width={plan.stage.width} height={plan.stage.height} x={plan.view.x} y={plan.view.y} listening={false}>
          <Layer
            ref={(node) => {
              layer = node;
            }}
          >
            <Group {...groupTransform(size, plan.orientation)}>
              <Group name={ROUNDED}>
                <KonvaImage name="capture" image={image} />
              </Group>
              {captured && pointer && pointerImage && (
                <KonvaImage name="captured-pointer" image={pointerImage} {...pointerBox(pointerSprite(captured, pointer, plan.captureScale), pointer)} />
              )}
              {spotlights.length > 0 && (
                <Group name={ROUNDED}>
                  <SpotlightDim dim={dim} />
                </Group>
              )}
              {doc.shapes.map((shape) => (
                <ShapeNode
                  key={shape.id}
                  shape={shape}
                  stampImages={stampImages}
                  assets={assets}
                  image={image}
                  step={badges.get(shape.id)}
                  dim={dim}
                  editable={false}
                  orientation={plan.oriented ? plan.orientation : undefined}
                  onSelect={noop}
                  onChange={noop}
                  onEditText={noop}
                />
              ))}
            </Group>
          </Layer>
        </Stage>,
      ),
    );
    await nextFrame();
    const drawn = layer as Konva.Layer | null;
    if (!drawn) throw new Error("could not draw the capture");
    drawn.draw();
    return await flatten(drawn, doc, size, "png", {
      scale: plan.captureScale,
      capture: { image: shown, area: shown === image ? plan.blurArea : plan.shownBlurArea },
      image: fill,
      borders,
      seeThrough: hasCutGaps(doc.cuts),
      canvas: plan.canvas,
      picture: plan.picture,
    });
  } finally {
    root.unmount();
    host.remove();
  }
}
