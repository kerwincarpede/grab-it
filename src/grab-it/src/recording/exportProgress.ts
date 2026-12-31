import type { ExportProgress } from "./api";

const FRAMES_SHARE = { mp4: 0.95, gif: 0.6 };
const SETTLE_MS = 2000;
const MIN_SHARE = 0.03;

export type ExportFormat = keyof typeof FRAMES_SHARE;

export interface ExportStart {
  atMs: number;
  share: number;
}

export function exportShare({ stage, done, total }: ExportProgress, format: ExportFormat): number {
  const part = total > 0 ? Math.min(1, done / total) : 0;
  const frames = FRAMES_SHARE[format];
  return stage === "frames" ? part * frames : frames + part * (1 - frames);
}

export function timeLeftMs(start: ExportStart | null, nowMs: number, share: number): number | null {
  if (!start) return null;
  const spent = nowMs - start.atMs;
  const covered = share - start.share;
  if (spent < SETTLE_MS || covered < MIN_SHARE || share >= 1) return null;
  return (spent / covered) * (1 - share);
}

export function timeLeftText(leftMs: number | null): string | null {
  if (leftMs === null) return null;
  const seconds = Math.ceil(leftMs / 1000);
  if (seconds <= 5) return "A few seconds left";
  if (seconds < 60) return `About ${Math.ceil(seconds / 5) * 5} s left`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `About ${minutes} min left`;
  const hours = Math.floor(minutes / 60);
  return minutes % 60 === 0 ? `About ${hours} h left` : `About ${hours} h ${minutes % 60} min left`;
}

export function stageText(stage: ExportProgress["stage"]): string {
  switch (stage) {
    case "sound":
      return "Adding sound…";
    case "gif":
      return "Writing the GIF…";
    default:
      return "Exporting…";
  }
}
