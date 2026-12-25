import { dirname, join } from "@tauri-apps/api/path";
import { save, type SaveDialogOptions } from "@tauri-apps/plugin-dialog";
import { getSettings, setLastExportFolder } from "../settings/api";

export async function chooseExportFile(name: string, options: Omit<SaveDialogOptions, "defaultPath">): Promise<string | null> {
  const { lastExportFolder, saveFolder } = await getSettings();
  const defaultPath = await join(lastExportFolder ?? saveFolder, name);
  const chosen = await save({ ...options, defaultPath });
  if (chosen) {
    try {
      await setLastExportFolder(await dirname(chosen));
    } catch (error) {
      console.warn("Could not remember the export folder", error);
    }
  }
  return chosen;
}
