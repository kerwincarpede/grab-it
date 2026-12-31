import { describe, expect, it } from "vitest";
import { exportChoices, fitsGif } from "./exportChoices";

describe("exportChoices", () => {
  const sizes = (width: number, height: number) => exportChoices({ width, height }, null).map((choice) => `${choice.format} ${choice.width}×${choice.height}`);

  it("offers the full size first, two smaller ones, and two GIFs", () => {
    expect(sizes(1920, 1080)).toEqual(["mp4 1920×1080", "mp4 1280×720", "mp4 720×406", "gif 1280×720", "gif 640×360"]);
  });

  it("leaves out sizes a small recording does not reach", () => {
    expect(sizes(640, 360)).toEqual(["mp4 640×360", "gif 640×360"]);
  });
});

describe("fitsGif", () => {
  it("takes up to a minute", () => {
    expect([0, 1, 60_000, 60_001].map(fitsGif)).toEqual([false, true, true, false]);
  });
});
