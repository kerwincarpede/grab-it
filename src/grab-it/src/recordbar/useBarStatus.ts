import { useEffect, useState } from "react";
import { barStatus, onBarStatus, untilNextSecond, type BarStatus } from "./api";

export function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

interface Heard {
  status: BarStatus | null;
  at: number;
}

export function useBarStatus(given?: BarStatus | null): { status: BarStatus | null; now: number } {
  const listening = given === undefined;
  const [heard, setHeard] = useState<Heard>({ status: null, at: 0 });
  const [tick, setTick] = useState(() => Date.now());
  const status = listening ? heard.status : given;
  const now = Math.max(tick, heard.at);

  useEffect(() => {
    if (!listening) return;
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    const hear = (next: BarStatus) => {
      if (!cancelled) setHeard({ status: next, at: Date.now() });
    };
    onBarStatus(hear)
      .then((stop) => {
        if (cancelled) {
          stop();
          return;
        }
        unlisten = stop;
        return barStatus().then((loaded) => {
          if (loaded) hear(loaded);
        });
      })
      .catch((err: unknown) => console.error(`Grab-it: ${errorText(err)}`));
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [listening]);

  useEffect(() => {
    const wait = status && untilNextSecond(status, Date.now());
    if (wait === null) return;
    const timer = window.setTimeout(() => setTick(Date.now()), wait);
    return () => window.clearTimeout(timer);
  }, [status, now]);

  return { status, now };
}
