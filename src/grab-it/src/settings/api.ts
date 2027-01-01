import {
  commands,
  type AfterCapture,
  type AiProvider,
  type PopupCorner,
  type RecordingAudio,
  type RecordingFormat,
  type RecordingQuality,
  type RecordingSize,
  type Removal,
  type TextSizeStep,
  type UpdateChannel,
  type WebcamBackground,
  type AgentSkill as GeneratedAgentSkill,
  type AiClis_Serialize,
  type AiSettings_Serialize,
  type Appearance_Serialize,
  type BackdropPreset as GeneratedBackdropPreset,
  type Camera as GeneratedCamera,
  type EditorPreferences_Deserialize,
  type EditorPreferences_Serialize,
  type FfmpegStatus_Serialize,
  type Hotkeys_Serialize,
  type HotkeysUpdate_Serialize,
  type MicrophoneInfo,
  type MicrophoneListing,
  type PreferencesUpdate_Deserialize,
  type Preferences_Serialize,
  type RecordingSettings_Serialize,
  type Retention_Serialize,
  type SaveLayout_Serialize,
  type Settings_Serialize,
  type WebcamShape_Serialize,
} from "../app/bindings";
import { shortcutDigit } from "../app/shortcutKey";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

export type {
  AfterCapture,
  AiProvider,
  ApiKeyStorage,
  PopupCorner,
  RecordingAudio,
  RecordingFormat,
  RecordingQuality,
  RecordingSize,
  RecordingSource,
  Removal,
  TextSizeStep,
  UpdateChannel,
  WebcamBackground,
} from "../app/bindings";

export type Preferences = Preferences_Serialize;

export type PreferencesUpdate = PreferencesUpdate_Deserialize;

export type AiPreferences = AiSettings_Serialize;

export const DEFAULT_AI_PREFERENCES: AiPreferences = {
  enabled: false,
  provider: null,
  endpoint: "http://localhost:11434/v1",
  model: "qwen3-vl:4b",
  claudeModel: "haiku",
  codexModel: "",
  apiKey: null,
  newCapturesOnly: true,
  tidyText: true,
  noticePending: false,
  apiKeyStorage: "settingsFile",
};

export function aiDescribes(ai: Pick<AiPreferences, "enabled" | "automaticDescriptions"> | null | undefined): boolean {
  return ai?.enabled === true && (ai.automaticDescriptions ?? true);
}

export function aiProvider(ai: Pick<AiPreferences, "provider"> | null | undefined): AiProvider {
  return ai?.provider ?? "endpoint";
}

export const AI_PROVIDERS: { value: AiProvider; title: string; hint: string }[] = [
  {
    value: "claudeCode",
    title: "Claude Code",
    hint: "Uses the claude command you already have and are signed in to. Nothing to set up or download.",
  },
  {
    value: "codex",
    title: "Codex",
    hint: "Uses the codex command you already have and are signed in to. Nothing to set up or download.",
  },
  {
    value: "endpoint",
    title: "OpenAI-compatible endpoint",
    hint: "LM Studio or Ollama on this computer, or a hosted API such as OpenRouter or OpenAI.",
  },
];

export const CLAUDE_MODELS: { value: string; hint: string }[] = [
  { value: "haiku", hint: "Fastest and cheapest" },
  { value: "sonnet", hint: "More detail" },
  { value: "opus", hint: "Most capable, slowest" },
];

export interface EndpointPreset {
  id: string;
  name: string;
  endpoint: string;
  model: string;
  local: boolean;
  needsKey: boolean;
  listsModels: boolean;
  setup: string;
}

export const ENDPOINT_PRESETS: EndpointPreset[] = [
  {
    id: "lmstudio",
    name: "LM Studio",
    endpoint: "http://localhost:1234/v1",
    model: "qwen/qwen3-vl-4b",
    local: true,
    needsKey: false,
    listsModels: true,
    setup:
      "Runs on this computer. In LM Studio, download a vision model, load it, and start the server in the Developer tab. No API key needed.",
  },
  {
    id: "ollama",
    name: "Ollama",
    endpoint: DEFAULT_AI_PREFERENCES.endpoint,
    model: DEFAULT_AI_PREFERENCES.model,
    local: true,
    needsKey: false,
    listsModels: true,
    setup: `Runs on this computer. Install Ollama, then run "ollama pull ${DEFAULT_AI_PREFERENCES.model}" or pull another vision model. No API key needed.`,
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    endpoint: "https://openrouter.ai/api/v1",
    model: "openai/gpt-5-mini",
    local: false,
    needsKey: true,
    listsModels: true,
    setup:
      "A hosted service. Create an API key at openrouter.ai/keys and paste it below. Choose a model that takes image input.",
  },
  {
    id: "openai",
    name: "OpenAI",
    endpoint: "https://api.openai.com/v1",
    model: "gpt-5-mini",
    local: false,
    needsKey: true,
    listsModels: true,
    setup: "A hosted service. Create an API key at platform.openai.com and paste it below.",
  },
  {
    id: "anthropic",
    name: "Anthropic",
    endpoint: "https://api.anthropic.com/v1",
    model: "claude-haiku-5-5",
    local: false,
    needsKey: true,
    listsModels: false,
    setup: "A hosted service. Create an API key at console.anthropic.com and paste it below.",
  },
];

export function matchingPreset(endpoint: string): EndpointPreset | null {
  const trimmed = endpoint.trim().replace(/\/+$/, "");
  return ENDPOINT_PRESETS.find((preset) => preset.endpoint === trimmed) ?? null;
}

export function listModels(endpoint: string, apiKey: string | null): Promise<string[]> {
  return commands.aiListModels(endpoint, apiKey);
}

export function destination(ai: Pick<AiPreferences, "provider" | "endpoint">): string {
  const provider = aiProvider(ai);
  if (provider === "claudeCode") return "Anthropic, through Claude Code";
  if (provider === "codex") return "OpenAI, through Codex";
  try {
    return new URL(ai.endpoint.trim()).host || ai.endpoint.trim();
  } catch {
    return ai.endpoint.trim();
  }
}

export function providerName(provider: AiProvider): string {
  if (provider === "claudeCode") return "Claude Code";
  if (provider === "codex") return "Codex";
  return "the AI endpoint";
}

export type AiClis = AiClis_Serialize;

export function aiClis(): Promise<AiClis> {
  return commands.aiClis();
}

export function isLocalEndpoint(endpoint: string): boolean {
  try {
    const host = new URL(endpoint).hostname;
    return host === "localhost" || host === "[::1]" || host === "::1" || /^127\./.test(host);
  } catch {
    return false;
  }
}

export type EditorPreferences = Omit<EditorPreferences_Serialize, "backdrop" | "backdropPresets"> & {
  backdrop?: unknown;
  backdropPresets?: BackdropPreset[];
};

export const MAX_BACKDROP_PRESETS = 24;

export const MAX_FAVORITE_COLORS = 8;

export type BackdropPreset<B = unknown> = Omit<GeneratedBackdropPreset, "backdrop"> & { backdrop: B };

export type Settings = Omit<Settings_Serialize, "editor"> & { editor: EditorPreferences };
export type SaveLayout = SaveLayout_Serialize;

export const UPDATE_CHANNELS: { value: UpdateChannel; title: string; hint: string }[] = [
  {
    value: "stable",
    title: "Stable",
    hint: "Get updates after they’ve been tried on Edge.",
  },
  {
    value: "edge",
    title: "Edge",
    hint: "Get new features and fixes sooner. You may run into bugs.",
  },
];

export type Retention = Retention_Serialize;

export type RetentionKind = "image" | "gif" | "video";

export const DEFAULT_RETENTION: Retention = { image: null, gif: null, video: null, removal: "trash" };

export const KEEP_CHOICES: { days: number | null; title: string; phrase: string }[] = [
  { days: 7, title: "For 1 week", phrase: "1 week" },
  { days: 30, title: "For 30 days", phrase: "30 days" },
  { days: 90, title: "For 90 days", phrase: "90 days" },
  { days: 365, title: "For 1 year", phrase: "1 year" },
  { days: null, title: "Forever", phrase: "forever" },
];

export function keepPhrase(days: number): string {
  return KEEP_CHOICES.find((choice) => choice.days === days)?.phrase ?? `${days} ${days === 1 ? "day" : "days"}`;
}

export function keepsLess(previous: number | null, next: number | null): boolean {
  return next !== null && (previous === null || next < previous);
}

export const REMOVALS: { value: Removal; title: string; hint: string }[] = [
  {
    value: "trash",
    title: "Moving to the Trash",
    hint: "You can restore items from the Trash. Their space is freed when you empty it. Clean up in the Library asks each time.",
  },
  {
    value: "permanent",
    title: "Deleting permanently",
    hint: "Items are gone for good and their space is freed at once. Clean up in the Library asks each time.",
  },
];

export function setRetention(retention: Retention): Promise<Settings> {
  return commands.setRetention(retention);
}

export type Appearance = Appearance_Serialize;

export const DEFAULT_APPEARANCE: Appearance = { textScale: 110, hubScale: 110, popupCorner: "bottomRight", popupSeconds: 8 };

export const TEXT_SCALE = { min: 85, max: 130, step: 5 };

export function textSizeStep(event: { key: string; code?: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey?: boolean }): TextSizeStep | null {
  if (!(event.metaKey || event.ctrlKey) || event.altKey) return null;
  switch (event.key) {
    case "+":
    case "=":
      return "bigger";
    case "-":
    case "_":
      return "smaller";
    default:
      return shortcutDigit(event) === "0" ? "reset" : null;
  }
}

export function stepTextSize(step: TextSizeStep): Promise<Settings> {
  return commands.stepTextSize(step);
}

export const SETTINGS_CHANGED_EVENT = "settings-changed";

export function onSettingsChanged(handler: () => void): Promise<UnlistenFn> {
  return listen(SETTINGS_CHANGED_EVENT, () => handler());
}

export function reloadApiKey(): Promise<Settings> {
  return commands.reloadApiKey();
}

export const APPEARANCE_CHANGED_EVENT = "appearance-changed";

export function onAppearanceChanged(handler: (appearance: Appearance) => void): Promise<UnlistenFn> {
  return listen<Appearance>(APPEARANCE_CHANGED_EVENT, (event) => handler(event.payload));
}

export const POPUP_CORNERS: { value: PopupCorner; title: string }[] = [
  { value: "topLeft", title: "Top left" },
  { value: "topRight", title: "Top right" },
  { value: "bottomLeft", title: "Bottom left" },
  { value: "bottomRight", title: "Bottom right" },
];

export const POPUP_SECONDS = [3, 5, 8, 12, 20, 30, 0];

export function setAppearance(appearance: Appearance): Promise<Settings> {
  return commands.setAppearance(appearance);
}

export type RecordingFps = 30 | 60;

export type RecordingSettings = RecordingSettings_Serialize;

export const RECORDING_COUNTDOWNS = [0, 3, 5, 10] as const;

export const DEFAULT_RECORDING: RecordingSettings = {
  format: "mp4",
  quality: "high",
  size: "standard",
  fps: 30,
  showCursor: true,
  showClicks: false,
  showKeystrokes: false,
  audio: "none",
  microphone: null,
  removeNoise: false,
  showWebcam: false,
  camera: null,
  webcamShape: "squircle",
  mirrorWebcam: true,
  webcamBackground: "none",
  webcamBackgroundColor: "#202124",
  webcamBlur: 50,
  countdown: 0,
  source: "region",
};

export function keystrokesHint(isMac: boolean): string {
  return isMac
    ? "Shows the keys you press at the bottom of the recording, except while you type a password. macOS asks for Input Monitoring the first time."
    : "Shows the keys you press at the bottom of the recording. Grab-it cannot tell when you type a password here, so turn this off first.";
}

export const RECORDING_FORMATS: { value: RecordingFormat; title: string; hint: string }[] = [
  { value: "mp4", title: "MP4 video", hint: "Smooth video with no time limit, small enough to share." },
  { value: "gif", title: "GIF", hint: "Plays anywhere an image does. Silent, about 10 fps, and at most a minute." },
];

export const RECORDING_QUALITIES: { value: RecordingQuality; title: string }[] = [
  { value: "low", title: "Low" },
  { value: "medium", title: "Medium" },
  { value: "high", title: "High" },
];

export const RECORDING_SIZES: { value: RecordingSize; title: string }[] = [
  { value: "standard", title: "Up to 1080p" },
  { value: "full", title: "Full size" },
];

export const RECORDING_FPS: { value: RecordingFps; title: string }[] = [
  { value: 30, title: "30 fps" },
  { value: 60, title: "60 fps" },
];

export const RECORDING_AUDIO: { value: RecordingAudio; title: string }[] = [
  { value: "none", title: "None" },
  { value: "microphone", title: "Microphone" },
  { value: "system", title: "System sound" },
  { value: "both", title: "Microphone and system sound" },
];

export function recordsSystemSound(audio: RecordingAudio): boolean {
  return audio === "system" || audio === "both";
}

export function recordsMicrophone(audio: RecordingAudio): boolean {
  return audio === "microphone" || audio === "both";
}

export type WebcamShape = WebcamShape_Serialize;

export const WEBCAM_SHAPES: { value: WebcamShape; title: string }[] = [
  { value: "squircle", title: "Squircle" },
  { value: "round", title: "Round" },
  { value: "arch", title: "Arch" },
  { value: "pill", title: "Pill" },
  { value: "wide", title: "Wide" },
  { value: "blob", title: "Blob (moves)" },
];

export const WEBCAM_BACKGROUNDS: { value: WebcamBackground; title: string }[] = [
  { value: "none", title: "None" },
  { value: "blur", title: "Blur" },
  { value: "color", title: "Colour" },
];

export type Camera = GeneratedCamera;

export interface CameraListing {
  cameras: Camera[];
  named: boolean;
}

export async function listCameras(ask = false): Promise<CameraListing> {
  const media = typeof navigator === "undefined" ? undefined : navigator.mediaDevices;
  if (!media || typeof media.enumerateDevices !== "function") return { cameras: [], named: false };
  const read = async () => (await media.enumerateDevices()).filter((device) => device.kind === "videoinput");
  let devices = await read();
  if (ask && devices.some((device) => device.label === "") && typeof media.getUserMedia === "function") {
    try {
      const stream = await media.getUserMedia({ video: true, audio: false });
      for (const track of stream.getTracks()) track.stop();
      devices = await read();
    } catch {
    }
  }
  return {
    cameras: devices
      .filter((device) => device.deviceId !== "")
      .map((device, index) => ({ id: device.deviceId, name: device.label || `Camera ${index + 1}` })),
    named: devices.length > 0 && devices.every((device) => device.label !== "" && device.deviceId !== ""),
  };
}

export function knownCameras(): Promise<Camera[]> {
  return commands.knownCameras();
}

export function rememberCameras(cameras: Camera[]): Promise<void> {
  return commands.rememberCameras(cameras).then(() => undefined);
}

export async function rememberListing(listing: CameraListing): Promise<void> {
  if (listing.named) await rememberCameras(listing.cameras);
}

export function setRecording(recording: RecordingSettings): Promise<Settings> {
  return commands.setRecording(recording);
}

export type Microphone = MicrophoneInfo;

export type { MicrophoneListing };

export function windowPositionIgnored(): Promise<boolean> {
  return commands.windowPositionIgnored();
}

export function systemSoundAvailable(): Promise<boolean> {
  return commands.recordingSystemAudio();
}

export function listMicrophones(): Promise<MicrophoneListing> {
  return commands.recordingMicrophones();
}

export type FfmpegStatus = FfmpegStatus_Serialize;

export const FFMPEG_STATUS_EVENT = "ffmpeg-status";

export function ffmpegStatus(): Promise<FfmpegStatus> {
  return commands.ffmpegStatus();
}

export function retryFfmpeg(): Promise<FfmpegStatus> {
  return commands.ffmpegRetry();
}

export function onFfmpegStatus(handler: (status: FfmpegStatus) => void): Promise<UnlistenFn> {
  return listen<FfmpegStatus>(FFMPEG_STATUS_EVENT, (event) => handler(event.payload));
}

export type SettingsSection =
  | "general"
  | "appearance"
  | "capture"
  | "editor"
  | "recording"
  | "storage"
  | "ai"
  | "agents"
  | "hotkeys";

export const SETTINGS_SECTIONS: { id: SettingsSection; title: string }[] = [
  { id: "general", title: "General" },
  { id: "appearance", title: "Appearance" },
  { id: "capture", title: "After a capture" },
  { id: "editor", title: "Editor" },
  { id: "recording", title: "Recording" },
  { id: "storage", title: "Storage" },
  { id: "ai", title: "AI integration" },
  { id: "hotkeys", title: "Hotkeys" },
];

export function hasDock(): boolean {
  return /Mac/.test(navigator.userAgent);
}

export function iconPlace(): string {
  return hasDock() ? "menu bar" : "system tray";
}

export function setShowInDock(enabled: boolean): Promise<Settings> {
  return commands.setShowInDock(enabled);
}

export function setLastExportFolder(folder: string): Promise<Settings> {
  return commands.setLastExportFolder(folder);
}

export function setAgentAccess(enabled: boolean): Promise<Settings> {
  return commands.setAgentAccess(enabled);
}

export function setUpdateChannel(channel: UpdateChannel): Promise<Settings> {
  return commands.setUpdateChannel(channel);
}

export type AgentSkill = GeneratedAgentSkill;

export function agentSkillStatus(): Promise<AgentSkill> {
  return commands.agentSkillStatus();
}

export function installAgentSkill(): Promise<AgentSkill> {
  return commands.installAgentSkill();
}

export const AFTER_CAPTURE_CHOICES: { value: AfterCapture; title: string; hint: string }[] = [
  {
    value: "quickAccess",
    title: "Show Quick Access",
    hint: "A small preview in the corner with Copy, Annotate, Pin and more. It goes away by itself.",
  },
  {
    value: "editor",
    title: "Open the editor",
    hint: "Go straight to annotating every capture.",
  },
  {
    value: "nothing",
    title: "Do nothing",
    hint: "Save quietly. Find the capture in the Library or the tray's Show last capture.",
  },
];

export type Hotkeys = Hotkeys_Serialize;

export type HotkeysUpdate = Omit<HotkeysUpdate_Serialize, "settings"> & { settings: Settings };

export function getSettings(): Promise<Settings> {
  return commands.getSettings();
}

export function setSaveFolder(path: string): Promise<Settings> {
  return commands.setSaveFolder(path);
}

export function setSaveLayout(layout: SaveLayout): Promise<Settings> {
  return commands.setSaveLayout(layout);
}

export function setPreferences(preferences: PreferencesUpdate): Promise<Settings> {
  return commands.setPreferences(preferences);
}

export function setCopySound(enabled: boolean): Promise<Settings> {
  return commands.setCopySound(enabled);
}

export function setCopySoundVolume(volume: number): Promise<Settings> {
  return commands.setCopySoundVolume(volume);
}

export function previewCopySound(): Promise<null> {
  return commands.previewCopySound();
}

export function getEditorPreferences(): Promise<EditorPreferences> {
  return commands.getEditorPreferences();
}

export function setEditorPreferences(before: EditorPreferences, preferences: EditorPreferences): Promise<EditorPreferences> {
  return commands.setEditorPreferences(
    before as unknown as EditorPreferences_Deserialize,
    preferences as unknown as EditorPreferences_Deserialize,
  );
}

export function setBackdropPresets<B>(presets: BackdropPreset<B>[]): Promise<BackdropPreset[]> {
  return commands.setBackdropPresets(
    presets as unknown as GeneratedBackdropPreset[],
  );
}

export function setFavoriteColors(colors: string[]): Promise<string[]> {
  return commands.setFavoriteColors(colors);
}

export function setAutoBackdrop(enabled: boolean): Promise<Settings> {
  return commands.setAutoBackdrop(enabled);
}

export function setShowPointer(enabled: boolean): Promise<Settings> {
  return commands.setShowPointer(enabled);
}

export function getAutostart(): Promise<boolean> {
  return commands.getAutostart();
}

export function setAutostart(enabled: boolean): Promise<boolean> {
  return commands.setAutostart(enabled);
}

export function setHotkeys(hotkeys: Hotkeys): Promise<HotkeysUpdate> {
  return commands.setHotkeys(hotkeys);
}

export function hotkeyProblems(): Promise<string[]> {
  return commands.hotkeyProblems();
}

export function pauseHotkeys(): Promise<void> {
  return commands.pauseHotkeys();
}

export function resumeHotkeys(): Promise<void> {
  return commands.resumeHotkeys();
}

export async function chooseFolder(defaultPath?: string): Promise<string | null> {
  const picked = await open({
    directory: true,
    multiple: false,
    defaultPath,
    title: "Choose where Grab-it saves captures",
  });
  return typeof picked === "string" ? picked : null;
}

export function testAiConnection(draft: AiPreferences): Promise<string> {
  return commands.aiTestConnection(draft);
}

export function redescribeAll(): Promise<void> {
  return commands.aiRedescribeAll().then(() => undefined);
}

export function aiCaptureCount(waiting: boolean): Promise<number> {
  return commands.aiCaptureCount(waiting);
}
