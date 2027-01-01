import { useEffect, useLayoutEffect, useState } from "react";
import "./stepsbar.css";
import { StopIcon } from "../app/icons";
import { onStepsTaken, stepsTaken, stopSteps, type StepsTally } from "./api";

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function StepsBar() {
  const [stopping, setStopping] = useState(false);
  const [tally, setTally] = useState<StepsTally>({ taken: 0, failed: 0 });
  const saved = tally.taken - tally.failed;

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    const count = (next: StepsTally) => {
      if (cancelled) return;
      setTally((current) => ({
        taken: Math.max(current.taken, next.taken),
        failed: Math.max(current.failed, next.failed),
      }));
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
        {tally.failed > 0 ? (
          <span className="stepsbar-label stepsbar-failed" role="alert">
            {tally.failed} not saved
          </span>
        ) : (
          <span className="stepsbar-label">Step capture</span>
        )}
        <span className="stepsbar-count" role="status">
          <span key={saved} data-taken={saved > 0 ? "true" : "false"}>
            {saved === 1 ? "1 step" : `${saved} steps`}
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
