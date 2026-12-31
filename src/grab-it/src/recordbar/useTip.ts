import { useEffect, useRef, useState, type MouseEvent } from "react";

const TIP_DELAY_MS = 450;

export interface ShownTip {
  id: string;
  at: number;
}

export function useTip() {
  const [tip, setTip] = useState<ShownTip | null>(null);
  const over = useRef<string | null>(null);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  function hide() {
    window.clearTimeout(timer.current);
    over.current = null;
    setTip(null);
  }

  function follow(event: MouseEvent) {
    const target = (event.target as HTMLElement).closest<HTMLElement>("[data-tip]");
    const id = target?.dataset.tip ?? null;
    if (id === over.current) return;
    hide();
    if (!target || !id) return;
    over.current = id;
    timer.current = window.setTimeout(() => setTip({ id, at: target.offsetLeft + target.offsetWidth / 2 }), TIP_DELAY_MS);
  }

  return { tip, follow, hide };
}
