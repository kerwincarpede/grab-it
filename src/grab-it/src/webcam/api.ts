import { invoke } from "@tauri-apps/api/core";
import {
  DEFAULT_RECORDING,
  WEBCAM_BACKGROUNDS,
  WEBCAM_SHAPES,
  type WebcamBackground,
  type WebcamShape,
} from "../settings/api";

export interface WebcamOptions {
  shape: WebcamShape;
  mirror: boolean;
  camera: string | null;
  background: WebcamBackground;
  blur: number;
  color: string;
}

function blurAmount(value: string | null): number {
  const amount = value === null || value.trim() === "" ? Number.NaN : Number(value);
  return Number.isInteger(amount) && amount >= 1 && amount <= 100 ? amount : DEFAULT_RECORDING.webcamBlur;
}

function backgroundColor(value: string | null): string {
  return value !== null && /^[0-9a-f]{6}$/i.test(value) ? `#${value.toLowerCase()}` : DEFAULT_RECORDING.webcamBackgroundColor;
}

export function webcamOptions(hash: string): WebcamOptions {
  const query = new URLSearchParams(hash.split("?")[1] ?? "");
  const camera = query.get("camera");
  const shape = WEBCAM_SHAPES.find((choice) => choice.value === query.get("shape"))?.value;
  return {
    shape: shape ?? "squircle",
    mirror: query.get("mirror") !== "0",
    camera: camera === null || camera === "" ? null : camera,
    background: WEBCAM_BACKGROUNDS.find((choice) => choice.value === query.get("background"))?.value ?? "none",
    blur: blurAmount(query.get("blur")),
    color: backgroundColor(query.get("color")),
  };
}

export const MASK_SIZE = 256;

export async function segmentFrame(frame: Uint8ClampedArray): Promise<Uint8Array> {
  const mask = await invoke<ArrayBuffer>("webcam_segment", new Uint8Array(frame.buffer, frame.byteOffset, frame.byteLength));
  return new Uint8Array(mask);
}

export function blurPixels(amount: number): number {
  return Math.round((Math.min(Math.max(amount, 1), 100) / 100) * MAX_BLUR_PX * 10) / 10;
}

const MAX_BLUR_PX = 24;

const VIDEO: MediaTrackConstraints = { width: { ideal: 720 }, height: { ideal: 720 } };

export function cameraConstraints(camera: string | null): MediaStreamConstraints {
  return {
    audio: false,
    video: camera === null ? VIDEO : { ...VIDEO, deviceId: { exact: camera } },
  };
}

export async function openCamera(camera: string | null): Promise<MediaStream> {
  const media = typeof navigator === "undefined" ? undefined : navigator.mediaDevices;
  if (!media || typeof media.getUserMedia !== "function") {
    throw new Error("This window cannot use the camera.");
  }
  try {
    return await media.getUserMedia(cameraConstraints(camera));
  } catch (err) {
    if (camera === null) throw err;
    return media.getUserMedia(cameraConstraints(null));
  }
}

export function reopenCamera(camera: string | null): Promise<MediaStream> {
  return navigator.mediaDevices.getUserMedia(cameraConstraints(camera));
}

export const CAMERA_DISCONNECTED = "Camera disconnected";

export function cameraProblem(err: unknown): string {
  const name = typeof err === "object" && err !== null && "name" in err ? String(err.name) : "";
  switch (name) {
    case "NotAllowedError":
    case "SecurityError":
      return "Camera not allowed";
    case "NotFoundError":
    case "OverconstrainedError":
      return "No camera found";
    case "NotReadableError":
      return "Camera in use";
    default:
      return "Camera unavailable";
  }
}
