import type { Annotations, Shape } from "../editor/model";
import { parseAnnotations } from "../editor/sidecar";

export interface GuideStep {
  capture: string;
  description: string;
  annotations: Annotations;
  exists: boolean;
}

export const EXPORT_FORMATS = [
  { format: "markdown", label: "Markdown", extension: "md" },
  { format: "html", label: "HTML", extension: "html" },
  { format: "docx", label: "Word document", extension: "docx" },
  { format: "pptx", label: "PowerPoint deck", extension: "pptx" },
] as const;

export type GuideFormat = (typeof EXPORT_FORMATS)[number]["format"];

export function readAnnotations(value: unknown): Annotations {
  try {
    return parseAnnotations(value);
  } catch {
    return parseAnnotations(null);
  }
}

export function moveStep<T>(steps: readonly T[], from: number, to: number): T[] {
  const next = [...steps];
  if (from < 0 || from >= steps.length || to < 0 || to >= steps.length || from === to) return next;
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved);
  return next;
}

export function removeStep<T>(steps: readonly T[], index: number): T[] {
  return steps.filter((_, at) => at !== index);
}

export function insertStep<T>(steps: readonly T[], index: number, step: T): T[] {
  const next = [...steps];
  next.splice(Math.min(Math.max(index, 0), next.length), 0, step);
  return next;
}

export function numbered(annotations: Annotations, number: number): Annotations {
  let changed = false;
  const shapes = annotations.shapes.map((shape): Shape => {
    if (shape.type !== "step" || shape.number === undefined || shape.number === number) return shape;
    changed = true;
    return { ...shape, number };
  });
  return changed ? { ...annotations, shapes } : annotations;
}

export function savedSteps(steps: readonly GuideStep[]): { capture: string; description: string }[] {
  return steps.map(({ capture, description }) => ({ capture, description: description.trim() }));
}

export function mergeDescriptions(
  steps: readonly GuideStep[],
  arrived: readonly { capture: string; description: string }[],
  edited: ReadonlySet<string>,
): GuideStep[] {
  const latest = new Map(arrived.map((step) => [step.capture, step.description]));
  return steps.map((step) => {
    const description = latest.get(step.capture);
    return description === undefined || edited.has(step.capture) || description === step.description ? step : { ...step, description };
  });
}

export function toBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let at = 0; at < bytes.length; at += chunk) {
    binary += String.fromCharCode(...bytes.subarray(at, at + chunk));
  }
  return btoa(binary);
}

export function exportName(title: string, format: GuideFormat): string {
  const extension = EXPORT_FORMATS.find((entry) => entry.format === format)?.extension ?? "md";
  return `${title || "Grab-it Guide"}.${extension}`;
}
