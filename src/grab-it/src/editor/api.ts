import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { commands, type EditorInfo_Serialize, type EditorStepped, type Neighbour, type OcrLine, type Rect, type Value } from "../app/bindings";
import type { Annotations } from "./model";

export type EditorInfo = EditorInfo_Serialize;

export type { CapturedPointer } from "../app/bindings";

export const EXPORT_PATH_HEADER = "x-export-path";

export function editorInfo(): Promise<EditorInfo> {
  return commands.editorInfo();
}

export type { Neighbour, EditorStepped } from "../app/bindings";

export function editorStep(direction: Neighbour): Promise<EditorStepped> {
  return commands.editorStep(direction);
}

export function editorImage(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("editor_image");
}

export function backdropImage(path: string): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("editor_backdrop_image", { path });
}

export function addImageFile(path: string): Promise<string> {
  return commands.editorAddImageFile(path);
}

export function addClipboardImage(): Promise<string> {
  return commands.editorAddClipboardImage();
}

export function assetImage(name: string): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("editor_asset_image", { name });
}

export function saveBackdropPresetImage(path: string): Promise<string> {
  return commands.saveBackdropPresetImage(path);
}

export async function chooseBackdropImage(): Promise<string | null> {
  const picked = await open({
    multiple: false,
    directory: false,
    title: "Choose a backdrop image",
    filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg", "webp", "gif"] }],
  });
  return typeof picked === "string" ? picked : null;
}

export async function saveAnnotations(annotations: Annotations | null): Promise<void> {
  await commands.editorSaveAnnotations(annotations as unknown as Value);
}

export function copyImage(png: Uint8Array): Promise<void> {
  return invoke<void>("editor_copy", png);
}

export function pinImage(png: Uint8Array): Promise<void> {
  return invoke<void>("editor_pin", png);
}

export function exportImage(path: string, bytes: Uint8Array): Promise<void> {
  return invoke<void>("editor_export", bytes, {
    headers: { [EXPORT_PATH_HEADER]: encodeURIComponent(path) },
  });
}

export type PixelRect = Rect;

export function editorWords(): Promise<OcrLine[]> {
  return commands.editorWords();
}

export function editorFaces(): Promise<PixelRect[]> {
  return commands.editorFaces();
}
