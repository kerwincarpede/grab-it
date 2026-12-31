import { describe, expect, it } from "vitest";
import { gapOf, type Clip } from "./clips";
import { nextStart, opened } from "./openOrder";

const SOURCES = ["a", "b", "c", "d"];
const after = (...ready: string[]) => opened(SOURCES, "b", (source) => ready.includes(source));

describe("opening a sequence's recordings", () => {
  it("opens the one on show first, then the others one at a time", () => {
    expect(after()).toEqual(["b"]);
    expect(after("b")).toEqual(["a", "b"]);
    expect(after("b", "a")).toEqual(["a", "b", "c"]);
    expect(after("b", "a", "c")).toEqual(SOURCES);
    expect(after(...SOURCES)).toEqual(SOURCES);
  });

  it("keeps what is open when a recording that is not ready comes on show", () => {
    expect(opened(SOURCES, "d", (source) => source === "a" || source === "b")).toEqual(["a", "b", "d"]);
  });
});

describe("where a waiting recording rests", () => {
  const clip = (source: string, startMs: number): Clip => ({ id: `${source}-${startMs}`, source, startMs, endMs: startMs + 1000 });
  const clips = [clip("a", 0), clip("b", 2000), gapOf("g", 500), clip("a", 7000)];

  it("is the first frame of its next clip, or nowhere once it has none left", () => {
    expect(nextStart(clips, -1, "b")).toBe(2000);
    expect(nextStart(clips, 0, "a")).toBe(7000);
    expect(nextStart(clips, 1, "b")).toBeNull();
    expect(nextStart(clips, 3, "a")).toBeNull();
  });
});
