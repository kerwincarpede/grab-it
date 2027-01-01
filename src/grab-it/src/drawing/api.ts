import { invoke } from "@tauri-apps/api/core";
import { commands } from "../app/bindings";

export function drawnShot(hash: string): number {
  return Number(hash.split("?")[1]);
}

export function drawingDone(png: Uint8Array): Promise<void> {
  return invoke("drawing_done", png);
}

export function drawingFailed(message: string): Promise<void> {
  return commands.drawingFailed(message);
}
