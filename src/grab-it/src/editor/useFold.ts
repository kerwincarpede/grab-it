import { useLayoutEffect, useRef, useState } from "react";
import { FOLDS, nextFold } from "./barLayout";

export function useWindowWidth(): number {
  const [width, setWidth] = useState(() => window.innerWidth);
  useLayoutEffect(() => {
    const measure = () => setWidth(window.innerWidth);
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []);
  return width;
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
