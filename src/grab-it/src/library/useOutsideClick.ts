import { useEffect, type RefObject } from "react";
import { closeToOpener, useEscape } from "../app/escape";

export function useOutsideClick(root: RefObject<HTMLElement | null>, open: boolean, close: () => void) {
  useEscape(open, () => closeToOpener(root.current, close));
  useEffect(() => {
    if (!open) return;
    const onDown = (event: MouseEvent) => {
      if (root.current && !root.current.contains(event.target as Node)) close();
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [root, open, close]);
}
