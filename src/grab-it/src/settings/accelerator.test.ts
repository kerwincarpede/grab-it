import { describe, expect, it } from "vitest";
import {
  acceleratorFromEvent as fromEvent,
  acceleratorKeys,
  worksEverywhere,
  type KeyPress,
  type Platform,
} from "./accelerator";

const acceleratorFromEvent = (event: KeyPress, platform: Platform = "linux") => fromEvent(event, platform);

function press(code: string, key: string, mods: Partial<KeyPress> = {}): KeyPress {
  return { code, key, keyCode: 0, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods };
}

describe("acceleratorFromEvent", () => {
  it("names Pause and ScrollLock", () => {
    expect(acceleratorFromEvent(press("Pause", "Pause"))).toBe("Pause");
    expect(acceleratorFromEvent(press("ScrollLock", "ScrollLock", { shiftKey: true }))).toBe("Shift+ScrollLock");
  });

  it("names PrintScreen with modifiers", () => {
    expect(acceleratorFromEvent(press("PrintScreen", "PrintScreen"))).toBe("PrintScreen");
    expect(acceleratorFromEvent(press("PrintScreen", "PrintScreen", { altKey: true }))).toBe(
      "Alt+PrintScreen",
    );
    expect(acceleratorFromEvent(press("PrintScreen", "PrintScreen", { ctrlKey: true }))).toBe(
      "Ctrl+PrintScreen",
    );
  });

  it("names the key, not the shifted character", () => {
    expect(
      acceleratorFromEvent(press("Digit2", "@", { shiftKey: true, metaKey: true }), "mac"),
    ).toBe("Shift+Cmd+2");
    expect(acceleratorFromEvent(press("KeyS", "S", { ctrlKey: true, shiftKey: true }))).toBe(
      "Ctrl+Shift+S",
    );
  });

  it.each([
    ["the French A", "KeyQ", "a", {}, "Ctrl+A"],
    ["the French M", "Semicolon", "m", {}, "Ctrl+M"],
    ["the French 2", "Digit2", "é", {}, "Ctrl+2"],
    ["the French comma", "KeyM", ",", {}, "Ctrl+,"],
    ["the German Z", "KeyY", "Z", { shiftKey: true }, "Ctrl+Shift+Z"],
    ["the US minus with Shift", "Minus", "_", { shiftKey: true }, "Ctrl+Shift+-"],
    ["the Russian Ф, by its place", "KeyA", "ф", {}, "Ctrl+A"],
    ["the Turkish ı", "KeyI", "ı", {}, "Ctrl+I"],
  ])("names %s on Linux by what the key types", (_, code, key, mods, accelerator) => {
    expect(acceleratorFromEvent(press(code, key, { ctrlKey: true, ...mods }))).toBe(accelerator);
  });

  it.each([
    ["the German ö", "Semicolon", "ö", false],
    ["the French closing bracket", "Minus", ")", false],
    ["the French question mark", "KeyM", "?", true],
    ["the Russian ж", "Semicolon", "ж", false],
    ["a dead key", "BracketLeft", "Dead", false],
  ])("takes no name for %s on Linux, rather than that of another key", (_, code, key, shiftKey) => {
    expect(acceleratorFromEvent(press(code, key, { ctrlKey: true, shiftKey }))).toBeNull();
  });

  it.each([
    ["the French A", "KeyQ", "a", 0x41, "Ctrl+A"],
    ["the German ö", "Semicolon", "ö", 0xc0, "Ctrl+`"],
    ["the Russian Ф", "KeyA", "ф", 0x41, "Ctrl+A"],
    ["the French 2", "Digit2", "é", 0x32, "Ctrl+2"],
    ["the key beside the left Shift", "IntlBackslash", "<", 0xe2, null],
  ])("names %s on Windows by the key Windows will listen for", (_, code, key, keyCode, accelerator) => {
    expect(acceleratorFromEvent(press(code, key, { ctrlKey: true, keyCode }), "windows")).toBe(accelerator);
  });

  it("names the place of a key on a Mac, where a hotkey is a place", () => {
    expect(acceleratorFromEvent(press("KeyQ", "a", { ctrlKey: true }), "mac")).toBe("Ctrl+Q");
    expect(acceleratorFromEvent(press("Semicolon", "ö", { metaKey: true }), "mac")).toBe("Cmd+;");
  });

  it("waits while only modifiers are held", () => {
    expect(acceleratorFromEvent(press("ShiftLeft", "Shift", { shiftKey: true }))).toBeNull();
    expect(acceleratorFromEvent(press("ControlLeft", "Control", { ctrlKey: true }))).toBeNull();
  });

  it("ignores keys that cannot be hotkeys", () => {
    expect(acceleratorFromEvent(press("IntlRo", "ろ"))).toBeNull();
  });

  it("supports function keys and arrows", () => {
    expect(acceleratorFromEvent(press("F12", "F12", { altKey: true }))).toBe("Alt+F12");
    expect(acceleratorFromEvent(press("F13", "Unidentified"))).toBe("F13");
    expect(acceleratorFromEvent(press("Unidentified", "F13"))).toBe("F13");
    expect(acceleratorFromEvent(press("ArrowUp", "ArrowUp", { ctrlKey: true }))).toBe("Ctrl+Up");
    expect(acceleratorFromEvent(press("Numpad5", "5", { altKey: true }))).toBe("Alt+Numpad5");
  });

  it("names the modifiers as each platform does", () => {
    const all = press("KeyA", "a", { ctrlKey: true, altKey: true, shiftKey: true, metaKey: true });
    expect(acceleratorFromEvent(all)).toBe("Ctrl+Alt+Shift+Super+A");
    expect(acceleratorFromEvent(all, "mac")).toBe("Ctrl+Option+Shift+Cmd+A");
  });
});

describe("worksEverywhere", () => {
  it.each(["S", "Shift+S", "Enter", "Space", "Backspace", "Shift+Up", "Numpad5", "Insert", "Shift+Insert"])("refuses %s, which people type", (keys) => {
    expect(worksEverywhere(keys)).toBe(false);
  });

  it.each(["PrintScreen", "Shift+PrintScreen", "Pause", "ScrollLock", "Shift+Pause", "F9", "Ctrl+S", "Option+Up", "Super+2", "Cmd+Shift+A"])("takes %s", (keys) => {
    expect(worksEverywhere(keys)).toBe(true);
  });
});

describe("acceleratorKeys", () => {
  it("splits an accelerator into its keys", () => {
    expect(acceleratorKeys("Ctrl+Shift+PrintScreen")).toEqual(["Ctrl", "Shift", "PrintScreen"]);
    expect(acceleratorKeys("PrintScreen")).toEqual(["PrintScreen"]);
    expect(acceleratorKeys("")).toEqual([]);
  });
});
