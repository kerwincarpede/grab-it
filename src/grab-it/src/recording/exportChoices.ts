import type { Backdrop } from "../editor/model";
import type { ExportFormat } from "./exportProgress";
import { MAX_EXPORT_SIDE, recordingLayout } from "./layout";

export const EXPORT_SIDES = [MAX_EXPORT_SIDE, 1280, 720] as const;
export const GIF_SIDE = 1280;
export const MAX_GIF_MS = 60_000;

export interface ExportChoice {
  format: ExportFormat;
  maxSide: number;
  width: number;
  height: number;
}

export function exportChoices(video: { width: number; height: number }, backdrop: Backdrop | null | undefined): ExportChoice[] {
  const sized = (format: ExportFormat, maxSide: number): ExportChoice => {
    const { width, height } = recordingLayout(video, backdrop, maxSide);
    return { format, maxSide, width, height };
  };
  const videos = EXPORT_SIDES.map((side) => sized("mp4", side)).filter(
    (choice, index, all) => index === 0 || choice.width !== all[index - 1].width || choice.height !== all[index - 1].height,
  );
  return [...videos, sized("gif", GIF_SIDE)];
}

export const fitsGif = (durationMs: number) => durationMs > 0 && durationMs <= MAX_GIF_MS;
