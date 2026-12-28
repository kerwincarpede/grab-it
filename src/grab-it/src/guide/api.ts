import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { chooseExportFile } from "../app/exportDialog";
import { commands, type ExportStep, type GuideInfo_Serialize, type GuideStep } from "../app/bindings";
import { EXPORT_FORMATS, exportName, type GuideFormat } from "./model";

export type GuideInfo = GuideInfo_Serialize;

export type { ExportStep };

export function guideInfo(): Promise<GuideInfo> {
  return commands.guideInfo();
}

export function guideImage(capture: string): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("guide_image", { capture });
}

export function guideAsset(capture: string, name: string): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("guide_asset_image", { capture, name });
}

export async function saveGuide(steps: GuideStep[]): Promise<void> {
  await commands.guideSave(steps);
}

export async function openInEditor(capture: string): Promise<void> {
  await commands.guideOpenEditor(capture);
}

export async function exportGuide(format: GuideFormat, path: string, steps: ExportStep[]): Promise<void> {
  await commands.guideExport(format, path, steps);
}

export async function copyGuide(steps: ExportStep[]): Promise<void> {
  await commands.guideCopy(steps);
}

export function onGuideChanged(handler: () => void): Promise<UnlistenFn> {
  return listen("guide-changed", () => handler());
}

export async function chooseExportPath(title: string, format: GuideFormat): Promise<string | null> {
  const entry = EXPORT_FORMATS.find((candidate) => candidate.format === format);
  return chooseExportFile(exportName(title, format), {
    title: "Export guide",
    filters: entry ? [{ name: entry.label, extensions: [entry.extension] }] : [],
  });
}
