import { useEffect, useRef } from "react";

const open: (() => void)[] = [];

function closeInnermost(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  event.preventDefault();
  event.stopImmediatePropagation();
  open[open.length - 1]?.();
}

export function useEscape(active: boolean, close: () => void) {
  const latest = useRef(close);
  useEffect(() => {
    latest.current = close;
  });
  useEffect(() => {
    if (!active) return;
    const entry = () => latest.current();
    if (open.length === 0) window.addEventListener("keydown", closeInnermost, true);
    open.push(entry);
    return () => {
      open.splice(open.indexOf(entry), 1);
      if (open.length === 0) window.removeEventListener("keydown", closeInnermost, true);
    };
  }, [active]);
}
