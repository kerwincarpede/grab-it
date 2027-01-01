import { useEffect, useRef } from "react";
import { flushSync } from "react-dom";
import { isComposing } from "./composing";
import { topDialog } from "./isolate";

const open: (() => void)[] = [];

function closeInnermost(event: KeyboardEvent) {
  if (event.key !== "Escape" || isComposing(event) || topDialog()) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  open[open.length - 1]?.();
}

export function closeToOpener(root: HTMLElement | null, close: () => void) {
  const opener = root?.contains(document.activeElement) ? (root.querySelector<HTMLElement>('[aria-expanded="true"]') ?? root.querySelector("button")) : null;
  flushSync(close);
  opener?.focus();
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
