import { invoke } from "@tauri-apps/api/core";
import { commands, type PinInfo, type PinPoint, type PinSize } from "../app/bindings";

export type { PinInfo, PinPoint, PinSize };

export function pinInfo(): Promise<PinInfo> {
  return commands.pinInfo();
}

export function pinImage(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("pin_image");
}

export function pinZoom(factor: number, around: PinPoint): Promise<PinSize> {
  return commands.pinZoom(factor, around);
}

export function imageLimit(shown: PinSize, view: { width: number; height: number }): { maxWidth?: number; maxHeight?: number } {
  const resized = view.width > shown.windowWidth + 1 || view.height > shown.windowHeight + 1;
  return resized ? {} : { maxWidth: shown.width, maxHeight: shown.height };
}

export async function pinLock(): Promise<void> {
  await commands.pinLock();
}

export async function pinNudge(dx: number, dy: number): Promise<void> {
  await commands.pinNudge(dx, dy);
}

export async function pinCopy(): Promise<void> {
  await commands.pinCopy();
}

export async function pinEdit(): Promise<void> {
  await commands.pinEdit();
}

export async function pinClose(): Promise<void> {
  await commands.pinClose();
}

export const ZOOM_STEP = 1.1;

export function wheelFactor(deltaY: number): number | null {
  if (deltaY === 0) return null;
  return deltaY < 0 ? ZOOM_STEP : 1 / ZOOM_STEP;
}

export const MIN_OPACITY = 0.2;
export const OPACITY_STEP = 0.1;

export function clampOpacity(opacity: number): number {
  if (!Number.isFinite(opacity)) return 1;
  const stepped = Math.round(opacity / OPACITY_STEP) * OPACITY_STEP;
  return Math.round(Math.min(1, Math.max(MIN_OPACITY, stepped)) * 100) / 100;
}

export function wheelOpacity(current: number, deltaY: number): number {
  if (deltaY === 0) return clampOpacity(current);
  return clampOpacity(current + (deltaY < 0 ? OPACITY_STEP : -OPACITY_STEP));
}
