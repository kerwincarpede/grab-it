import { describe, expect, it } from "vitest";
import { shortcutDigit, shortcutKey } from "./shortcutKey";

describe("shortcutKey", () => {
  it.each([
    ["Russian", "я", "KeyZ", "z"],
    ["Russian with Shift", "Я", "KeyZ", "z"],
    ["Russian", "х", "BracketLeft", "["],
    ["Russian", "б", "Comma", ","],
    ["Greek", "ψ", "KeyC", "c"],
    ["Hebrew", "ז", "KeyZ", "z"],
    ["Arabic", "لا", "KeyB", "b"],
    ["Thai", "ี", "KeyU", "u"],
  ])("takes the physical key where a %s layout gives %s", (_layout, key, code, expected) => {
    expect(shortcutKey({ key, code })).toBe(expected);
  });

  it.each([
    ["French", "a", "KeyQ", "a"],
    ["German", "z", "KeyY", "z"],
    ["Dvorak", "'", "KeyQ", "'"],
    ["Dvorak", ";", "KeyZ", ";"],
    ["French", "é", "Digit2", "é"],
    ["Turkish", "ı", "KeyI", "ı"],
    ["Mac", "µ", "KeyM", "µ"],
    ["any", "Z", "KeyZ", "z"],
    ["any", "ArrowLeft", "ArrowLeft", "arrowleft"],
    ["Russian", "ё", "Backquote", "ё"],
  ])("keeps what a %s layout shows: %s", (_layout, key, code, expected) => {
    expect(shortcutKey({ key, code })).toBe(expected);
  });
});

describe("shortcutDigit", () => {
  it("takes the digit row with and without Shift, whatever it types", () => {
    expect(shortcutDigit({ key: "&", code: "Digit1", shiftKey: false })).toBe("1");
    expect(shortcutDigit({ key: "1", code: "Digit1", shiftKey: true })).toBe("1");
    expect(shortcutDigit({ key: "٣", code: "Digit3" })).toBe("3");
    expect(shortcutDigit({ key: "4", code: "Numpad4" })).toBe("4");
  });

  it("leaves other keys alone", () => {
    expect(shortcutDigit({ key: "!", code: "Digit1", shiftKey: true })).toBeNull();
    expect(shortcutDigit({ key: "ArrowLeft", code: "Numpad4" })).toBeNull();
    expect(shortcutDigit({ key: "a", code: "KeyA" })).toBeNull();
  });
});
