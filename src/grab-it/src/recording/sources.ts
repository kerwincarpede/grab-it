import { open } from "@tauri-apps/plugin-dialog";
import { playsFromBlob, videoSrc } from "./api";
import { holdRecording } from "./recordingFiles";

export interface SourceMeta {
  durationMs: number;
  width: number;
  height: number;
}

export async function chooseRecording(folder: string): Promise<string | null> {
  const picked = await open({
    multiple: false,
    directory: false,
    title: "Add a recording",
    defaultPath: folder,
    filters: [{ name: "Recordings", extensions: ["mp4"] }],
  });
  return typeof picked === "string" ? picked : null;
}

export async function probeVideo(path: string): Promise<SourceMeta> {
  const held = playsFromBlob() ? holdRecording(path) : null;
  const video = document.createElement("video");
  video.preload = "metadata";
  video.muted = true;
  try {
    const src = held ? await held.url : videoSrc(path);
    return await new Promise<SourceMeta>((resolve, reject) => {
      video.onloadedmetadata = () => {
        const durationMs = Number.isFinite(video.duration) ? Math.round(video.duration * 1000) : 0;
        if (durationMs <= 0 || video.videoWidth <= 0 || video.videoHeight <= 0) reject(new Error("the recording has no video"));
        else resolve({ durationMs, width: video.videoWidth, height: video.videoHeight });
      };
      video.onerror = () => reject(new Error("the recording cannot be played"));
      video.src = src;
    });
  } finally {
    video.removeAttribute("src");
    held?.release();
  }
}
