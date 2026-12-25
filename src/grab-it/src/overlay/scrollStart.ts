export interface Blocker {
  top: number;
  bottom: number;
  left: number;
  right: number;
}

export const START_LABEL_HALF = 12;
export const START_LABEL_WIDTH = 150;
const GAP = 4;

export function startLabelY(
  edge: number,
  left: number,
  blockers: readonly Blocker[],
): { y: number; inside: boolean } {
  let y = Math.max(edge, START_LABEL_HALF);
  const right = left + START_LABEL_WIDTH;
  for (const band of [...blockers].sort((a, b) => a.top - b.top)) {
    const across = band.left < right && band.right > left;
    const down = band.top < y + START_LABEL_HALF && band.bottom > y - START_LABEL_HALF;
    if (across && down) y = band.bottom + START_LABEL_HALF + GAP;
  }
  return { y, inside: y > edge };
}
