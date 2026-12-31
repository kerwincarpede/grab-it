import { afterEach, describe, expect, it, vi } from "vitest";
import { chooseRecording, probeVideo } from "./sources";

const dialog = vi.hoisted(() => ({ open: vi.fn<(options: unknown) => Promise<unknown>>() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: dialog.open }));

const api = vi.hoisted(() => ({ fromBlob: false, pickRecording: vi.fn<(path: string) => Promise<Blob>>(async () => new Blob(["x"], { type: "video/mp4" })) }));
vi.mock("./api", () => ({
  playsFromBlob: () => api.fromBlob,
  pickRecording: api.pickRecording,
  videoSrc: (path: string) => `grab-it-video://localhost${path}`,
}));

let sources: string[] = [];

function answerWith(event: "loadedmetadata" | "error", meta: { duration?: number; videoWidth?: number; videoHeight?: number } = {}) {
  vi.spyOn(HTMLMediaElement.prototype, "src", "set").mockImplementation(function (this: HTMLMediaElement, value: string) {
    sources.push(value);
    for (const [name, held] of Object.entries(meta)) Object.defineProperty(this, name, { value: held });
    queueMicrotask(() => this.dispatchEvent(new Event(event)));
  });
}

afterEach(() => {
  sources = [];
  api.fromBlob = false;
  api.pickRecording.mockClear();
});

describe("chooseRecording", () => {
  it("asks for one MP4 in the recordings folder", async () => {
    dialog.open.mockResolvedValue("/videos/b.mp4");
    expect(await chooseRecording("/videos")).toBe("/videos/b.mp4");
    expect(dialog.open).toHaveBeenCalledWith(expect.objectContaining({ multiple: false, defaultPath: "/videos", filters: [{ name: "Recordings", extensions: ["mp4"] }] }));
  });

  it("gives nothing when cancelled", async () => {
    dialog.open.mockResolvedValue(null);
    expect(await chooseRecording("/videos")).toBeNull();
  });
});

describe("probeVideo", () => {
  it("reads the length in whole milliseconds and the size", async () => {
    answerWith("loadedmetadata", { duration: 2.0336, videoWidth: 1280, videoHeight: 720 });
    expect(await probeVideo("/b.mp4")).toEqual({ durationMs: 2034, width: 1280, height: 720 });
    expect(sources).toEqual(["grab-it-video://localhost/b.mp4"]);
    expect(api.pickRecording).not.toHaveBeenCalled();
  });

  it.each([
    ["a length", { duration: Number.POSITIVE_INFINITY, videoWidth: 1280, videoHeight: 720 }],
    ["a picture", { duration: 2, videoWidth: 0, videoHeight: 0 }],
  ])("refuses a file without %s", async (_, meta) => {
    answerWith("loadedmetadata", meta);
    await expect(probeVideo("/b.mp4")).rejects.toThrow("the recording has no video");
  });

  it("plays a blob on Linux, and lets it go even when the file cannot be played", async () => {
    api.fromBlob = true;
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:b");
    const revoke = vi.spyOn(URL, "revokeObjectURL").mockReturnValue(undefined);
    answerWith("error");
    await expect(probeVideo("/b.mp4")).rejects.toThrow("the recording cannot be played");
    expect(api.pickRecording).toHaveBeenCalledWith("/b.mp4");
    expect(sources).toEqual(["blob:b"]);
    expect(revoke).toHaveBeenCalledWith("blob:b");
  });
});
