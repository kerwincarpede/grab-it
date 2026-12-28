import { dirname, join } from "@tauri-apps/api/path";
import { getSettings, setLastExportFolder } from "../settings/api";
import { commands } from "./bindings";

export interface ExportDialogOptions {
  title?: string;
  filters?: { name: string; extensions: string[] }[];
}

export async function chooseExportFile(name: string, { title, filters = [] }: ExportDialogOptions): Promise<string | null> {
  const { lastExportFolder, saveFolder } = await getSettings();
  const defaultPath = await join(lastExportFolder ?? saveFolder, name);
  const chosen = await commands.chooseExportFile({ title: title ?? null, defaultPath, filters });
  if (chosen) {
    try {
      await setLastExportFolder(await dirname(chosen));
    } catch (error) {
      console.warn("Could not remember the export folder", error);
    }
  }
  return chosen;
}
