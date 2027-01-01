import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { undoTypingWithKeys } from "./textUndo";

describe("undoTypingWithKeys", () => {
  let ran: string[];
  let stop: () => void;

  const field = (html: string) => {
    document.body.innerHTML = html;
    return document.body.firstElementChild as HTMLElement;
  };
  const press = (target: HTMLElement, init: KeyboardEventInit) =>
    target.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ctrlKey: true, ...init }));

  beforeEach(() => {
    ran = [];
    document.execCommand = vi.fn((command: string) => ran.push(command) > 0);
    stop = undoTypingWithKeys("Linux x86_64");
  });

  afterEach(() => {
    stop();
    document.body.innerHTML = "";
    Reflect.deleteProperty(document, "execCommand");
  });

  it.each(["<textarea></textarea>", "<input>", '<input type="search">', '<input type="number">'])("undoes and redoes typing in %s", (html) => {
    const typing = field(html);
    expect(press(typing, { key: "z" })).toBe(false);
    press(typing, { key: "Z", shiftKey: true });
    press(typing, { key: "y" });
    press(typing, { key: "я", code: "KeyZ" });
    expect(ran).toEqual(["undo", "redo", "redo", "undo"]);
  });

  it("leaves the keys to the window outside a text field, and to a field that took them", () => {
    expect(press(field('<input type="range">'), { key: "z" })).toBe(true);
    expect(press(field("<button></button>"), { key: "z" })).toBe(true);
    const typing = field("<input>");
    press(typing, { key: "z", altKey: true });
    press(typing, { key: "a" });
    typing.addEventListener("keydown", (event) => event.preventDefault());
    press(typing, { key: "z" });
    expect(ran).toEqual([]);
  });

  it.each(["MacIntel", "Win32"])("leaves it to the webview on %s", (platform) => {
    stop();
    stop = undoTypingWithKeys(platform);
    press(field("<input>"), { key: "z" });
    expect(ran).toEqual([]);
  });
});
