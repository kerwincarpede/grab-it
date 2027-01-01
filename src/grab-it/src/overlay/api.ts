import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { commands, type CaptureMode, type Intent, type OverlayInfo_Serialize, type OverlayWindow, type Selection } from "../app/bindings";
import { routeFromHash, routeHasFlag } from "../routes";
import type { Point } from "./geometry";

export type { CaptureMode };

export type { OverlayWindow };

export type OverlayIntent = Intent;

export type OverlayInfo = Omit<OverlayInfo_Serialize, "choice" | "barCentre"> & {
  choice: OverlayChoice | null;
  barCentre: Point | null;
};

export const START_EVENT = "overlay-start";

export function isInstantOverlay(hash: string = window.location.hash): boolean {
  return routeFromHash(hash) === "overlay" && routeHasFlag(hash, "instant");
}

export function isWindowsOverlay(hash: string = window.location.hash): boolean {
  return routeFromHash(hash) === "overlay" && routeHasFlag(hash, "windows");
}

export type { Selection };

export function overlayInfo(): Promise<OverlayInfo | null> {
  return commands.overlayInfo() as Promise<OverlayInfo | null>;
}

export function onOverlayStart(handler: () => void): Promise<() => void> {
  return listen(START_EVENT, () => handler());
}

export function overlayImage(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("overlay_image");
}

export function imageType(bytes: ArrayBuffer): string {
  const head = new Uint8Array(bytes, 0, Math.min(2, bytes.byteLength));
  return head[0] === 0x42 && head[1] === 0x4d ? "image/bmp" : "image/png";
}

export async function overlayReady(): Promise<void> {
  await commands.overlayReady();
}

export function onOverlayRevealed(handler: () => void): Promise<() => void> {
  return listen("overlay-revealed", () => handler());
}

export interface OverlayChoice {
  intent: OverlayIntent;
  mode: "region" | "window" | "screen";
  delaySeconds: number;
  scrollByHand?: boolean;
}

export async function finishOverlay(selection: Selection, choice?: OverlayChoice): Promise<void> {
  await commands.overlayFinish(selection, choice ?? null);
}

export const CHOICE_EVENT = "overlay-choice";

export async function chooseOverlay(choice: OverlayChoice): Promise<void> {
  await commands.overlayChoose(choice);
}

export function onOverlayChoice(handler: (choice: OverlayChoice) => void): Promise<() => void> {
  return listen<OverlayChoice>(CHOICE_EVENT, (event) => handler(event.payload));
}

export const HOLD_EVENT = "overlay-hold";

export async function holdOverlay(held: boolean): Promise<void> {
  await commands.overlayHold(held);
}

export function onOverlayHold(handler: () => void): Promise<() => void> {
  return listen(HOLD_EVENT, () => handler());
}

export function overlayHeldElsewhere(): Promise<boolean> {
  return commands.overlayHeldElsewhere();
}

export const KEPT_EVENT = "capture-kept";

export function onCaptureKept(handler: (copied: boolean) => void): Promise<() => void> {
  return listen<boolean>(KEPT_EVENT, (event) => handler(event.payload));
}

export const CONFIRM_EVENT = "overlay-confirm";

export async function confirmElsewhere(): Promise<void> {
  await commands.overlayConfirmElsewhere();
}

export function onOverlayConfirm(handler: () => void): Promise<() => void> {
  return listen(CONFIRM_EVENT, () => handler());
}

export function cancelOverlay(): Promise<void> {
  return commands.overlayCancel();
}

export function openScrollDocs(): Promise<void> {
  return commands.overlayScrollDocs();
}

export async function rememberScrollByHand(byHand: boolean): Promise<void> {
  await commands.rememberScrollByHand(byHand);
}

export async function rememberSetupSpot(centre: Point): Promise<void> {
  await commands.recordBarRemember(centre);
}

export function overlayBenchConfig(): Promise<string | null> {
  return commands.overlayBenchConfig();
}

export function overlayBenchLog(line: string): Promise<void> {
  return commands.overlayBenchLog(line);
}

export async function overlayOpaque(): Promise<void> {
  await commands.overlayOpaque();
}

export async function showOverlayToolbar(): Promise<void> {
  await commands.overlayShowToolbar();
}

export async function startSetupLevel(microphone: string | null, owner: string): Promise<void> {
  await commands.setupLevelStart(microphone, owner);
}

export function stopSetupLevel(owner: string): Promise<void> {
  return commands.setupLevelStop(owner);
}

export function setupLevel(): Promise<number | null> {
  return commands.setupLevel();
}
