import type Konva from "konva";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CapturedPointer } from "./api";
import { emptyAnnotations, type Annotations } from "./model";
import { renderCapture, type CaptureParts } from "./renderCapture";

interface Drawn {
  images: { name: string; box: { x: number; y: number; width: number; height: number } }[];
  stage: unknown;
  canvas: unknown;
  crop: unknown;
}

const drawn = vi.hoisted(() => ({ last: null as Drawn | null }));

vi.mock("./flatten", async (original) => ({
  ...(await original<typeof import("./flatten")>()),
  flatten: vi.fn(async (layer: Konva.Layer, doc: { crop?: unknown }, _size: unknown, _format: unknown, options: { canvas?: unknown }) => {
    drawn.last = {
      images: layer.find<Konva.Image>("Image").map((node) => ({
        name: node.name() || node.id(),
        box: node.getClientRect({ relativeTo: layer }),
      })),
      stage: layer.getStage().position(),
      canvas: options.canvas,
      crop: doc.crop,
    };
    return new Uint8Array([1]);
  }),
}));

const pointer: CapturedPointer = { image: "cG9pbnRlcg==", width: 16, height: 24, hotX: 2, hotY: 4, x: 50, y: 60 };
const withLogo: Annotations = {
  ...emptyAnnotations(),
  shapes: [{ id: "logo", type: "image", src: "logo.png", x: -40, y: 150, width: 100, height: 100 }],
};

async function render(doc: unknown, parts: CaptureParts = {}): Promise<Drawn> {
  await renderCapture(new ArrayBuffer(4), doc, { scaleFactor: 1, ...parts });
  if (!drawn.last) throw new Error("nothing was drawn");
  return drawn.last;
}

const names = (result: Drawn) => result.images.map((image) => image.name);

describe("renderCapture", () => {
  beforeEach(() => {
    drawn.last = null;
    vi.stubGlobal(
      "Image",
      class {
        constructor() {
          const image = document.createElement("img");
          Object.defineProperty(image, "naturalWidth", { value: 400 });
          Object.defineProperty(image, "naturalHeight", { value: 200 });
          Object.defineProperty(image, "src", { set: () => queueMicrotask(() => image.onload?.(new Event("load"))) });
          image.width = 400;
          image.height = 200;
          return image;
        }
      },
    );
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:capture");
    vi.spyOn(URL, "revokeObjectURL").mockReturnValue(undefined);
    const context = new Proxy({} as Record<PropertyKey, unknown>, {
      get: (target, key) => {
        if (key === "getImageData") return () => ({ data: new Uint8ClampedArray(400).fill(255) });
        return target[key] ?? (() => undefined);
      },
    });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(context as unknown as CanvasRenderingContext2D);
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("draws added images on a canvas grown to hold them", async () => {
    const asset = vi.fn(async () => new ArrayBuffer(4));
    const result = await render(withLogo, { asset });
    expect(asset).toHaveBeenCalledExactlyOnceWith("logo.png");
    expect(names(result)).toEqual(["capture", expect.stringContaining("annotation")]);
    expect(result.images[1].box).toEqual({ x: -40, y: 150, width: 100, height: 100 });
    expect(result.canvas).toEqual({ x: -40, y: 0, width: 440, height: 250 });
    expect(result.stage).toEqual({ x: 40, y: 0 });
  });

  it("leaves room for the annotations when the canvas is fitted to them", async () => {
    const past = { id: "r", type: "rect" as const, color: "#e5484d", strokeWidth: 4, x: -30, y: 10, width: 60, height: 40 };
    expect((await render({ ...emptyAnnotations(), shapes: [past] })).canvas).toEqual({ x: 0, y: 0, width: 400, height: 200 });
    const fitted = await render({ ...emptyAnnotations(), shapes: [past], fitCanvas: true });
    expect(fitted.canvas).toEqual({ x: -40, y: 0, width: 440, height: 200 });
    expect(fitted.stage).toEqual({ x: 40, y: 0 });
  });

  it("still draws the rest when an added image is missing", async () => {
    const result = await render(withLogo, { asset: () => Promise.reject(new Error("the added image is missing")) });
    expect(names(result)).toEqual(["capture"]);
  });

  it("gives no picture without an edit that may hide something, when asked for the whole", async () => {
    const asset = () => Promise.reject(new Error("gone"));
    await expect(render(withLogo, { asset, whole: true })).rejects.toThrow(/added to it is missing/);
    const newer = { ...emptyAnnotations(), shapes: [{ id: "x", type: "shroud", x: 0, y: 0, width: 9, height: 9 }] };
    await expect(render(newer, { whole: true })).rejects.toThrow(/not ones this version/);
    await expect(render({ ...emptyAnnotations(), crop: { x: "left" } }, { whole: true })).rejects.toThrow(/not ones this version/);
    await expect(render({ ...withLogo, crop: { x: 0, y: 0, width: 50, height: 50 } }, { asset: async () => new ArrayBuffer(4), whole: true })).resolves.toBeTruthy();
    expect(names(await render(newer))).toEqual(["capture"]);
  });

  it("draws in a hidden window, where no frame ever comes", async () => {
    vi.stubGlobal("requestAnimationFrame", () => 0);
    expect(names(await render(emptyAnnotations()))).toEqual(["capture"]);
  });

  it("holds a crop to the canvas, and drops one left over nothing", async () => {
    const crop = async (crop: Annotations["crop"]) => {
      await render({ ...emptyAnnotations(), crop });
      return drawn.last?.crop;
    };
    expect(await crop({ x: 350, y: 0, width: 100, height: 100 })).toEqual({ x: 350, y: 0, width: 50, height: 100 });
    expect(await crop({ x: 450, y: 0, width: 100, height: 100 })).toBeNull();
    const overLogo = { x: -40, y: 210, width: 60, height: 30 };
    expect((await render({ ...withLogo, crop: overLogo })).crop).toEqual(overLogo);
  });

  it("draws the pointer where the edits put it", async () => {
    const doc = { ...emptyAnnotations(), pointer: { shown: true, x: 100, y: 80, scale: 2 } };
    const result = await render(doc, { pointer });
    expect(names(result)).toEqual(["capture", "captured-pointer"]);
    expect(result.images[1].box).toEqual({ x: 96, y: 72, width: 32, height: 48 });
  });

  it("shows an unchanged pointer only when new captures show theirs", async () => {
    expect(names(await render(emptyAnnotations(), { pointer, showPointer: true }))).toEqual(["capture", "captured-pointer"]);
    expect(names(await render(emptyAnnotations(), { pointer, showPointer: false }))).toEqual(["capture"]);
    const hidden = { ...emptyAnnotations(), pointer: { shown: false, x: 1, y: 1, scale: 1 } };
    expect(names(await render(hidden, { pointer, showPointer: true }))).toEqual(["capture"]);
  });
});
