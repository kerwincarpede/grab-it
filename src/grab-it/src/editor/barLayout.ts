export interface BarLayout {
  extras: boolean;
  labels: boolean;
  exportLabel: boolean;
}

export const LABELS_FROM = 1180;
export const EXTRAS_FROM = 1630;
const EXPORT_LABEL_FROM = 760;

export function barLayout(width: number): BarLayout {
  return { extras: width >= EXTRAS_FROM, labels: width >= LABELS_FROM, exportLabel: width >= EXPORT_LABEL_FROM };
}

export interface Folded {
  colours: boolean;
  options: boolean;
}

export const FOLDS: Folded[] = [
  { colours: false, options: false },
  { colours: true, options: false },
  { colours: false, options: true },
  { colours: true, options: true },
];

export function nextFold(fold: number, content: number, room: number): number {
  return content > room && fold < FOLDS.length - 1 ? fold + 1 : fold;
}
