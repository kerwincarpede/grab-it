import { describe, expect, it } from "vitest";
import { filmTiles, hiddenEnds, hiddenPx, sourceName } from "./film";

const clip = { atMs: 0, startMs: 0, endMs: 10_000, sourceMs: 10_000 };

describe("a clip's pictures", () => {
  it("shows the frame nearest the middle of each tile", () => {
    const tiles = filmTiles(clip, 5, 100, { startMs: 0, endMs: 10_000, width: 500 });
    expect(tiles.map((tile) => tile.frame)).toEqual([0, 1, 2, 3, 4]);
    expect(tiles.map((tile) => tile.x)).toEqual([0, 100, 200, 300, 400]);
  });

  it("starts from the part of the recording the clip keeps", () => {
    const kept = { atMs: 2000, startMs: 6000, endMs: 10_000, sourceMs: 10_000 };
    expect(filmTiles(kept, 10, 100, { startMs: 0, endMs: 10_000, width: 500 }).map((tile) => tile.frame)).toEqual([7, 9]);
  });

  it("draws only the tiles in view, however far the timeline is zoomed in", () => {
    const tiles = filmTiles({ atMs: 0, startMs: 0, endMs: 3_600_000, sourceMs: 3_600_000 }, 24, 80, { startMs: 1_800_000, endMs: 1_802_000, width: 800 });
    expect(tiles.length).toBeLessThanOrEqual(11);
    expect(new Set(tiles.map((tile) => tile.frame))).toEqual(new Set([12]));
  });

  it("draws nothing for a clip out of view or a timeline without a size", () => {
    expect(filmTiles({ ...clip, atMs: 20_000 }, 5, 100, { startMs: 0, endMs: 10_000, width: 500 })).toEqual([]);
    expect(filmTiles(clip, 5, 100, { startMs: 0, endMs: 0, width: 0 })).toEqual([]);
    expect(filmTiles(clip, 0, 100, { startMs: 0, endMs: 10_000, width: 500 })).toEqual([]);
  });

  it("names a recording without its month folder and extension", () => {
    expect(sourceName("2026-03/2026-03-07 09-05-01.mp4")).toBe("2026-03-07 09-05-01");
  });
});

describe("hiddenPx", () => {
  const view = { startMs: 4000, endMs: 6000, width: 1000 };

  it("is the part of a clip left of the view, leaving room for its label", () => {
    expect(hiddenPx(3000, 10_000, view)).toBe(500);
    expect(hiddenPx(4500, 1000, view)).toBe(0);
    expect(hiddenPx(3000, 1100, view)).toBe(478);
    expect(hiddenPx(3990, 20, view)).toBe(0);
  });

  it("is nothing before the timeline has a size", () => {
    expect(hiddenPx(0, 1000, null)).toBe(0);
    expect(hiddenPx(0, 1000, { startMs: 0, endMs: 0, width: 0 })).toBe(0);
  });
});

describe("hiddenEnds", () => {
  it("is how far a clip reaches past each end of the view", () => {
    const view = { startMs: 4000, endMs: 6000, width: 1000 };
    expect(hiddenEnds(3000, 10_000, view)).toEqual({ start: 500, end: 3500 });
    expect(hiddenEnds(5000, 1100, view)).toEqual({ start: 0, end: 50 });
    expect(hiddenEnds(4500, 1000, view)).toEqual({ start: 0, end: 0 });
    expect(hiddenEnds(3000, 10_000, null)).toEqual({ start: 0, end: 0 });
  });
});
