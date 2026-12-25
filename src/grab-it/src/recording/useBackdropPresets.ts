import { useCallback, useEffect, useRef, useState } from "react";
import { getEditorPreferences, setBackdropPresets } from "../settings/api";
import { parseBackdropPresets, type SavedBackdrop } from "../editor/preferences";
import { parseBackdrop } from "../editor/sidecar";
import type { Backdrop } from "../editor/model";

export function useBackdropPresets(onError: (message: string) => void) {
  const [presets, setPresets] = useState<SavedBackdrop[] | null>(null);
  const [lastBackdrop, setLastBackdrop] = useState<Backdrop | null>(null);
  const presetsRef = useRef<SavedBackdrop[] | null>(null);
  const queue = useRef<Promise<void>>(Promise.resolve());

  const show = useCallback((next: SavedBackdrop[]) => {
    presetsRef.current = next;
    setPresets(next);
  }, []);

  useEffect(() => {
    let cancelled = false;
    let loading: ReturnType<typeof getEditorPreferences>;
    try {
      loading = getEditorPreferences();
    } catch (err) {
      loading = Promise.reject(err);
    }
    loading
      .then((prefs) => {
        if (cancelled) return;
        show(parseBackdropPresets(prefs.backdropPresets));
        setLastBackdrop(parseBackdrop(prefs.backdrop));
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [show]);

  const stored = async () => parseBackdropPresets((await getEditorPreferences()).backdropPresets);

  const enqueue = (step: () => Promise<void>) => {
    queue.current = queue.current.then(step).catch((err: unknown) => onError(`Could not save presets: ${String(err instanceof Error ? err.message : err)}`));
  };

  const refresh = () => {
    if (!presetsRef.current) return;
    enqueue(async () => show(await stored()));
  };

  const change = (update: (presets: SavedBackdrop[]) => SavedBackdrop[]) => {
    if (!presetsRef.current) return;
    show(update(presetsRef.current));
    enqueue(async () => {
      const next = update(await stored());
      show(await setBackdropPresets(next).then(parseBackdropPresets));
    });
  };

  return { presets, presetsRef, lastBackdrop, refresh, change };
}
