import { commands, type Changes_Serialize, type UpdateInfo_Serialize, type UpdateStatus_Serialize } from "./bindings";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export const UPDATE_STATUS_EVENT = "update-status";

export type UpdateChanges = Changes_Serialize;

export type UpdateInfo = UpdateInfo_Serialize;

export type UpdateStatus = UpdateStatus_Serialize;

export interface UpdateEvent {
  status: UpdateStatus;
  show: boolean;
}

export function updateStatus(): Promise<UpdateStatus> {
  return commands.updateStatus();
}

export function checkForUpdate(): Promise<void> {
  return commands.updateCheck();
}

export async function installUpdate(): Promise<void> {
  await commands.updateInstall();
}

export function updateLater(): Promise<void> {
  return commands.updateLater();
}

export function onUpdateStatus(handler: (event: UpdateEvent) => void): Promise<UnlistenFn> {
  return listen<UpdateEvent>(UPDATE_STATUS_EVENT, (event) => handler(event.payload));
}

export function pendingUpdate(status: UpdateStatus | null): UpdateInfo | null {
  if (!status) return null;
  if (status.state === "available" || status.state === "installing") return status.info;
  if (status.state === "failed") return status.info;
  return null;
}

export function currentVersion(status: UpdateStatus | null): string | null {
  if (!status) return null;
  return "info" in status && status.info ? status.info.current : "current" in status ? status.current : null;
}

export function releaseDay(date: string | null): string | null {
  if (!date) return null;
  const parsed = new Date(date);
  if (Number.isNaN(parsed.getTime())) return null;
  return parsed.toLocaleDateString(undefined, { day: "numeric", month: "long" });
}

export function progressLabel(downloaded: number, total: number | null): string {
  const mb = (bytes: number) => (bytes / 1_000_000).toFixed(1);
  return total ? `${mb(downloaded)} of ${mb(total)} MB` : `${mb(downloaded)} MB`;
}
