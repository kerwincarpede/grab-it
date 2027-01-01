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

export function onTimelineItem(target: EventTarget | null): target is HTMLElement {
  return target instanceof HTMLElement && target.matches('[role="option"], [role="button"]');
}

export function takesSpace(target: EventTarget | null, reachedByTab: boolean): boolean {
  if (isEditingText(target)) return true;
  if (!(target instanceof Element)) return false;
  if (target.closest('[role="menu"]')) return true;
  return reachedByTab && target.matches("button, input:not([type='range'])");
}
