import { useCallback, useEffect, useRef } from "react";
import { getEditorPreferences, setEditorPreferences, type EditorPreferences } from "../settings/api";
import { fromPreferences, PREFERENCES_DELAY_MS, toPreferences, type EditorChoices } from "./preferences";

export function useEditorPreferences(choices: EditorChoices, restore: (choices: EditorChoices) => void) {
  const key = JSON.stringify(toPreferences(choices));
  const saved = useRef<string | null>(null);
  const stored = useRef<string | null>(null);
  const pending = useRef<string | null>(null);

  const flush = useCallback(() => {
    const next = pending.current;
    const before = stored.current;
    if (next === null || before === null) return;
    pending.current = null;
    saved.current = next;
    try {
      setEditorPreferences(JSON.parse(before) as EditorPreferences, JSON.parse(next) as EditorPreferences)
        .then(() => {
          stored.current = next;
        })
        .catch(() => undefined);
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
      .then((loaded) => {
        if (cancelled) return;
        const next = fromPreferences(loaded);
        saved.current = JSON.stringify(toPreferences(next));
        stored.current = saved.current;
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
