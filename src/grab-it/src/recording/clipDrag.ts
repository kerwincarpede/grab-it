import type { TrackKind } from "./tracks";

export interface Lane {
  id: string;
  top: number;
}

export function laneAt(y: number, kind: TrackKind): Lane | null {
  for (const row of document.querySelectorAll<HTMLElement>(`.track-row[data-track-id][data-kind="${kind}"]`)) {
    const box = row.getBoundingClientRect();
    if (box.height > 0 && y >= box.top && y < box.bottom) return { id: row.dataset.trackId ?? "", top: box.top };
  }
  return null;
}
