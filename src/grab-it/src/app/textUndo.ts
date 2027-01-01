import { shortcutKey } from "./shortcutKey";

const TEXT_FIELDS = "textarea, input:not([type='range'], [type='color'], [type='checkbox'], [type='radio'], [type='button'], [type='file'])";

function inTextField(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || target.matches(TEXT_FIELDS));
}

function onKeyDown(event: KeyboardEvent) {
  if (event.defaultPrevented || !event.ctrlKey || event.altKey || event.metaKey || !inTextField(event.target)) return;
  const key = shortcutKey(event);
  if (key !== "z" && (key !== "y" || event.shiftKey)) return;
  event.preventDefault();
  document.execCommand(key === "y" || event.shiftKey ? "redo" : "undo");
}

export function undoTypingWithKeys(platform: string): () => void {
  if (!/Linux/i.test(platform)) return () => undefined;
  window.addEventListener("keydown", onKeyDown);
  return () => window.removeEventListener("keydown", onKeyDown);
}
