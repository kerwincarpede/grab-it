import { useState } from "react";

export function useCountdownTotal(ends: number | null, left: number): number {
  const [seen, setSeen] = useState({ ends, total: left });
  if (seen.ends !== ends || left > seen.total) {
    const next = { ends, total: seen.ends !== ends ? left : Math.max(seen.total, left) };
    setSeen(next);
    return next.total;
  }
  return seen.total;
}

export function isBareKey(event: KeyboardEvent): boolean {
  const target = event.target as HTMLElement | null;
  return !target?.closest?.("button, input, select, textarea");
}
