import { useEffect, useLayoutEffect, useState, type CSSProperties } from "react";
import "./recordframe.css";
import { barStatus, countdownLeft, onBarStatus, type BarStatus } from "../recordbar/api";
import { frameOptions, type FrameOptions } from "./api";

const TICK_MS = 100;
const BRACKET = 3;
const CORNERS = ["top-left", "top-right", "bottom-left", "bottom-right"] as const;

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function useBarStatus(listening: boolean): BarStatus | null {
  const [status, setStatus] = useState<BarStatus | null>(null);
  useEffect(() => {
    if (!listening) return;
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    onBarStatus((next) => {
      if (!cancelled) setStatus(next);
    })
      .then((stop) => {
        if (cancelled) {
          stop();
          return;
        }
        unlisten = stop;
        return barStatus().then((loaded) => {
          if (!cancelled && loaded) setStatus(loaded);
        });
      })
      .catch((err: unknown) => console.error(`Grab-it: ${errorText(err)}`));
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [listening]);
  return status;
}

function useNow(ticking: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!ticking) return;
    const timer = window.setInterval(() => setNow(Date.now()), TICK_MS);
    return () => window.clearInterval(timer);
  }, [ticking]);
  return now;
}

interface RecordFrameProps {
  options?: FrameOptions;
  status?: BarStatus | null;
}

function RecordFrame({ options = frameOptions(window.location.hash), status: given }: RecordFrameProps) {
  const live = useBarStatus(given === undefined);
  const status = given === undefined ? live : given;
  const { shape, margin } = options;
  const endsAt = status?.phase === "countdown" ? status.countdownEndsAt : null;
  const now = useNow(endsAt !== null);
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
