import { describe, expect, it } from "vitest";
import { exportShare, stageText, timeLeftMs, timeLeftText } from "./exportProgress";

describe("exportShare", () => {
  it("leaves room for the sound after an MP4's frames, and more for writing a GIF", () => {
    expect(exportShare({ stage: "frames", done: 0, total: 0 }, "mp4")).toBe(0);
    expect(exportShare({ stage: "frames", done: 100, total: 100 }, "mp4")).toBeCloseTo(0.95);
    expect(exportShare({ stage: "sound", done: 50, total: 100 }, "mp4")).toBeCloseTo(0.975);
    expect(exportShare({ stage: "frames", done: 100, total: 100 }, "gif")).toBeCloseTo(0.6);
    expect(exportShare({ stage: "gif", done: 120, total: 100 }, "gif")).toBeCloseTo(1);
  });
});

describe("timeLeftMs", () => {
  const start = { atMs: 1000, share: 0.1 };

  it("follows the pace since the first frame", () => {
    expect(timeLeftMs(start, 11_000, 0.6)).toBeCloseTo(8000);
  });

  it("says nothing before the pace is known, or at the end", () => {
    expect(timeLeftMs(null, 11_000, 0.6)).toBeNull();
    expect(timeLeftMs(start, 2500, 0.6)).toBeNull();
    expect(timeLeftMs(start, 11_000, 0.12)).toBeNull();
    expect(timeLeftMs(start, 11_000, 1)).toBeNull();
  });
});

describe("timeLeftText", () => {
  it.each([
    [null, null],
    [4200, "A few seconds left"],
    [11_000, "About 15 s left"],
    [59_000, "About 60 s left"],
    [80_000, "About 1 min left"],
    [150_000, "About 3 min left"],
    [3_600_000, "About 1 h left"],
    [5_400_000, "About 1 h 30 min left"],
  ])("rounds %s to %s", (leftMs, text) => {
    expect(timeLeftText(leftMs)).toBe(text);
  });
});

describe("stageText", () => {
  it("names each stage", () => {
    expect((["frames", "sound", "gif"] as const).map(stageText)).toEqual(["Exporting…", "Adding sound…", "Writing the GIF…"]);
  });
});
