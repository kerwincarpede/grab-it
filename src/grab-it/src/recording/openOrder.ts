import { isGap, type Clip } from "./clips";

export function opened(sources: readonly string[], shown: string, isReady: (source: string) => boolean): string[] {
  const next = isReady(shown) ? sources.find((source) => !isReady(source)) : shown;
  return sources.filter((source) => source === shown || source === next || isReady(source));
}

export function nextStart(clips: readonly Clip[], index: number, source: string): number | null {
  const next = clips.find((clip, i) => i > index && !isGap(clip) && clip.source === source);
  return next ? next.startMs : null;
}
