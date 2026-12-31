import { useEffect, useRef, useState, type MouseEvent } from "react";

const TIP_DELAY_MS = 450;
const LEAVE_GRACE_MS = 250;

export interface ShownTip {
  id: string;
  at: number;
}

function underPointer(event: MouseEvent): Element | null {
  const x = event.screenX - window.screenX;
  const y = event.screenY - window.screenY;
  const windowMoved = Math.abs(x - event.clientX) > 1 || Math.abs(y - event.clientY) > 1;
  return (windowMoved ? document.elementFromPoint?.(x, y) : null) ?? (event.target as Element);
}

export function useTip(onShow: () => void) {
  const [tip, setTip] = useState<ShownTip | null>(null);
  const over = useRef<string | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const leaving = useRef<number | undefined>(undefined);

  function stopTimers() {
    window.clearTimeout(timer.current);
    window.clearTimeout(leaving.current);
  }

  useEffect(() => stopTimers, []);

  function hide() {
    stopTimers();
    over.current = null;
    setTip(null);
  }

  function leave() {
    if (!tip) return hide();
    window.clearTimeout(leaving.current);
    leaving.current = window.setTimeout(hide, LEAVE_GRACE_MS);
  }

  function follow(event: MouseEvent) {
    const pointed = underPointer(event);
    if (!pointed?.closest(".recordbar-pill")) return leave();
    window.clearTimeout(leaving.current);
    const target = pointed.closest<HTMLElement>("[data-tip]");
    const id = target?.dataset.tip ?? null;
    if (id === over.current) return;
    hide();
    if (!target || !id) return;
    over.current = id;
    timer.current = window.setTimeout(() => {
      onShow();
      setTip({ id, at: target.offsetLeft + target.offsetWidth / 2 });
    }, TIP_DELAY_MS);
  }

  return { tip, follow, leave, hide };
}
