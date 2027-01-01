import { useCallback, useEffect, useReducer, useRef, useState, type RefObject } from "react";
import { beforeClose } from "../app/closing";
import { onLibraryChanged } from "../library/api";
import { editorInfo, saveAnnotations, type EditorInfo } from "./api";
import { amend, canRedo, canUndo, commit, initHistory, redo, undo, type History } from "./history";
import { emptyAnnotations, type Annotations, type Shape } from "./model";
import { parseAnnotations, serializeAnnotations } from "./sidecar";
import { withBadgeNumbers } from "./tools";

export const AUTOSAVE_DELAY_MS = 400;
export const SAVE_RETRY_MS = 5000;

export type SaveStatus = "idle" | "saving" | "saved" | "error";

type Action =
  | { type: "load"; doc: Annotations }
  | { type: "commit"; doc: Annotations }
  | { type: "preview"; doc: Annotations }
  | { type: "settle" }
  | { type: "number"; saved: Shape[] }
  | { type: "undo" }
  | { type: "redo" };

function savedShapes(annotations: unknown): Shape[] {
  try {
    return parseAnnotations(annotations).shapes;
  } catch {
    return [];
  }
}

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
    case "number": {
      const number = (doc: Annotations) => withBadgeNumbers(doc, action.saved);
      return { history: { past: history.past.map(number), present: number(history.present), future: history.future.map(number) }, previewing };
    }
    case "undo":
      return { history: undo(history), previewing: false };
    case "redo":
      return { history: redo(history), previewing: false };
  }
}

export function useAnnotations(finishEdits: RefObject<() => void>) {
  const [{ history }, dispatch] = useReducer(reducer, undefined, () => ({ history: initHistory(emptyAnnotations()), previewing: false }));
  const [info, setInfo] = useState<EditorInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<SaveStatus>("idle");
  const [failures, setFailures] = useState(0);
  const [closeHeld, setCloseHeld] = useState(false);
  const warned = useRef(false);
  const saved = useRef<Annotations | null>(null);
  const onDisk = useRef<Annotations | null>(null);
  const pending = useRef<Annotations | null>(null);
  const frozen = useRef(false);
  const untouched = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    editorInfo()
      .then((next) => {
        if (cancelled) return;
        const doc = parseAnnotations(next.annotations);
        saved.current = doc;
        onDisk.current = doc;
        untouched.current = next.annotations === null || next.annotations === undefined ? JSON.stringify(serializeAnnotations(doc)) : null;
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

  const path = info?.path;
  useEffect(() => {
    if (!path) return;
    let live = true;
    const refresh = async () => {
      const next = await editorInfo().catch(() => null);
      if (!live || next?.path !== path) return;
      const { hasNewer, hasOlder } = next;
      if (!frozen.current) dispatch({ type: "number", saved: savedShapes(next.annotations) });
      setInfo((now) => (now && (now.hasNewer !== hasNewer || now.hasOlder !== hasOlder) ? { ...now, hasNewer, hasOlder } : now));
    };
    const listening = onLibraryChanged(() => void refresh()).catch(() => null);
    return () => {
      live = false;
      listening.then((stop) => stop?.()).catch(() => undefined);
    };
  }, [path]);

  const writing = useRef<Promise<boolean>>(Promise.resolve(true));

  const flush = useCallback((): Promise<boolean> => {
    const doc = pending.current;
    if (!doc) {
      return writing.current.then((written) => {
        const kept = written || pending.current === null;
        if (kept) {
          warned.current = false;
          setCloseHeld(false);
          setStatus((now) => (now === "error" ? "saved" : now));
        }
        return kept;
      });
    }
    pending.current = null;
    saved.current = doc;
    setStatus("saving");
    writing.current = writing.current
      .then(() => {
        const written = serializeAnnotations(doc);
        return saveAnnotations(untouched.current !== null && JSON.stringify(written) === untouched.current ? null : written);
      })
      .then(
        () => {
          onDisk.current = doc;
          warned.current = false;
          setCloseHeld(false);
          setStatus((now) => (now === "saving" ? "saved" : now));
          return true;
        },
        () => {
          if (saved.current !== doc) return false;
          saved.current = onDisk.current;
          pending.current ??= doc;
          setStatus("error");
          setFailures((count) => count + 1);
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
    if (status !== "error") return;
    const timer = window.setTimeout(flush, SAVE_RETRY_MS);
    return () => window.clearTimeout(timer);
  }, [status, failures, flush]);

  useEffect(() => {
    const stop = beforeClose(async () => {
      finishEdits.current();
      if ((await flush()) || warned.current) return true;
      warned.current = true;
      setCloseHeld(true);
      return false;
    });
    const onPageHide = () => {
      finishEdits.current();
      void flush();
    };
    window.addEventListener("pagehide", onPageHide);
    return () => {
      stop();
      window.removeEventListener("pagehide", onPageHide);
      void flush();
    };
  }, [flush, finishEdits]);

  const edit = useCallback((action: Action) => {
    if (!frozen.current) dispatch(action);
  }, []);
  const commitDoc = useCallback((doc: Annotations) => edit({ type: "commit", doc }), [edit]);
  const previewDoc = useCallback((doc: Annotations) => edit({ type: "preview", doc }), [edit]);
  const settleDoc = useCallback(() => edit({ type: "settle" }), [edit]);
  const adoptDoc = useCallback(
    (doc: Annotations) => {
      untouched.current = null;
      edit({ type: "load", doc });
    },
    [edit],
  );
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
    closeHeld,
    doc: history.present,
    canUndo: canUndo(history),
    canRedo: canRedo(history),
    commit: commitDoc,
    preview: previewDoc,
    settle: settleDoc,
    adopt: adoptDoc,
    undo: undoDoc,
    redo: redoDoc,
    freeze,
    thaw,
  };
}
