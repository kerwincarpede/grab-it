import { useLayoutEffect, type RefObject } from "react";

export const PANEL_MARGIN = 8;
const MIN_PANEL_HEIGHT = 96;

export interface PanelPlace {
  shift: number;
  maxHeight: number;
}

export function placePanel(
  panel: { left: number; top: number; width: number },
  anchorLeft: number,
  view: { width: number; height: number },
): PanelPlace {
  const furthest = view.width - PANEL_MARGIN - panel.width;
  const left = Math.max(PANEL_MARGIN, Math.min(anchorLeft, furthest));
  return {
    shift: Math.round(left - panel.left),
    maxHeight: Math.max(MIN_PANEL_HEIGHT, Math.floor(view.height - panel.top - PANEL_MARGIN)),
  };
}

export function usePanelPlace(ref: RefObject<HTMLElement | null>, floating = true) {
  useLayoutEffect(() => {
    const panel = ref.current;
    const anchor = panel?.parentElement;
    if (!floating || !panel || !anchor) return;
    const place = () => {
      panel.style.transform = "";
      const opener = [...anchor.querySelectorAll('button[aria-expanded="true"]')].find((button) => !panel.contains(button)) ?? anchor;
      const { shift, maxHeight } = placePanel(panel.getBoundingClientRect(), opener.getBoundingClientRect().left, {
        width: window.innerWidth,
        height: window.innerHeight,
      });
      panel.style.transform = shift === 0 ? "" : `translateX(${shift}px)`;
      panel.style.maxHeight = `${maxHeight}px`;
    };
    place();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(place);
    observer?.observe(anchor);
    window.addEventListener("resize", place);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", place);
    };
  }, [floating, ref]);
}
