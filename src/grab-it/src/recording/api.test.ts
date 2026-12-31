import { invoke } from "@tauri-apps/api/core";
import { describe, expect, it, vi } from "vitest";
import { EXPORT_PLAN_HEADER, exportRecording, onLinux, subtitleFileName, videoSrc, type ExportPlan } from "./api";

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  invoke: vi.fn(async () => "/recordings/clip (edited).mp4"),
}));

describe("videoSrc", () => {
  const linux = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)";
  const mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";

  it("knows Linux from the other systems", () => {
    expect(onLinux(linux)).toBe(true);
    expect(onLinux(mac)).toBe(false);
    expect(onLinux("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/130.0 Edg/130.0")).toBe(false);
  });

  it("is the file itself on Linux, whatever its name holds, and the app's own scheme elsewhere", () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: { convertFileSrc: (path: string, scheme: string) => `${scheme}://localhost/${encodeURIComponent(path)}` } });
    vi.stubGlobal("navigator", { userAgent: linux });
    expect(videoSrc("/home/me/Vidéos/50% #1?.mp4")).toBe("file:///home/me/Vid%C3%A9os/50%25%20%231%3F.mp4");
    vi.stubGlobal("navigator", { userAgent: mac });
    expect(videoSrc("/a.mp4")).toBe("grab-it-video://localhost/%2Fa.mp4");
    vi.unstubAllGlobals();
  });
});

describe("exportRecording", () => {
  const plan: ExportPlan = {
    clips: [{ source: "clip.mp4", startMs: 0, endMs: 5000, sourceWidth: 1920, sourceHeight: 1080, x: 0, y: 0, width: 1920, height: 1080, zooms: [] }],
    width: 1920,
    height: 1080,
    x: 0,
    y: 0,
    videoWidth: 1920,
    videoHeight: 1080,
    backdropBytes: 0,
    removeNoise: false,
  };
  const sent = () => {
    const [, body, options] = vi.mocked(invoke).mock.calls[vi.mocked(invoke).mock.calls.length - 1] as [string, Uint8Array, { headers: Record<string, string> }];
    return { plan: JSON.parse(decodeURIComponent(options.headers[EXPORT_PLAN_HEADER] ?? "")) as ExportPlan, body: Array.from(body) };
  };

  it("sends the overlays' PNGs after the mask, each with its size in the body", async () => {
    await exportRecording(plan, { backdrop: new Uint8Array([1, 2]), mask: new Uint8Array([3]) }, [
      { startMs: 0, endMs: 1500, x: 10, y: 900, width: 400, height: 80, png: new Uint8Array([7, 7, 7]) },
      { startMs: 1500, endMs: 3000, x: 20, y: 900, width: 300, height: 80, png: new Uint8Array([8]) },
    ]);
    const { plan: header, body } = sent();
    expect(body).toEqual([1, 2, 3, 7, 7, 7, 8]);
    expect(header.backdropBytes).toBe(2);
    expect(header.overlays).toEqual([
      { startMs: 0, endMs: 1500, x: 10, y: 900, width: 400, height: 80, bytes: 3 },
      { startMs: 1500, endMs: 3000, x: 20, y: 900, width: 300, height: 80, bytes: 1 },
    ]);
  });

  it("sends overlays alone without a backdrop, and no overlays when there are none", async () => {
    await exportRecording(plan, null, [{ startMs: 0, endMs: 100, x: 0, y: 0, width: 2, height: 2, png: new Uint8Array([5, 6]) }]);
    expect(sent().body).toEqual([5, 6]);
    expect(sent().plan.backdropBytes).toBe(0);
    await exportRecording(plan, null);
    expect(sent().body).toEqual([]);
    expect(sent().plan).not.toHaveProperty("overlays");
  });
});

describe("subtitle files", () => {
  it("are named after the recording, as SRT", () => {
    expect(subtitleFileName("Talk 2026-03-04.mp4")).toBe("Talk 2026-03-04.srt");
    expect(subtitleFileName("talk")).toBe("talk.srt");
  });
});
