import { useEffect, useState } from "react";
import { effectiveHotkeys, onEffectiveHotkeys, type BindingLabels } from "./api";

function release(stop: () => unknown): void {
  try {
    void Promise.resolve(stop()).catch(() => {});
  } catch {
  }
}

export function useEffectiveHotkeys(): BindingLabels {
  const [labels, setLabels] = useState<BindingLabels>({});
  useEffect(() => {
    let disposed = false;
    let changed = false;
    let unlisten: (() => void) | undefined;
    async function subscribe() {
      try {
        const stop = await onEffectiveHotkeys((next) => {
          if (!disposed) {
            changed = true;
            setLabels(next);
          }
        });
        if (disposed) {
          release(stop);
          return;
        }
        unlisten = stop;
      } catch {
      }
      const found = await effectiveHotkeys();
      if (!disposed && !changed) setLabels(found ?? {});
    }
    void subscribe().catch(() => {});
    return () => {
      disposed = true;
      if (unlisten) release(unlisten);
    };
  }, []);
  return labels;
}
