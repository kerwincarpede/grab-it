import { useLayoutEffect, type CSSProperties } from "react";
import "./recordframe.css";
import { countdownLeft, type BarStatus } from "../recordbar/api";
import { useBarStatus } from "../recordbar/useBarStatus";
import { frameOptions, type FrameOptions } from "./api";

const BRACKET = 3;
const CORNERS = ["top-left", "top-right", "bottom-left", "bottom-right"] as const;

interface RecordFrameProps {
  options?: FrameOptions;
  status?: BarStatus | null;
}

function RecordFrame({ options = frameOptions(window.location.hash), status: given }: RecordFrameProps) {
  const { status, now } = useBarStatus(given);
  const { shape, margin } = options;
  const endsAt = status?.phase === "countdown" ? status.countdownEndsAt : null;
  const count = status && endsAt !== null && now < endsAt ? countdownLeft(status, now) : null;
  const brackets = shape !== "screen" || options.protected || count !== null;
  const rounded = shape === "window" && options.protected;

  useLayoutEffect(() => {
    document.documentElement.classList.add("recordframe-clear");
    return () => document.documentElement.classList.remove("recordframe-clear");
  }, []);

  const style = {
    "--rf-margin": `${margin}px`,
    "--rf-bracket-at": `${shape === "screen" ? 0 : Math.max(0, margin - BRACKET)}px`,
  } as CSSProperties;
  return (
    <main className="recordframe" data-testid="recordframe" data-shape={shape}
      data-rounded={rounded ? "true" : "false"}
      data-solid={options.solid ? "true" : "false"}
      style={style} aria-hidden="true">
      {shape !== "screen" && <div className="recordframe-edge" data-testid="recordframe-edge" />}
      {brackets &&
        CORNERS.map((corner) => <div key={corner} className="recordframe-corner" data-corner={corner} data-testid="recordframe-corner" />)}
      {count !== null && (
        <div className="recordframe-count" data-testid="recordframe-count">
          {count}
        </div>
      )}
    </main>
  );
}

export default RecordFrame;
