import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands, type HubActivity, type HubMonitor } from "../app/bindings";

export type { HubActivity, HubMonitor } from "../app/bindings";

export const HUB_ACTIVITY_EVENT = "hub-activity";

export const IDLE: HubActivity = { recording: false, steps: false };

export function hubActivity(): Promise<HubActivity> {
  return commands.hubActivity();
}

export function onHubActivity(handler: (activity: HubActivity) => void): Promise<UnlistenFn> {
  return listen<HubActivity>(HUB_ACTIVITY_EVENT, (event) => handler(event.payload));
}

export function hubMonitors(): Promise<HubMonitor[]> {
  return commands.hubMonitors();
}

export function hideHub(): Promise<void> {
  return commands.hubHide();
}

export function quitApp(): Promise<void> {
  return commands.hubQuit();
}
