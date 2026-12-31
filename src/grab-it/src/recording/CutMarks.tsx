import { clipStarts, isGap, type Clip } from "./clips";
import { formatTime } from "./edits";
import type { ShownCut } from "./suggestions";

interface CutMarksProps {
  clips: Clip[];
  durationMs: number;
  offsetMs: number;
  cuts: readonly ShownCut[];
  focusedId: string | null;
  onFocus: (id: string) => void;
}

export default function CutMarks({ clips, durationMs, offsetMs, cuts, focusedId, onFocus }: CutMarksProps) {
  if (cuts.length === 0 || durationMs <= 0) return null;
  const starts = clipStarts(clips);
  return cuts.map((cut) => {
    const index = clips.findIndex((clip) => clip.id === cut.clipId && !isGap(clip) && cut.startMs >= clip.startMs && cut.endMs <= clip.endMs);
    if (index < 0) return null;
    const startMs = starts[index] + cut.startMs - clips[index].startMs;
    const lengthMs = cut.endMs - cut.startMs;
    const label = `Proposed cut ${formatTime(startMs)}–${formatTime(startMs + lengthMs)}${cut.chosen ? "" : ", not ticked"}`;
    return (
      <button
        key={cut.id}
        type="button"
        className="clip-cut"
        tabIndex={-1}
        aria-label={label}
        title={`Cut ${formatTime(startMs)}–${formatTime(startMs + lengthMs)}`}
        data-chosen={cut.chosen ? "true" : "false"}
        data-focus={cut.id === focusedId ? "true" : undefined}
        style={{ left: `${((startMs + offsetMs) / durationMs) * 100}%`, width: `${(lengthMs / durationMs) * 100}%` }}
        onPointerDown={(event) => event.stopPropagation()}
        onClick={() => onFocus(cut.id)}
      />
    );
  });
}
