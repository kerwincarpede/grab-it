import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands, type Code, type QuickAction, type QuickItem_Serialize, type ShotAnnotations_Serialize, type Shown_Serialize, type TextTidy_Serialize } from "../app/bindings";

export const TEXT_FORMATS = ["plain", "json", "yaml", "xml", "sql", "code", "table"] as const;
export type TextFormat = (typeof TEXT_FORMATS)[number];

export type TextTidy = TextTidy_Serialize;

export type QuickCode = Code;

export type QuickItem = QuickItem_Serialize;

export type QuickShown = Shown_Serialize;

export type { QuickAction };

export const QUICK_CHANGED_EVENT = "quick-changed";

export function quickInfo(): Promise<QuickShown | null> {
  return commands.quickInfo();
}

export function quickHovered(): Promise<boolean> {
  return commands.quickHovered();
}

export function quickThumbnail(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("quick_thumbnail");
}

export function quickEdits(generation: number): Promise<ShotAnnotations_Serialize | null> {
  return commands.quickEdits(generation);
}

export function quickImage(generation: number): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("quick_image", { generation });
}

export function quickAsset(generation: number, name: string): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("quick_asset_image", { generation, name });
}

export async function quickAction(action: QuickAction, generation: number): Promise<void> {
  await commands.quickAction(action, generation);
}

export function onQuickChanged(handler: (shown: QuickShown) => void): Promise<UnlistenFn> {
  return listen<QuickShown>(QUICK_CHANGED_EVENT, (event) => handler(event.payload));
}

export const UNDO_SECONDS = 6;

export function dismissAfter(item: QuickItem, seconds = 8): number | null {
  if (item.kind === "working") return null;
  if (item.kind === "text" && item.tidy?.state === "working") return null;
  if (item.kind === "deleted") return UNDO_SECONDS * 1000;
  if (seconds <= 0) return null;
  if (item.kind === "error") return Math.max(seconds, 10) * 1000;
  if (item.kind === "recorded") return Math.max(seconds, 12) * 1000;
  return seconds * 1000;
}

export function formatElapsed(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function describeText(text: string): string {
  const lines = text.split("\n").filter((line) => line.trim().length > 0).length;
  const characters = text.length;
  return `${lines} ${lines === 1 ? "line" : "lines"}, ${characters} ${characters === 1 ? "character" : "characters"}`;
}

export function describeCodes(codes: QuickCode[]): string {
  return codes.length === 1 ? `${codes[0].format} copied` : `${codes.length} codes copied`;
}

export function codeFormats(codes: QuickCode[]): string {
  return [...new Set(codes.map((code) => code.format))].join(" · ");
}

export function firstLink(codes: QuickCode[]): string | null {
  return codes.find((code) => code.isLink)?.value.trim() ?? null;
}

const FORMAT_NAMES: Record<string, string> = {
  json: "JSON",
  yaml: "YAML",
  xml: "XML",
  sql: "SQL",
  table: "Table",
  code: "Code",
};

const LANGUAGE_NAMES: Record<string, string> = {
  javascript: "JavaScript",
  typescript: "TypeScript",
  csharp: "C#",
  cpp: "C++",
  "c++": "C++",
  css: "CSS",
  html: "HTML",
  php: "PHP",
  sql: "SQL",
  json: "JSON",
  yaml: "YAML",
  toml: "TOML",
  graphql: "GraphQL",
};

export function formatName(format: string, language: string | null): string | null {
  if (format === "code" && language) {
    return LANGUAGE_NAMES[language] ?? language.charAt(0).toUpperCase() + language.slice(1);
  }
  return FORMAT_NAMES[format] ?? null;
}

export function isStructured(format: string | undefined): boolean {
  return format !== undefined && format !== "plain";
}

export async function quickDrag(generation: number): Promise<void> {
  await commands.quickDrag(generation);
}
