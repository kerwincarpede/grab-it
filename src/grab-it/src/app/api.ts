import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { SettingsSection } from "../settings/api";
import { commands } from "./bindings";

export type MainView = "library" | "settings" | "ai-settings" | "welcome" | "updates";

const VIEWS: readonly MainView[] = ["library", "settings", "ai-settings", "welcome", "updates"];

export const MAIN_NAVIGATE_EVENT = "main-navigate";

export function viewFromHash(hash: string): MainView {
  const view = hash.replace(/^#\/?/, "").split(/[?/]/)[1];
  return VIEWS.find((known) => known === view) ?? "library";
}

export function onNavigate(handler: (view: MainView) => void): Promise<UnlistenFn> {
  return listen<string>(MAIN_NAVIGATE_EVENT, (event) => {
    const view = VIEWS.find((known) => known === event.payload);
    if (view) handler(view);
  });
}

export const SAVE_EDITS_EVENT = "save-edits";

export async function onSaveRequest(handler: (request: number) => void): Promise<UnlistenFn> {
  return getCurrentWindow().listen<number>(SAVE_EDITS_EVENT, ({ payload }) => handler(payload));
}

export function answerSave(request: number, saved: boolean): Promise<void> {
  return commands.editsSaved(request, saved).then(() => undefined);
}

export type CaptureKind = "allInOne" | "region" | "window" | "screen" | "monitor" | "repeat" | "record" | "text" | "colour" | "steps" | "scroll";

export type BindingLabels = Partial<Record<CaptureKind | "library" | "recordPause" | "recordStop", string>>;

export function effectiveHotkeys(): Promise<BindingLabels> {
  return commands.effectiveHotkeys();
}

export function hotkeyProblems(): Promise<string[]> {
  return commands.hotkeyProblems();
}

export function onEffectiveHotkeys(handler: (labels: BindingLabels) => void): Promise<UnlistenFn> {
  return listen<BindingLabels>("effective-hotkeys-changed", ({ payload }) => handler(payload));
}

export function startCapture(kind: CaptureKind, options: { delaySeconds?: number; monitor?: number } = {}): Promise<void> {
  return commands.hubCapture(kind, options.delaySeconds ?? null, options.monitor ?? null).then(() => undefined);
}

export function openMain(view: MainView): Promise<void> {
  return commands.hubOpen(view).then(() => undefined);
}

export function checkForUpdates(): Promise<void> {
  return commands.hubCheckUpdates();
}

export type Place = { view: "library"; app: string } | { view: "settings"; section: SettingsSection } | { view: "welcome" };

export function printScreenConflict(): Promise<boolean> {
  return commands.printscreenConflict();
}

export function fixPrintScreen(): Promise<boolean> {
  return commands.printscreenFix();
}

export async function openPrintScreenSettings(): Promise<void> {
  await commands.printscreenOpenSettings();
}
