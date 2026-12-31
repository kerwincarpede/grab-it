import { useEffect, useLayoutEffect, useState } from "react";
import "./stepsbar.css";
import { StopIcon } from "../app/icons";
import { onStepsTaken, stepsTaken, stopSteps } from "./api";

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function StepsBar() {
  const [stopping, setStopping] = useState(false);
  const [taken, setTaken] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    const count = (steps: number) => {
      if (!cancelled) setTaken((current) => Math.max(current, steps));
    };
    onStepsTaken(count)
      .then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch(() => {
      })
      .finally(() => {
        stepsTaken()
          .then(count)
          .catch(() => {
          });
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useLayoutEffect(() => {
    document.documentElement.classList.add("stepsbar-clear");
    return () => document.documentElement.classList.remove("stepsbar-clear");
  }, []);

  function stop() {
    setStopping(true);
    stopSteps().catch((err: unknown) => {
      console.error(`Grab-it: ${errorText(err)}`);
      setStopping(false);
    });
  }

  return (
    <main className="stepsbar">
      <div className="stepsbar-pill">
        <span className="stepsbar-dot" aria-hidden="true" />
        <span className="stepsbar-label">Step capture</span>
        <span className="stepsbar-count" role="status">
          <span key={taken} data-taken={taken > 0 ? "true" : "false"}>
            {taken === 1 ? "1 step" : `${taken} steps`}
          </span>
        </span>
        <button type="button" className="stepsbar-stop" title="Stop and open the guide" disabled={stopping} onClick={stop}>
          <StopIcon size={13} />
          <span>Stop</span>
        </button>
      </div>
    </main>
  );
}

export default StepsBar;
