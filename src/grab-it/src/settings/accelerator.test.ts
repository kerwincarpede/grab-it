import { describe, expect, it } from "vitest";
import { acceleratorFromEvent, acceleratorKeys, worksEverywhere, type KeyPress } from "./accelerator";

function press(code: string, key: string, mods: Partial<KeyPress> = {}): KeyPress {
  return { code, key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods };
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

  it("uses the physical key, not the shifted character", () => {
    expect(
      acceleratorFromEvent(press("Digit2", "@", { shiftKey: true, metaKey: true }), true),
    ).toBe("Shift+Cmd+2");
    expect(acceleratorFromEvent(press("KeyS", "S", { ctrlKey: true, shiftKey: true }))).toBe(
      "Ctrl+Shift+S",
    );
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
    expect(acceleratorFromEvent(press("ArrowUp", "ArrowUp", { ctrlKey: true }))).toBe("Ctrl+Up");
    expect(acceleratorFromEvent(press("Numpad5", "5", { altKey: true }))).toBe("Alt+Numpad5");
  });

  it("names the modifiers as each platform does", () => {
    const all = press("KeyA", "a", { ctrlKey: true, altKey: true, shiftKey: true, metaKey: true });
    expect(acceleratorFromEvent(all)).toBe("Ctrl+Alt+Shift+Super+A");
    expect(acceleratorFromEvent(all, true)).toBe("Ctrl+Option+Shift+Cmd+A");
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
