import { invoke } from "@tauri-apps/api/core";
import { commands, type PinInfo } from "../app/bindings";

export type { PinInfo };

export function pinInfo(): Promise<PinInfo> {
  return commands.pinInfo();
}

export function pinImage(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("pin_image");
}

export async function pinZoom(factor: number): Promise<void> {
  await commands.pinZoom(factor);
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
