import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands, type ScrollBarState_Serialize as ScrollBarState } from "../app/bindings";

export type { ScrollBarState };

export const SCROLL_BAR_STATE_EVENT = "scroll-bar-state";

export async function scrollBarState(): Promise<ScrollBarState | null> {
  return (await commands.scrollBarState()) ?? null;
}

export function onScrollBarState(handler: (state: ScrollBarState) => void): Promise<UnlistenFn> {
  return listen<ScrollBarState>(SCROLL_BAR_STATE_EVENT, (event) => handler(event.payload));
}

export function finishScroll(sessionId: number): Promise<void> {
  return commands.scrollDone(sessionId);
}

export function cancelScroll(sessionId: number): Promise<void> {
  return commands.scrollCancel(sessionId);
}

export function stitchedLength(length: number): string {
  return `${length.toLocaleString("en-GB")} px`;
}
