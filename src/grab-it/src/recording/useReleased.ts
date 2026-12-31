import { useCallback, useEffect, useRef } from "react";

const RELEASES = ["pointerup", "pointercancel", "blur"] as const;

export function useReleased(): () => Promise<void> {
  const held = useRef(false);
  const waiting = useRef<(() => void)[]>([]);
  useEffect(() => {
    const press = () => {
      held.current = true;
    };
    const release = () => {
      held.current = false;
      for (const go of waiting.current.splice(0)) go();
    };
    window.addEventListener("pointerdown", press, true);
    for (const type of RELEASES) window.addEventListener(type, release);
    return () => {
      window.removeEventListener("pointerdown", press, true);
      for (const type of RELEASES) window.removeEventListener(type, release);
    };
  }, []);
  return useCallback(() => (held.current ? new Promise<void>((resolve) => waiting.current.push(resolve)) : Promise.resolve()), []);
}
