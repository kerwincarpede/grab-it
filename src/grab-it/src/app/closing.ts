import { getCurrentWindow } from "@tauri-apps/api/window";
import { flushSync } from "react-dom";

export function settleFocus(): void {
  const focused = document.activeElement;
  if (focused instanceof HTMLElement) flushSync(() => focused.blur());
}

export function beforeClose(mayClose: () => Promise<boolean>): () => void {
  let stop: (() => void) | null = null;
  let disposed = false;
  let listening: Promise<() => void>;
  try {
    listening = getCurrentWindow().onCloseRequested(async (event) => {
      settleFocus();
      if (!(await mayClose())) event.preventDefault();
    });
  } catch (err) {
    listening = Promise.reject(err);
  }
  listening
    .then((unlisten) => {
      if (disposed) unlisten();
      else stop = unlisten;
    })
    .catch(() => undefined);
  return () => {
    disposed = true;
    Promise.resolve(stop?.()).catch(() => undefined);
  };
}
