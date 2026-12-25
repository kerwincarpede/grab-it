import { useCallback, useEffect, useRef } from "react";
import { getEditorPreferences, setEditorPreferences, type EditorPreferences } from "../settings/api";
import { fromPreferences, PREFERENCES_DELAY_MS, toPreferences, type EditorChoices } from "./preferences";

export function useEditorPreferences(choices: EditorChoices, restore: (choices: EditorChoices) => void) {
  const key = JSON.stringify(toPreferences(choices));
  const saved = useRef<string | null>(null);
  const pending = useRef<string | null>(null);

  const flush = useCallback(() => {
    const next = pending.current;
    if (next === null) return;
    pending.current = null;
    saved.current = next;
    try {
      setEditorPreferences(JSON.parse(next) as EditorPreferences).catch(() => undefined);
    } catch {
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    let loading: Promise<EditorPreferences>;
    try {
      loading = getEditorPreferences();
    } catch (err) {
      loading = Promise.reject(err);
    }
    loading
      .then((stored) => {
        if (cancelled) return;
        const next = fromPreferences(stored);
        saved.current = JSON.stringify(toPreferences(next));
        restore(next);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [restore]);

  useEffect(() => {
    if (saved.current === null || key === saved.current) {
      pending.current = null;
      return;
    }
    pending.current = key;
    const timer = window.setTimeout(flush, PREFERENCES_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [key, flush]);

  useEffect(() => {
    window.addEventListener("pagehide", flush);
    return () => {
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [flush]);
}
