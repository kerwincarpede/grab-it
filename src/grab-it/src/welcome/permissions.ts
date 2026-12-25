import { commands, type Permission, type PermissionStatus } from "../app/bindings";

export type { Access, Permission, PermissionStatus } from "../app/bindings";

export const PERMISSIONS: readonly Permission[] = ["screenRecording", "inputMonitoring", "microphone", "camera"];

export const NEEDS_RESTART: readonly Permission[] = ["screenRecording", "inputMonitoring"];

export function permissionsMissing(status: PermissionStatus | null | undefined): boolean {
  if (!status) return false;
  return status.screenRecording !== "allowed" || PERMISSIONS.some((permission) => status[permission] === "notAsked");
}

export function permissionStatus(): Promise<PermissionStatus | null> {
  return commands.permissionStatus();
}

export function requestAllPermissions(): Promise<PermissionStatus | null> {
  return commands.permissionRequestAll();
}

export async function primeScreenCapture(): Promise<void> {
  await commands.permissionPrimeCapture();
}

export function finishPermissions(): Promise<void> {
  return commands.permissionFinish();
}

export function restartForPermissions(): Promise<void> {
  return commands.permissionRestart();
}

export async function openPermissionSettings(permission: Permission): Promise<void> {
  await commands.permissionOpenSettings(permission);
}
