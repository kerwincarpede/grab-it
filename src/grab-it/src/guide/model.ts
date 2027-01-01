import type { GuideStepInfo_Serialize } from "../app/bindings";
import type { Annotations, Shape } from "../editor/model";
import type { CaptureParts } from "../editor/renderCapture";
import { parseAnnotations } from "../editor/sidecar";

export interface GuideStep {
  capture: string;
  description: string;
  annotations: Annotations;
  parts?: Omit<CaptureParts, "asset">;
  exists: boolean;
  problem: string | null;
}

export const EXPORT_FORMATS = [
  { format: "markdown", label: "Markdown", extension: "md" },
  { format: "html", label: "HTML", extension: "html" },
  { format: "docx", label: "Word document", extension: "docx" },
  { format: "pptx", label: "PowerPoint deck", extension: "pptx" },
] as const;

export type GuideFormat = (typeof EXPORT_FORMATS)[number]["format"];

export function readStep({ capture, description, exists, saved, error }: GuideStepInfo_Serialize): GuideStep {
  const step = { capture, description, exists };
  try {
    if (error) throw new Error(error);
    const { annotations, scaleFactor, pointer, showPointer } = saved ?? {};
    const problem = exists ? null : "Capture not found";
    return { ...step, annotations: parseAnnotations(annotations), parts: { scaleFactor, pointer, showPointer }, problem };
  } catch {
    return { ...step, annotations: parseAnnotations(null), problem: "Could not read this step's edits" };
  }
}

export function withoutPictures(numbers: readonly number[]): string {
  if (numbers.length === 0) return "";
  return ` ${numbers.length === 1 ? "Step" : "Steps"} without a picture: ${numbers.join(", ")}.`;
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

const drawnFrom = ({ annotations, parts, exists, problem }: GuideStep) => JSON.stringify([annotations, parts, exists, problem]);

export function mergeEdits(steps: readonly GuideStep[], arrived: readonly GuideStepInfo_Serialize[]): GuideStep[] {
  const latest = new Map(arrived.map((step) => [step.capture, step]));
  const shown = new Set(steps.map((step) => step.capture));
  const renamed = (index: number) => (arrived.length === steps.length && !shown.has(arrived[index].capture) ? arrived[index] : undefined);
  return steps.map((step, index) => {
    const found = latest.get(step.capture) ?? renamed(index);
    if (!found) return step;
    const { annotations, parts, exists, problem } = readStep(found);
    const next = { ...step, annotations, parts, exists, problem };
    return drawnFrom(next) === drawnFrom(step) ? step : next;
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
