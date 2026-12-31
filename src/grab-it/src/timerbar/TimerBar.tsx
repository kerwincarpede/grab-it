import { useEffect, useLayoutEffect, useState, type MouseEvent } from "react";
import "./timerbar.css";
import { CloseIcon } from "../app/icons";
import { CountdownRing, Rolling } from "../recordbar/countdown";
import { isBareKey, useCountdownTotal } from "../recordbar/countdownState";
import { cancelTimer, endsFromHash, secondsLeft, startTimerNow } from "./api";

const TICK_MS = 250;

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function keepFocus(event: MouseEvent) {
  event.preventDefault();
}

function TimerBar() {
  const [ends] = useState(() => endsFromHash(window.location.hash));
  const [now, setNow] = useState(() => Date.now());
  const [ending, setEnding] = useState(false);
  const [hasKeys, setHasKeys] = useState(() => document.hasFocus());
  const left = secondsLeft(ends, now);
  const total = useCountdownTotal(ends, left);

  useLayoutEffect(() => {
    document.documentElement.classList.add("timerbar-clear");
    return () => document.documentElement.classList.remove("timerbar-clear");
  }, []);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), TICK_MS);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    const onFocus = () => setHasKeys(true);
    const onBlur = () => setHasKeys(false);
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  function end(action: () => Promise<void>) {
    if (ending) return;
    setEnding(true);
    action().catch((err: unknown) => {
      console.error(`Grab-it: ${errorText(err)}`);
      setEnding(false);
    });
  }

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (!isBareKey(event)) return;
      if (event.key === "Enter") end(startTimerNow);
      else if (event.key === "Escape") end(cancelTimer);
      else return;
      event.preventDefault();
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  return (
    <main className="timerbar">
      <div className="bar-pill timerbar-pill">
        <CountdownRing left={left} total={total} tone="capture" />
        <span className="bar-strong">Capturing in</span>
        <Rolling value={left} label="Seconds left" />
        <span className="timerbar-gap" aria-hidden="true" />
        <button
          type="button"
          className="bar-main"
          title="Skip the timer and capture now"
          aria-keyshortcuts={hasKeys ? "Enter" : undefined}
          disabled={ending}
          onMouseDown={keepFocus}
          onClick={() => end(startTimerNow)}
        >
          Start now
          {hasKeys && <kbd aria-hidden="true">↵</kbd>}
        </button>
        <button
          type="button"
          className="bar-tool timerbar-cancel"
          aria-label="Cancel"
          title="Cancel the capture"
          aria-keyshortcuts={hasKeys ? "Escape" : undefined}
          disabled={ending}
          onMouseDown={keepFocus}
          onClick={() => end(cancelTimer)}
        >
          <CloseIcon size={16} />
        </button>
      </div>
    </main>
  );
}

export default TimerBar;
