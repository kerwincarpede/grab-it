import { shortcutKey } from "../app/shortcutKey";

const BUTTON_INPUTS = ["range", "checkbox", "radio", "button", "color", "file"];

export function isEditingText(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable || target.matches("textarea, select")) return true;
  return target instanceof HTMLInputElement && !BUTTON_INPUTS.includes(target.type);
}

export function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.matches("input, textarea, select") || target.closest('[role="dialog"]') !== null || target.isContentEditable;
}

type Key = Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "metaKey" | "shiftKey"> & { code?: string };

export function editsClip({ key, code, altKey, ctrlKey, metaKey, shiftKey }: Key): boolean {
  if (ctrlKey || metaKey) return !altKey && !shiftKey && shortcutKey({ key, code }) === "d";
  if (altKey) return key === "ArrowLeft" || key === "ArrowRight";
  return key === "Delete" || key === "Backspace";
}

export function onTimelineItem(target: EventTarget | null): target is HTMLElement {
  return target instanceof HTMLElement && target.matches('[role="option"], [role="button"]');
}

export function takesSpace(target: EventTarget | null, reachedByTab: boolean): boolean {
  if (isEditingText(target)) return true;
  if (!(target instanceof Element)) return false;
  if (target.closest('[role="menu"]')) return true;
  return reachedByTab && target.matches("button, input:not([type='range'])");
}
