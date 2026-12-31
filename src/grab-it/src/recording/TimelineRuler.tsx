import { memo } from "react";
import { rulerTicks } from "./ruler";

interface TimelineRulerProps {
  startMs: number;
  endMs: number;
  width: number;
  keptStartMs: number;
  keptEndMs: number;
  durationMs: number;
}

function TimelineRuler({ startMs, endMs, width, keptStartMs, keptEndMs, durationMs }: TimelineRulerProps) {
  const ticks = rulerTicks({ startMs, endMs, width }, { startMs: keptStartMs, endMs: keptEndMs }, durationMs);
  return (
    <div className="ruler-ticks" aria-hidden="true" data-testid="ruler-ticks">
      {ticks.map((tick) => (
        <span key={tick.ms} className="ruler-tick" data-major={tick.label === null ? undefined : "true"} style={{ left: `${(tick.ms / durationMs) * 100}%` }}>
          {tick.label}
        </span>
      ))}
    </div>
  );
}

export default memo(TimelineRuler);
