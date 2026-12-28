import { renderCapture } from "../editor/renderCapture";
import { guideAsset, guideImage } from "./api";
import { numbered, type GuideStep } from "./model";

export type Picture = { png: Uint8Array } | { problem: string };

export type PictureOf = Pick<GuideStep, "capture" | "annotations" | "parts" | "problem">;

async function drawStep({ capture, annotations, parts, problem }: PictureOf, number: number): Promise<Picture> {
  if (problem) return { problem };
  try {
    const asset = (name: string) => guideAsset(capture, name);
    return { png: await renderCapture(await guideImage(capture), numbered(annotations, number), { ...parts, asset }) };
  } catch {
    return { problem: "Could not open this capture" };
  }
}

export function pictureStore(): (step: PictureOf, number: number) => Promise<Picture> {
  const kept = new Map<string, { number: number; annotations: PictureOf["annotations"]; picture: Promise<Picture> }>();
  return (step, number) => {
    const last = kept.get(step.capture);
    if (last && last.number === number && last.annotations === step.annotations) return last.picture;
    const picture = drawStep(step, number);
    kept.set(step.capture, { number, annotations: step.annotations, picture });
    return picture;
  };
}
