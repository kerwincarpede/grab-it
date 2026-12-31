import type { Backdrop } from "../editor/model";
import type { ExportFormat } from "./exportProgress";
import { MAX_EXPORT_SIDE, recordingLayout } from "./layout";

export const EXPORT_SIDES = [MAX_EXPORT_SIDE, 1280, 720] as const;
export const GIF_SIDES = [1280, 640] as const;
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
  const sizes = (format: ExportFormat, sides: readonly number[]) =>
    sides
      .map((side) => sized(format, side))
      .filter((choice, index, all) => index === 0 || choice.width !== all[index - 1].width || choice.height !== all[index - 1].height);
  return [...sizes("mp4", EXPORT_SIDES), ...sizes("gif", GIF_SIDES)];
}

export const fitsGif = (durationMs: number) => durationMs > 0 && durationMs <= MAX_GIF_MS;
