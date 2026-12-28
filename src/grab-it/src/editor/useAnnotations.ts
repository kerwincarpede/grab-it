import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { editorInfo, saveAnnotations, type EditorInfo } from "./api";
import { amend, canRedo, canUndo, commit, initHistory, redo, undo, type History } from "./history";
import { emptyAnnotations, type Annotations } from "./model";
import { parseAnnotations, serializeAnnotations } from "./sidecar";

export const AUTOSAVE_DELAY_MS = 400;

export type SaveStatus = "idle" | "saving" | "saved" | "error";

type Action =
  | { type: "load"; doc: Annotations }
  | { type: "commit"; doc: Annotations }
  | { type: "undo" }
  | { type: "redo" };
  | { type: "preview"; doc: Annotations }
  | { type: "settle" }

interface Edits {
  history: History;
  previewing: boolean;
}

function reducer({ history, previewing }: Edits, action: Action): Edits {
  switch (action.type) {
    case "load":
      return { history: initHistory(action.doc), previewing: false };
    case "commit":
      return { history: commit(history, action.doc), previewing: false };
    case "preview":
      return { history: previewing ? amend(history, action.doc) : commit(history, action.doc), previewing: true };
    case "settle":
      return { history, previewing: false };
    case "undo":
      return { history: undo(history), previewing: false };
    case "redo":
      return { history: redo(history), previewing: false };
  }
}

export function useAnnotations() {
  const [{ history }, dispatch] = useReducer(reducer, undefined, () => ({ history: initHistory(emptyAnnotations()), previewing: false }));
  const [info, setInfo] = useState<EditorInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<SaveStatus>("idle");
  const saved = useRef<Annotations | null>(null);
  const pending = useRef<Annotations | null>(null);
  const frozen = useRef(false);

  useEffect(() => {
    let cancelled = false;
    editorInfo()
      .then((next) => {
        if (cancelled) return;
        const doc = parseAnnotations(next.annotations);
        saved.current = doc;
        setInfo(next);
        dispatch({ type: "load", doc });
      })
      .catch((err: unknown) => {
        if (!cancelled) setError(String(err instanceof Error ? err.message : err));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const writing = useRef<Promise<boolean>>(Promise.resolve(true));

  const flush = useCallback((): Promise<boolean> => {
    const doc = pending.current;
    if (!doc) return writing.current;
  const path = info?.path;
  useEffect(() => {
    if (!path) return;
    let live = true;
    const refresh = async () => {
      const next = await editorInfo().catch(() => null);
      if (!live || next?.path !== path) return;
      const { hasNewer, hasOlder } = next;
      setInfo((now) => (now && (now.hasNewer !== hasNewer || now.hasOlder !== hasOlder) ? { ...now, hasNewer, hasOlder } : now));
    };
    const listening = onLibraryChanged(() => void refresh()).catch(() => null);
    return () => {
      live = false;
      listening.then((stop) => stop?.()).catch(() => undefined);
    };
  }, [path]);

    const before = saved.current;
    pending.current = null;
    saved.current = doc;
    setStatus("saving");
    writing.current = writing.current
      .then(() => saveAnnotations(serializeAnnotations(doc)))
      .then(
        () => {
          setStatus((now) => (now === "saving" ? "saved" : now));
          return true;
        },
        () => {
          if (saved.current === doc) saved.current = before;
          pending.current ??= doc;
          setStatus("error");
          return false;
        },
      );
    return writing.current;
  }, []);

  useEffect(() => {
    const doc = history.present;
    if (saved.current === null) return;
    if (doc === saved.current) {
      pending.current = null;
      return;
    }
    pending.current = doc;
    const timer = window.setTimeout(flush, AUTOSAVE_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [history.present, flush]);

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;
    let listening: Promise<() => void>;
    try {
      listening = getCurrentWindow().onCloseRequested(async () => {
        await flush();
      });
    } catch (err) {
      listening = Promise.reject(err);
    }
    listening
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => undefined);
    const onPageHide = () => void flush();
    window.addEventListener("pagehide", onPageHide);
    return () => {
      disposed = true;
      Promise.resolve(unlisten?.()).catch(() => undefined);
      window.removeEventListener("pagehide", onPageHide);
      void flush();
    };
  }, [flush]);

  const edit = useCallback((action: Action) => {
    if (!frozen.current) dispatch(action);
  }, []);
  const commitDoc = useCallback((doc: Annotations) => edit({ type: "commit", doc }), [edit]);
  const adoptDoc = useCallback((doc: Annotations) => edit({ type: "load", doc }), [edit]);
  const undoDoc = useCallback(() => edit({ type: "undo" }), [edit]);
  const redoDoc = useCallback(() => edit({ type: "redo" }), [edit]);
  const freeze = useCallback((): Promise<boolean> => {
    frozen.current = true;
    return flush();
  }, [flush]);
  const thaw = useCallback(() => {
    frozen.current = false;
  }, []);

  return {
    info,
    error,
    status,
    doc: history.present,
    canUndo: canUndo(history),
    canRedo: canRedo(history),
    commit: commitDoc,
    adopt: adoptDoc,
    undo: undoDoc,
    redo: redoDoc,
    freeze,
    thaw,
  };
}
  const previewDoc = useCallback((doc: Annotations) => edit({ type: "preview", doc }), [edit]);
  const settleDoc = useCallback(() => edit({ type: "settle" }), [edit]);
    preview: previewDoc,
    settle: settleDoc,
