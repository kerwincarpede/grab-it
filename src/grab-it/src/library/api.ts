import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  commands,
  type AiStatus_Serialize,
  type LibraryStorage_Serialize,
  type Removal,
  type Retention_Deserialize,
  type SearchHit_Serialize,
  type SearchPage_Serialize,
  type SearchQuery_Deserialize,
  type ShotAnnotations_Serialize,
  type ShotPage_Serialize,
  type Shot_Serialize,
} from "../app/bindings";

export type {
  Cleaned,
  DiskSpace,
  FilterOptions,
  KindUsage,
  MatchField,
  NameCount,
  OcrLine,
  OcrStatus,
  Unopened,
  OcrWord,
  ShotKind,
  ShotText,
  SidebarSummary,
  SnippetPart,
  Usage,
} from "../app/bindings";
import type { Cleaned, FilterOptions, KindUsage, MatchField, OcrLine, OcrStatus, ShotKind, ShotText, SidebarSummary, Unopened } from "../app/bindings";
import { aiDescribes } from "../settings/api";

export type Shot = Shot_Serialize;

export function setShotKeep(id: number, keep: boolean): Promise<Shot> {
  return commands.librarySetKeep(id, keep);
}

export function isRecording(shot: Pick<Shot, "kind">): boolean {
  return shot.kind === "video" || shot.kind === "gif";
}

export async function playShot(id: number): Promise<void> {
  await commands.libraryPlay(id);
}

export type ShotPage = ShotPage_Serialize;

export type LibraryStorage = LibraryStorage_Serialize;

export const STORAGE_KINDS: { kind: ShotKind; name: string; one: string; many: string }[] = [
  { kind: "image", name: "Screenshots", one: "screenshot", many: "screenshots" },
  { kind: "gif", name: "GIFs", one: "GIF", many: "GIFs" },
  { kind: "video", name: "Videos", one: "video", many: "videos" },
];

export function libraryStorage(candidate?: Retention_Deserialize): Promise<LibraryStorage> {
  return commands.libraryStorage(candidate ?? null);
}

export const LIBRARY_CLEANED_EVENT = "library-cleaned";

export function cleanedText(cleaned: Cleaned): string {
  const items = (count: number) => (count === 1 ? "1 old item" : `${count.toLocaleString()} old items`);
  if (cleaned.count === 0) return `Cleanup couldn't remove ${items(cleaned.failed)}`;
  const removed = `Cleanup removed ${items(cleaned.count)} (${formatSize(cleaned.bytes)})`;
  return cleaned.failed > 0 ? `${removed} but couldn't remove ${cleaned.failed.toLocaleString()}` : removed;
}

export function onLibraryCleaned(handler: (cleaned: Cleaned) => void): Promise<UnlistenFn> {
  return listen<Cleaned>(LIBRARY_CLEANED_EVENT, (event) => handler(event.payload));
}

export interface CleanupProgress {
  done: number;
  total: number;
  bytes: number;
}

export const CLEANUP_PROGRESS_EVENT = "cleanup-progress";

export const CLEANUP_DONE_EVENT = "cleanup-done";

export function cleanUp(removal: Removal, confirmed: KindUsage, retention?: Retention_Deserialize): Promise<Cleaned> {
  return commands.libraryCleanUp(removal, confirmed, retention ?? null);
}

export function stopCleanUp(): Promise<void> {
  return commands.libraryStopCleanUp();
}

export function onCleanupProgress(handler: (progress: CleanupProgress) => void): Promise<UnlistenFn> {
  return listen<CleanupProgress>(CLEANUP_PROGRESS_EVENT, (event) => handler(event.payload));
}

export function onCleanupDone(handler: () => void): Promise<UnlistenFn> {
  return listen(CLEANUP_DONE_EVENT, () => handler());
}

export function dueTotal(storage: LibraryStorage): KindUsage | null {
  const { due } = storage;
  if (!due) return null;
  return {
    count: due.image.count + due.gif.count + due.video.count,
    bytes: due.image.bytes + due.gif.bytes + due.video.bytes,
  };
}

export function unprovenNote(count: number): string {
  return count === 1
    ? "1 more item stays, because Grab-it can't tell whether it made it. You can delete it in the Library."
    : `${count.toLocaleString()} more items stay, because Grab-it can't tell whether it made them. You can delete them in the Library.`;
}

export function storageTotal(storage: LibraryStorage): number {
  return storage.image.bytes + storage.gif.bytes + storage.video.bytes;
}

export function formatSize(bytes: number): string {
  const units = ["KB", "MB", "GB", "TB"];
  if (bytes < 1024) return `${Math.max(0, Math.round(bytes))} B`;
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = unit === 0 || (unit === 1 && value >= 10) ? 0 : 1;
  return `${value.toFixed(digits)} ${units[unit]}`;
}

export const LIBRARY_CHANGED_EVENT = "library-changed";

export const PAGE_SIZE = 60;

export function listShots(offset: number, limit: number): Promise<ShotPage> {
  return commands.libraryList(offset, limit);
}

export function shotThumbnail(id: number): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("library_thumbnail", { id });
}

export function shotImage(id: number): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("library_image", { id });
}

export function shotAsset(id: number, name: string): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("library_asset_image", { id, name });
}

export type ShotAnnotations = ShotAnnotations_Serialize;

export function shotAnnotations(id: number): Promise<ShotAnnotations> {
  return commands.libraryAnnotations(id);
}

export const THUMBNAIL_ID_HEADER = "x-grab-it-shot";
export const THUMBNAIL_EDITED_HEADER = "x-grab-it-edited";

export function saveShotThumbnail(id: number, png: Uint8Array, editedAt: number): Promise<void> {
  return invoke<void>("library_save_thumbnail", png, {
    headers: { [THUMBNAIL_ID_HEADER]: String(id), [THUMBNAIL_EDITED_HEADER]: String(editedAt) },
  });
}

export function setShotTags(id: number, tags: string[]): Promise<Shot> {
  return commands.librarySetTags(id, tags);
}

export function sidebarSummary(): Promise<SidebarSummary> {
  return commands.librarySidebar();
}

export function removeAiTag(id: number, tag: string): Promise<Shot> {
  return commands.libraryRemoveAiTag(id, tag);
}

export function allTags(shot: Pick<Shot, "tags" | "aiTags">): string[] {
  const own = new Set(shot.tags.map((tag) => tag.toLowerCase()));
  return [...shot.tags, ...(shot.aiTags ?? []).filter((tag) => !own.has(tag.toLowerCase()))];
}

export function setShotNotes(id: number, notes: string): Promise<Shot> {
  return commands.librarySetNotes(id, notes);
}

export function noteTyping(id: number, typing: boolean): Promise<void> {
  return commands.libraryNoteTyping(id, typing);
}

export async function deleteShot(id: number): Promise<void> {
  await commands.libraryDelete(id);
}

export async function trashShot(id: number): Promise<void> {
  await commands.libraryTrash(id);
}

export function renameShot(id: number, name: string): Promise<Shot> {
  return commands.libraryRename(id, name);
}

export function duplicateShot(id: number): Promise<Shot> {
  return commands.libraryDuplicate(id);
}

export async function openShotWith(id: number): Promise<void> {
  await commands.libraryOpenWith(id);
}

export function openWithSupported(): Promise<boolean> {
  return commands.libraryOpenWithSupported().then(
    (supported) => supported === true,
    () => false,
  );
}

export async function copyShotFile(id: number): Promise<void> {
  await commands.libraryCopyFile(id);
}

export function exportShot(id: number, target: string): Promise<string> {
  return commands.libraryExport(id, target);
}

export interface ExportFilter {
  name: string;
  extensions: string[];
}

export function exportFilters(shot: Pick<Shot, "kind" | "fileName">): ExportFilter[] {
  if (!isRecording(shot)) {
    return [
      { name: "PNG image", extensions: ["png"] },
      { name: "JPEG image", extensions: ["jpg", "jpeg"] },
      { name: "WebP image", extensions: ["webp"] },
    ];
  }
  const fallback = shot.kind === "gif" ? "gif" : "mp4";
  const extension = splitFileName(shot.fileName).extension.slice(1).toLowerCase() || fallback;
  return [{ name: shot.kind === "gif" ? "GIF animation" : "MP4 video", extensions: [extension] }];
}

export function suggestedTags(known: string[], shots: Pick<Shot, "tags">[], own: string[], limit: number): string[] {
  const uses = new Map<string, number>();
  for (const item of shots) {
    for (const tag of item.tags) uses.set(tag.toLowerCase(), (uses.get(tag.toLowerCase()) ?? 0) + 1);
  }
  const mine = new Set(own.map((tag) => tag.toLowerCase()));
  return known
    .filter((tag) => !mine.has(tag.toLowerCase()))
    .map((tag, order) => ({ tag, order, count: uses.get(tag.toLowerCase()) ?? 0 }))
    .sort((a, b) => b.count - a.count || a.order - b.order)
    .slice(0, limit)
    .map(({ tag }) => tag);
}

export function itemCount(count: number): string {
  return count === 1 ? "1 item" : `${count} items`;
}

export function baseName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

export function splitFileName(fileName: string): { stem: string; extension: string } {
  const dot = fileName.lastIndexOf(".");
  if (dot <= 0) return { stem: fileName, extension: "" };
  return { stem: fileName.slice(0, dot), extension: fileName.slice(dot) };
}

export async function openShot(id: number): Promise<void> {
  await commands.libraryOpen(id);
}

export async function copyShot(id: number): Promise<void> {
  await commands.libraryCopy(id);
}

export function shotText(id: number): Promise<ShotText> {
  return commands.libraryText(id);
}

export function shotWords(id: number): Promise<OcrLine[] | null> {
  return commands.libraryWords(id);
}

export function copyShotText(id: number): Promise<string> {
  return commands.libraryCopyText(id);
}

export function shotIdForPath(path: string): Promise<number | null> {
  return commands.libraryShotId(path);
}

export function hasShotText(text: ShotText | null): boolean {
  return text?.state === "read" && text.text.trim().length > 0;
}

export function watchShotText(path: string, handler: (id: number | null, text: ShotText | null) => void): () => void {
  let live = true;
  const load = () => {
    shotIdForPath(path)
      .then(async (id) => [id, id === null ? null : await shotText(id)] as const)
      .then(([id, text]) => {
        if (live) handler(id, text);
      })
      .catch(() => {
        if (live) handler(null, null);
      });
  };
  load();
  const unlisten = onLibraryChanged(load).catch(() => null);
  return () => {
    live = false;
    unlisten
      .then((stop) => stop?.())
      .catch(() => {
      });
  };
}

export async function pinShot(id: number): Promise<void> {
  await commands.libraryPin(id);
}

export async function revealShot(id: number): Promise<void> {
  await commands.libraryReveal(id);
}

export async function openShotFolder(id: number): Promise<void> {
  await commands.libraryOpenFolder(id);
}

export async function openShotExternally(id: number): Promise<void> {
  await commands.libraryOpenExternal(id);
}

export function copyShotPath(id: number): Promise<string> {
  return commands.libraryCopyPath(id);
}

export function onLibraryChanged(handler: () => void): Promise<UnlistenFn> {
  return listen(LIBRARY_CHANGED_EVENT, () => handler());
}

export function parseTags(text: string): string[] {
  return text
    .split(",")
    .map((tag) => tag.trim())
    .filter((tag) => tag.length > 0);
}

export function formatCapturedAt(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

export const FIELD_LABELS: Record<MatchField, string> = {
  text: "Text in image",
  tags: "Tags",
  notes: "Notes",
  app: "App",
  windowTitle: "Window",
  description: "Description",
};

export type SearchHit = SearchHit_Serialize;

export type SearchPage = SearchPage_Serialize;

export type SearchQuery = SearchQuery_Deserialize & {
  text: string;
  from: number | null;
  to: number | null;
  app: string | null;
  tag: string | null;
  category?: string;
  kind?: KindFilter;
};

export type KindFilter = "image" | "recording";

export interface Filters {
  kind?: KindFilter | "";
  app: string;
  tag: string;
  category: string;
  fromDate: string;
  toDate: string;
}

export const NO_FILTERS: Filters = { app: "", tag: "", category: "", fromDate: "", toDate: "" };

export const SEARCH_DEBOUNCE_MS = 250;

export function dayStart(date: string, daysLater = 0): number | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!match) return null;
  const day = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]) + daysLater);
  const ms = day.getTime();
  return Number.isNaN(ms) ? null : ms;
}

export function buildQuery(text: string, filters: Filters): SearchQuery {
  return {
    text: text.trim(),
    from: dayStart(filters.fromDate),
    to: dayStart(filters.toDate, 1),
    app: filters.app || null,
    tag: filters.tag || null,
    ...(filters.category ? { category: filters.category } : {}),
    ...(filters.kind ? { kind: filters.kind } : {}),
  };
}

export function isSearching(query: SearchQuery): boolean {
  return (
    query.text.length > 0 ||
    query.from !== null ||
    query.to !== null ||
    query.app !== null ||
    query.tag !== null ||
    !!query.category ||
    !!query.kind
  );
}

export function searchShots(query: SearchQuery, offset: number, limit: number): Promise<SearchPage> {
  return commands.librarySearch(query, offset, limit);
}

export function filterOptions(): Promise<FilterOptions> {
  return commands.libraryFilterOptions();
}

export function libraryUnopened(): Promise<Unopened | null> {
  return commands.libraryUnopened();
}

export const OCR_STATUS_EVENT = "ocr-status";

export function ocrStatus(): Promise<OcrStatus> {
  return commands.ocrStatus();
}

export function onOcrStatus(handler: (status: OcrStatus) => void): Promise<UnlistenFn> {
  return listen<OcrStatus>(OCR_STATUS_EVENT, (event) => handler(event.payload));
}

export function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

export function startOfDay(ms: number): number {
  const day = new Date(ms);
  return new Date(day.getFullYear(), day.getMonth(), day.getDate()).getTime();
}

export function isoDay(ms: number): string {
  const day = new Date(ms);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${day.getFullYear()}-${pad(day.getMonth() + 1)}-${pad(day.getDate())}`;
}

function daysBetween(earlier: number, later: number): number {
  return Math.round((later - earlier) / 86_400_000);
}

export function dayLabel(dayMs: number, now = Date.now()): { title: string; subtitle: string | null } {
  const ago = daysBetween(dayMs, startOfDay(now));
  const date = new Date(dayMs);
  const sameYear = date.getFullYear() === new Date(now).getFullYear();
  const full = date.toLocaleDateString(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
    ...(sameYear ? {} : { year: "numeric" }),
  });
  if (ago === 0) return { title: "Today", subtitle: full };
  if (ago === 1) return { title: "Yesterday", subtitle: full };
  if (ago > 1 && ago < 7) {
    const monthDay = date.toLocaleDateString(undefined, { month: "long", day: "numeric" });
    return { title: date.toLocaleDateString(undefined, { weekday: "long" }), subtitle: monthDay };
  }
  return { title: full, subtitle: null };
}

export interface DayGroup<T> {
  day: number;
  items: T[];
}

export function groupByDay<T extends { capturedAt: number }>(items: T[]): DayGroup<T>[] {
  const groups: DayGroup<T>[] = [];
  for (const item of items) {
    const day = startOfDay(item.capturedAt);
    const last = groups[groups.length - 1];
    if (last && last.day === day) last.items.push(item);
    else groups.push({ day, items: [item] });
  }
  return groups;
}

export interface DatePreset {
  id: string;
  label: string;
  range: (now: number) => { fromDate: string; toDate: string };
}

const daysAgo = (now: number, days: number) => isoDay(new Date(startOfDay(now)).setDate(new Date(now).getDate() - days));

export const DATE_PRESETS: DatePreset[] = [
  { id: "today", label: "Today", range: (now) => ({ fromDate: isoDay(now), toDate: isoDay(now) }) },
  { id: "week", label: "Past 7 days", range: (now) => ({ fromDate: daysAgo(now, 6), toDate: isoDay(now) }) },
  { id: "month", label: "Past 30 days", range: (now) => ({ fromDate: daysAgo(now, 29), toDate: isoDay(now) }) },
  {
    id: "year",
    label: "This year",
    range: (now) => ({ fromDate: `${new Date(now).getFullYear()}-01-01`, toDate: isoDay(now) }),
  },
];

type DateRange = { fromDate: string; toDate: string };

const sameRange = (a: DateRange, b: DateRange) => a.fromDate === b.fromDate && a.toDate === b.toDate;

export function presetRangeOn({ fromDate, toDate }: DateRange, before: number, now: number): DateRange {
  const range = { fromDate, toDate };
  return DATE_PRESETS.find((preset) => sameRange(preset.range(before), range))?.range(now) ?? range;
}

export function dateFilterLabel(fromDate: string, toDate: string, now = Date.now()): string | null {
  if (!fromDate && !toDate) return null;
  const preset = DATE_PRESETS.find((item) => {
    const range = item.range(now);
    return range.fromDate === fromDate && range.toDate === toDate;
  });
  if (preset) return preset.label;
  const thisYear = isoDay(now).slice(0, 4);
  const year = [fromDate, toDate].every((date) => !date || date.startsWith(thisYear)) ? undefined : "numeric";
  const short = (date: string) => {
    const ms = dayStart(date);
    return ms === null ? date : new Date(ms).toLocaleDateString(undefined, { year, month: "short", day: "numeric" });
  };
  if (fromDate && toDate) return fromDate === toDate ? short(fromDate) : `${short(fromDate)} – ${short(toDate)}`;
  return fromDate ? `Since ${short(fromDate)}` : `Until ${short(toDate)}`;
}

export const AI_CATEGORIES: Record<string, string> = {
  code: "Code",
  terminal: "Terminal",
  browser: "Browser / web page",
  chat: "Chat",
  document: "Document",
  design: "Design",
  error: "Error / dialog",
  receipt: "Receipt",
  photo: "Photo",
  other: "Other",
};

export function categoryLabel(category: string): string {
  return AI_CATEGORIES[category] ?? category.charAt(0).toUpperCase() + category.slice(1);
}

export type AiStatus = AiStatus_Serialize;

export type CliProvider = "claudeCode" | "codex";

export const CLI_NAMES: Record<CliProvider, string> = { claudeCode: "Claude Code", codex: "Codex" };

export const AI_STATUS_EVENT = "ai-status";

export function aiStatus(): Promise<AiStatus> {
  return commands.aiStatus();
}

export async function redescribeShot(id: number): Promise<void> {
  await commands.aiRedescribe(id);
}

export async function cancelAiDescribing(): Promise<void> {
  await commands.aiCancel();
}

export async function clearAiDescription(id: number): Promise<void> {
  await commands.aiClear(id);
}

export function onAiStatus(handler: (status: AiStatus) => void): Promise<UnlistenFn> {
  return listen<AiStatus>(AI_STATUS_EVENT, (event) => handler(event.payload));
}

export async function openSettings(): Promise<void> {
  await commands.openTarget("settings");
}

export type AiNotice = { kind: "invite" } | { kind: "enabled"; provider: CliProvider };

export async function pendingAiNotice(): Promise<AiNotice | null> {
  const { ai } = await commands.getSettings();
  if (ai?.noticePending !== true) return null;
  if (ai.enabled !== true) return ai.provider == null ? { kind: "invite" } : null;
  if (!aiDescribes(ai)) return null;
  return ai.provider === "claudeCode" || ai.provider === "codex" ? { kind: "enabled", provider: ai.provider } : null;
}

export async function dismissAiNotice(): Promise<void> {
  await commands.dismissAiNotice();
}

export function textCopied(text: string): string {
  const lines = text.split("\n").filter((line) => line.trim() !== "").length;
  return `Copied ${lines} ${lines === 1 ? "line" : "lines"} of text`;
}
