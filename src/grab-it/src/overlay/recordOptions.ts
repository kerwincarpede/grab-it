import {
  RECORDING_COUNTDOWNS,
  recordsMicrophone,
  recordsSystemSound,
  type Camera,
  type Microphone,
  type RecordingAudio,
  type RecordingSettings,
} from "../settings/api";

export function audioWith(microphone: boolean, system: boolean): RecordingAudio {
  if (microphone && system) return "both";
  if (microphone) return "microphone";
  if (system) return "system";
  return "none";
}

export type MicrophoneChoice = { kind: "none" } | { kind: "default" } | { kind: "device"; id: string };

export function withMicrophone(recording: RecordingSettings, choice: MicrophoneChoice): RecordingSettings {
  const system = recordsSystemSound(recording.audio);
  if (choice.kind === "none") return { ...recording, audio: audioWith(false, system) };
  return {
    ...recording,
    audio: audioWith(true, system),
    microphone: choice.kind === "device" ? choice.id : null,
  };
}

export function withSystemSound(recording: RecordingSettings, on: boolean): RecordingSettings {
  return { ...recording, audio: audioWith(recordsMicrophone(recording.audio), on) };
}

export function nextCountdown(seconds: number): number {
  const at = RECORDING_COUNTDOWNS.indexOf(seconds as (typeof RECORDING_COUNTDOWNS)[number]);
  return RECORDING_COUNTDOWNS[(at + 1) % RECORDING_COUNTDOWNS.length];
}

export const COUNTDOWN_USE = "Waits off, 3, 5 or 10 s before recording starts.";

export function countdownText(seconds: number): { text: string; label: string } {
  return seconds === 0
    ? { text: "Off", label: "No countdown" }
    : { text: `${seconds} s`, label: `Countdown ${seconds} s` };
}

export function microphoneLabel(recording: RecordingSettings, microphones: Microphone[]): string {
  if (!recordsMicrophone(recording.audio)) return "No microphone";
  if (recording.microphone === null) return "Default microphone";
  return microphones.find((mic) => mic.id === recording.microphone)?.name ?? "Saved microphone";
}

export type CameraChoice = { kind: "none" } | { kind: "default" } | { kind: "device"; id: string };

export function withCamera(recording: RecordingSettings, choice: CameraChoice): RecordingSettings {
  if (choice.kind === "none") return { ...recording, showWebcam: false };
  return { ...recording, showWebcam: true, camera: choice.kind === "device" ? choice.id : null };
}

export function cameraLabel(recording: RecordingSettings, cameras: Camera[]): string {
  if (!recording.showWebcam) return "No webcam";
  if (recording.camera === null) return "Default camera";
  return cameras.find((camera) => camera.id === recording.camera)?.name ?? "Saved camera";
}

export function perceivedLevel(level: number): number {
  if (!(level > 0)) return 0;
  const decibels = 20 * Math.log10(Math.min(1, level));
  return Math.max(0, Math.min(1, (decibels + 60) / 60));
}

const POPUP_GAP = 6;

export function opensUp(
  preferUp: boolean,
  anchor: { top: number; bottom: number },
  viewportHeight: number,
  height: number,
): boolean {
  const below = viewportHeight - anchor.bottom - POPUP_GAP;
  const above = anchor.top - POPUP_GAP;
  if (preferUp) return above >= height || above >= below;
  return below < height && above > below;
}

const SCREEN_MARGIN = 8;

export interface PopupPlacement {
  top: number;
  left: number;
  up: boolean;
  maxHeight: number | null;
}

export function placePopup(
  anchor: { top: number; bottom: number; left: number; right: number },
  size: { width: number; height: number },
  viewport: { width: number; height: number },
  preferUp: boolean,
  align: "start" | "end",
): PopupPlacement {
  const room = viewport.height - 2 * SCREEN_MARGIN;
  const height = Math.min(size.height, room);
  const up = opensUp(preferUp, anchor, viewport.height, height);
  const wanted = up ? anchor.top - POPUP_GAP - height : anchor.bottom + POPUP_GAP;
  const top = Math.max(SCREEN_MARGIN, Math.min(wanted, viewport.height - SCREEN_MARGIN - height));
  const across = align === "end" ? anchor.right - size.width : anchor.left;
  const left = Math.max(SCREEN_MARGIN, Math.min(across, viewport.width - SCREEN_MARGIN - size.width));
  return { top, left, up, maxHeight: size.height > room ? room : null };
}
