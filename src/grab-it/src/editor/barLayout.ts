export interface BarLayout {
  extras: boolean;
  labels: boolean;
  exportLabel: boolean;
}

export const LABELS_FROM = 1180;
export const EXTRAS_FROM = 1560;
const EXPORT_LABEL_FROM = 760;

export function barLayout(width: number): BarLayout {
  return { extras: width >= EXTRAS_FROM, labels: width >= LABELS_FROM, exportLabel: width >= EXPORT_LABEL_FROM };
}

export const FOLDS = { none: 0, colours: 1, options: 2 } as const;

export function nextFold(fold: number, content: number, room: number): number {
  return content > room && fold < FOLDS.options ? fold + 1 : fold;
}
