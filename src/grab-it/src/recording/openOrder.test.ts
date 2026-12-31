import { describe, expect, it } from "vitest";
import { opened } from "./openOrder";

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
