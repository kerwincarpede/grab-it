import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands, type AudioKind, type RecordingChoice_Serialize, type RecordingClipSource_Serialize, type RecordingInfo_Serialize, type RecordingPauses_Serialize, type RecordingProbe_Serialize, type TranscribeModel, type Value } from "../app/bindings";
import { chooseExportFile } from "../app/exportDialog";
import type { SubtitleCue, Transcript } from "./captions";
import type { SidecarEdits } from "./edits";
import type { CursorPath, Zoom } from "./zooms";

export type RecordingInfo = Omit<RecordingInfo_Serialize, "cursor"> & { cursor: CursorPath | null };

export type { AudioKind };

export type RecordingProbe = RecordingProbe_Serialize;

export type RecordingSource = Omit<RecordingClipSource_Serialize, "cursor"> & { cursor: CursorPath | null };

export const VIDEO_SCHEME = "grab-it-video";
export const EXPORT_PLAN_HEADER = "x-recording-export";
export const EXPORT_PROGRESS_EVENT = "recording-export-progress";

export interface ExportClip {
  source: string;
  startMs: number;
  endMs: number;
  sourceWidth: number;
  sourceHeight: number;
  x: number;
  y: number;
  width: number;
  height: number;
  zooms: Zoom[];
}

export interface ExportGap {
  gapMs: number;
}

export type ExportEntry = ExportClip | ExportGap;

export const isExportGap = (entry: ExportEntry): entry is ExportGap => "gapMs" in entry;

export interface ExportAudio {
  source: string;
  startMs: number;
  endMs: number;
  atMs: number;
  gain?: number;
}

export interface ExportPlan {
  clips: ExportEntry[];
  width: number;
  height: number;
  x: number;
  y: number;
  videoWidth: number;
  videoHeight: number;
  backdropBytes: number;
  removeNoise: boolean;
  overlays?: ExportOverlay[];
  audio?: ExportAudio[];
  format?: "gif";
}

export interface ExportOverlay {
  startMs: number;
  endMs: number;
  x: number;
  y: number;
  width: number;
  height: number;
  bytes: number;
}

export interface ExportOverlayImage extends Omit<ExportOverlay, "bytes"> {
  png: Uint8Array;
}

export interface ExportProgress {
  stage: "frames" | "sound" | "gif";
  done: number;
  total: number;
}

export function recordingInfo(): Promise<RecordingInfo> {
  return commands.recordingInfo() as Promise<RecordingInfo>;
}

export function recordingSource(fileName: string): Promise<RecordingSource> {
  return commands.recordingSource(fileName) as Promise<RecordingSource>;
}

export function recordingPickSource(path: string): Promise<RecordingSource> {
  return commands.recordingPickSource(path) as Promise<RecordingSource>;
}

export function recordingProbe(source: string): Promise<RecordingProbe> {
  return commands.recordingProbe(source);
}

export function videoSrc(path: string): string {
  return convertFileSrc(path, VIDEO_SCHEME);
}

export function playsFromBlob(userAgent: string = typeof navigator === "undefined" ? "" : navigator.userAgent): boolean {
  return /\bLinux\b/.test(userAgent) && !/\bAndroid\b/.test(userAgent);
}

function contentRange(header: string | null): { from: number; to: number; total: number } | null {
  const match = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(header?.trim() ?? "");
  return match ? { from: Number(match[1]), to: Number(match[2]), total: Number(match[3]) } : null;
}

export const PICK_TIMEOUT_MS = 4000;
let picks = 0;

export function pickRecording(path: string): Promise<File> {
  const pick = ++picks;
  const input = document.createElement("input");
  input.type = "file";
  input.hidden = true;
  input.id = `recording-file-${pick}`;
  input.accept = `video/x-grab-it-${pick}`;
  document.body.append(input);
  let timer = 0;
  return new Promise<File>((resolve, reject) => {
    timer = window.setTimeout(() => reject(new Error("the recording was not opened in time")), PICK_TIMEOUT_MS);
    input.addEventListener("change", () => {
      const file = input.files?.[0];
      if (file) resolve(file);
      else reject(new Error("the recording was not opened"));
    });
    commands.recordingOpenFile(pick, path).catch(reject);
  }).finally(() => {
    window.clearTimeout(timer);
    input.remove();
  });
}

export async function fetchRecording(url: string, onShare?: (share: number) => void, fetcher: typeof fetch = fetch): Promise<Blob> {
  const parts: ArrayBuffer[] = [];
  let from = 0;
  for (;;) {
    const response = await fetcher(url, { headers: { Range: `bytes=${from}-` } });
    if (response.status === 200 && from === 0) return new Blob([await response.arrayBuffer()], { type: "video/mp4" });
    if (response.status !== 206) throw new Error(`could not read the recording (${response.status})`);
    const range = contentRange(response.headers.get("Content-Range"));
    if (!range || range.from !== from || range.to < from) throw new Error("the recording came back in the wrong pieces");
    parts.push(await response.arrayBuffer());
    from = range.to + 1;
    onShare?.(from / range.total);
    if (from >= range.total) return new Blob(parts, { type: "video/mp4" });
  }
}

export async function saveEdits(edits: SidecarEdits): Promise<void> {
  await commands.recordingSaveEdits(edits as unknown as Value);
}

export function exportRecording(
  plan: ExportPlan,
  layers: { backdrop: Uint8Array; mask: Uint8Array } | null,
  overlays: readonly ExportOverlayImage[] = [],
): Promise<string> {
  const parts = [...(layers ? [layers.backdrop, layers.mask] : []), ...overlays.map((overlay) => overlay.png)];
  const body = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    body.set(part, offset);
    offset += part.length;
  }
  const sent: ExportPlan = { ...plan, backdropBytes: layers?.backdrop.length ?? 0 };
  if (overlays.length > 0) {
    sent.overlays = overlays.map(({ png, ...overlay }) => ({ ...overlay, bytes: png.length }));
  }
  return invoke<string>("recording_export", body, {
    headers: { [EXPORT_PLAN_HEADER]: encodeURIComponent(JSON.stringify(sent)) },
  });
}

export async function cancelExport(): Promise<void> {
  await commands.recordingExportCancel();
}

export function onExportProgress(handler: (progress: ExportProgress) => void): Promise<UnlistenFn> {
  return listen<ExportProgress>(EXPORT_PROGRESS_EVENT, (event) => handler(event.payload));
}

export type RecordingPauses = Omit<RecordingPauses_Serialize, "pointer"> & { pointer: CursorPath | null };

export function recordingPauses(fileName: string, noiseDb: number): Promise<RecordingPauses> {
  return commands.recordingPauses(fileName, noiseDb) as Promise<RecordingPauses>;
}

export async function recordingAudition(fileName: string, startMs: number, endMs: number, cleaned: boolean): Promise<Blob> {
  const bytes = await invoke<ArrayBuffer>("recording_audition", { fileName, startMs: Math.round(startMs), endMs: Math.round(endMs), cleaned });
  return new Blob([bytes], { type: "audio/wav" });
}

export const WAVEFORM_PEAKS_PER_SECOND = 100;

export async function recordingWaveform(fileName: string, audio: number): Promise<Uint8Array> {
  const bytes = await invoke<ArrayBuffer>("recording_waveform", { fileName, audio });
  return new Uint8Array(bytes);
}

export async function recordingFilmstrip(fileName: string): Promise<{ count: number; image: Blob }> {
  const bytes = await invoke<ArrayBuffer>("recording_filmstrip", { fileName });
  return { count: new DataView(bytes).getUint32(0, true), image: new Blob([bytes.slice(4)], { type: "image/jpeg" }) };
}

export type RecordingChoice = RecordingChoice_Serialize;

export function recordingChoices(): Promise<RecordingChoice[]> {
  return commands.recordingChoices();
}

export const TRANSCRIBE_PROGRESS_EVENT = "recording-transcribe-progress";

export interface TranscribeProgress {
  source: string;
  stage: "download" | "transcribe";
  done: number;
  total: number;
}

export type { TranscribeModel };

export function transcribeModel(): Promise<TranscribeModel> {
  return commands.recordingTranscribeModel();
}

export function recordingTranscribe(source: string): Promise<Transcript> {
  return commands.recordingTranscribe(source);
}

export function recordingTranscript(source: string): Promise<Transcript | null> {
  return commands.recordingTranscript(source);
}

export async function cancelTranscribe(): Promise<void> {
  await commands.recordingTranscribeCancel();
}

export function onTranscribeProgress(handler: (progress: TranscribeProgress) => void): Promise<UnlistenFn> {
  return listen<TranscribeProgress>(TRANSCRIBE_PROGRESS_EVENT, (event) => handler(event.payload));
}

export const subtitleFileName = (recordingName: string) => `${recordingName.replace(/\.[^./\\]+$/, "")}.srt`;

export function chooseSubtitlesFile(recordingName: string): Promise<string | null> {
  return chooseExportFile(subtitleFileName(recordingName), {
    title: "Save subtitles",
    filters: [
      { name: "SubRip subtitles", extensions: ["srt"] },
      { name: "WebVTT subtitles", extensions: ["vtt"] },
    ],
  });
}

export async function saveSubtitles(path: string, cues: SubtitleCue[]): Promise<void> {
  await commands.recordingSaveSubtitles(path, cues);
}
