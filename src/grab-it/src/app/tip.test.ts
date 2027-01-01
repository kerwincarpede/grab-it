import { describe, expect, it, vi } from "vitest";
import { placeTip, splitTip, tip } from "./tip";

describe("tip", () => {
  it("names an action and its key", () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Linux x86_64");
    expect(tip("Undo", "Mod+Z")).toBe("Undo (Ctrl+Z)");
    vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
    expect(tip("Undo", "Mod+Z")).toBe("Undo (⌘Z)");
  });

  it("splits the key from the name again, but not other brackets", () => {
    expect(splitTip("Undo (Ctrl+Z)")).toEqual({ name: "Undo", key: "Ctrl+Z" });
    expect(splitTip("Undo (⌘Z)")).toEqual({ name: "Undo", key: "⌘Z" });
    expect(splitTip("Add a track")).toEqual({ name: "Add a track", key: null });
    expect(splitTip("Take (missing)")).toEqual({ name: "Take (missing)", key: null });
    expect(splitTip("Image: a.png (click to choose another)")).toEqual({ name: "Image: a.png (click to choose another)", key: null });
  });
});

describe("placeTip", () => {
  const screen = { width: 640, height: 460 };
  const size = { width: 120, height: 28 };

  it("sits centred under what it describes", () => {
    expect(placeTip({ left: 200, top: 10, bottom: 42, width: 40 }, size, screen, null)).toEqual({ left: 160, top: 48 });
  });

  it("stays inside the window at every edge", () => {
    expect(placeTip({ left: 4, top: 10, bottom: 42, width: 40 }, size, screen, null).left).toBe(8);
    expect(placeTip({ left: 600, top: 10, bottom: 42, width: 36 }, size, screen, null).left).toBe(512);
    expect(placeTip({ left: 200, top: 420, bottom: 450, width: 40 }, size, screen, null).top).toBe(386);
    expect(placeTip({ left: 200, top: 0, bottom: 455, width: 40 }, size, screen, null).top).toBe(8);
  });

  it("follows the pointer along something wide", () => {
    expect(placeTip({ left: 0, top: 10, bottom: 42, width: 600 }, size, screen, 400).left).toBe(340);
  });
});
