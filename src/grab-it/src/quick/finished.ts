import { copyImage, pinImage } from "../editor/api";
import { renderCapture } from "../editor/renderCapture";
import { quickAction, quickAsset, quickEdits, quickImage, type QuickAction } from "./api";

export type DrawnAction = Extract<QuickAction, "copy" | "pin">;

async function drawEdits(generation: number): Promise<Uint8Array | null> {
  const saved = await quickEdits(generation);
  if (!saved) return null;
  return renderCapture(await quickImage(generation), saved.annotations, {
    scaleFactor: saved.scaleFactor,
    pointer: saved.pointer,
    showPointer: saved.showPointer,
    asset: (name) => quickAsset(generation, name),
  });
}

export async function runFinished(action: DrawnAction, generation: number, wanted: () => boolean): Promise<void> {
  const png = await drawEdits(generation);
  if (!wanted()) return;
  if (!png) return quickAction(action, generation);
  if (action === "copy") return copyImage(png);
  await pinImage(png);
  await quickAction("close", generation);
}
