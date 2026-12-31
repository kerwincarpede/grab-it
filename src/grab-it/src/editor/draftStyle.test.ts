import { describe, expect, it } from "vitest";
import { draftStyle, type DraftLook } from "./draftStyle";
import { LINE_HEIGHT } from "./orient";

const draft = (look: Partial<DraftLook> = {}, value = "Hello", scale = 1) =>
  draftStyle({ kind: "text", color: "#e5484d", fontSize: 30, look: "plain", value, at: { x: 100, y: 80 }, scale, ...look });

describe("the box text is typed in", () => {
  it("sits where the text will, at the size and colour it will have", () => {
    expect(draft()).toMatchObject({ left: 100, top: 80, fontSize: 30, height: 30, padding: 0, color: "#e5484d", lineHeight: 1 });
    expect(draft()).not.toHaveProperty("background");
    expect(draft({}, "Hello", 2)).toMatchObject({ fontSize: 60, height: 60 });
  });

  it("stays readable on a capture shown very small", () => {
    expect(draft({}, "Hello", 0.1).fontSize).toBe(12);
  });

  it("grows with each line", () => {
    expect(draft({}, "One\nTwo")).toMatchObject({ lineHeight: LINE_HEIGHT, height: 75 });
  });

  it("wears the text's own style", () => {
    expect(draft({ look: "pill" })).toMatchObject({ background: "#e5484d", color: "#ffffff" });
    expect(draft({ look: "outline" }).WebkitTextStroke).toMatch(/px #ffffff$/);
    expect(draft({ look: "shadow" }).textShadow).toContain("9px");
    expect(draft({ kind: "callout" })).toMatchObject({ background: "#ffffff", color: "#e5484d" });
    expect(draft({ kind: "callout", look: "pill" }).background).toBe("#e5484d");
    expect(draft({ kind: "keycap" })).toMatchObject({ background: "#e5484d", color: "#ffffff" });
  });
});
