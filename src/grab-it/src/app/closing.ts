import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { flushSync } from "react-dom";
import { answerSave, onSaveRequest } from "./api";

type MayClose = () => Promise<boolean>;

const guards = new Set<MayClose>();

export function settleFocus(): void {
  const focused = document.activeElement;
  if (focused instanceof HTMLElement) flushSync(() => focused.blur());
}

async function saveAll(): Promise<boolean> {
  settleFocus();
  const saved = await Promise.all([...guards].map((mayClose) => mayClose()));
  return saved.every(Boolean);
}

export function answerSaveRequests(): Promise<UnlistenFn> {
  return onSaveRequest((request) => {
    saveAll()
      .catch(() => false)
      .then((saved) => answerSave(request, saved))
      .catch(() => undefined);
  });
}

export function beforeClose(mayClose: MayClose): () => void {
  let stop: (() => void) | null = null;
  let disposed = false;
  let listening: Promise<() => void>;
  guards.add(mayClose);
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
    guards.delete(mayClose);
    Promise.resolve(stop?.()).catch(() => undefined);
  };
}
