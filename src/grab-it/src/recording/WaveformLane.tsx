import { memo, useEffect, useMemo, useRef } from "react";
import type { AudioKind } from "./api";
import TimelineRow from "./TimelineRow";
import { BAR_PX, layoutLane, type LaneSegment, type LaneView, type PeaksState } from "./waveform";

interface WaveformLaneProps {
  kind: AudioKind;
  label: string;
  hint?: string;
  segments: LaneSegment[];
  peaksOf: (segment: LaneSegment) => PeaksState | undefined;
  view: LaneView;
  height: number;
}

const token = (element: Element, name: string, fallback: string) => getComputedStyle(element).getPropertyValue(name).trim() || fallback;

function WaveformLane({ kind, label, hint, segments, peaksOf, view, height }: WaveformLaneProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const { bars, spans } = useMemo(() => layoutLane(segments, peaksOf, view), [segments, peaksOf, view]);
  const states = useMemo(() => segments.map(peaksOf), [segments, peaksOf]);
  const failed = states.find((state) => state?.status === "failed");
  const loading = !failed && states.some((state) => state?.status !== "ready");
  const width = Math.max(0, Math.floor(view.width));

  useEffect(() => {
    const canvas = canvasRef.current;
    if (width <= 0) return;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    const scale = window.devicePixelRatio || 1;
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    ctx.clearRect(0, 0, width, height);
    ctx.fillStyle = token(canvas, "--ed-lane", "#1a1d23");
    for (const span of spans) ctx.fillRect(span.x, 0, span.width, height);
    const accent = token(canvas, "--ed-accent", "#4c8dff");
    const middle = height / 2;
    for (const bar of bars) {
      const tall = Math.max(1, bar.height * (height - 4));
      ctx.globalAlpha = bar.dim ? 0.35 : 1;
      ctx.fillStyle = accent;
      ctx.fillRect(bar.x, middle - tall / 2, BAR_PX - 1, tall);
    }
    ctx.globalAlpha = 1;
  }, [bars, spans, width, height]);

  const state = failed ? "failed" : loading ? "loading" : "ready";
  return (
    <TimelineRow
      className="waveform-row"
      role="group"
      aria-label={`${label} waveform`}
      data-testid={`waveform-${kind}`}
      data-state={state}
      style={{ height }}
      head={
        <span className="track-name waveform-label" title={hint}>
          {label}
        </span>
      }
    >
      <div className="waveform-view" style={{ width }}>
        <canvas ref={canvasRef} className="waveform-canvas" data-bars={bars.length} style={{ width, height }} />
        {failed?.status === "failed" ? (
          <span className="waveform-status" title={failed.error}>
            Waveform unavailable
          </span>
        ) : (
          loading && <span className="waveform-status waveform-placeholder">Reading sound…</span>
        )}
      </div>
    </TimelineRow>
  );
}

export default memo(WaveformLane);
