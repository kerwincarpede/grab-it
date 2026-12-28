import type { MouseEvent } from "react";

export function pressWithoutFocus(event: MouseEvent) {
  const active = document.activeElement;
  if (active instanceof HTMLInputElement) active.blur();
  event.preventDefault();
}
