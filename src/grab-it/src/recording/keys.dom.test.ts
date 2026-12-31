import { beforeEach, describe, expect, it } from "vitest";
import { isEditingText, isTyping, takesSpace } from "./keys";

const find = (selector: string) => document.querySelector(selector);

describe("keys", () => {
  beforeEach(() => {
    document.body.innerHTML = `
      <button id="button"></button>
      <input id="text" type="text" />
      <textarea></textarea>
      <select></select>
      <input id="check" type="checkbox" />
      <input id="range" type="range" />
      <div id="handle" role="slider" tabindex="0"></div>
      <div role="menu"><button id="item"></button></div>
      <div role="dialog"><button id="panel"></button></div>`;
  });

  it("gives Space to a control reached with Tab only", () => {
    for (const selector of ["#button", "#check", "#panel"]) {
      expect(takesSpace(find(selector), false), selector).toBe(false);
      expect(takesSpace(find(selector), true), selector).toBe(true);
    }
  });

  it("always gives Space to text and to an open menu, never to a slider or the page", () => {
    for (const selector of ["#text", "textarea", "select", "#item"]) expect(takesSpace(find(selector), false), selector).toBe(true);
    for (const target of [find("#range"), find("#handle"), document.body, null]) expect(takesSpace(target, true)).toBe(false);
  });

  it("tells typing text from using a control", () => {
    expect(isEditingText(find("#text"))).toBe(true);
    expect(isEditingText(find("#check"))).toBe(false);
    expect(isEditingText(find("#range"))).toBe(false);
    expect(isEditingText(null)).toBe(false);
    expect(isTyping(find("#check"))).toBe(true);
    expect(isTyping(find("#panel"))).toBe(true);
    expect(isTyping(find("#handle"))).toBeFalsy();
    expect(isTyping(null)).toBe(false);
  });
});
