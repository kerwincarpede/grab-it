import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { FOLDS, nextFold } from "./barLayout";

const watchWidth = (changed: () => void) => {
  window.addEventListener("resize", changed);
  return () => window.removeEventListener("resize", changed);
};
const windowWidth = () => window.innerWidth;

export function useWindowWidth(): number {
  return useSyncExternalStore(watchWidth, windowWidth);
}

export function useFold(key: string) {
  const slot = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const [fitted, setFitted] = useState<{ key: string; fold: number }>({ key, fold: FOLDS.none });
  const fold = fitted.key === key ? fitted.fold : FOLDS.none;
  useLayoutEffect(() => {
    if (!slot.current || !content.current) return;
    const next = nextFold(fold, content.current.offsetWidth, slot.current.clientWidth);
    if (next !== fold) setFitted({ key, fold: next });
  }, [key, fold]);
  return { slot, content, fold };
}
