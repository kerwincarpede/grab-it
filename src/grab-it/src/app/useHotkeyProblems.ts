import { useEffect, useState } from "react";
import { hotkeyProblems, type BindingLabels } from "./api";

export function useHotkeyProblems(labels: BindingLabels, recheck = ""): string[] {
  const [problems, setProblems] = useState<string[]>([]);
  useEffect(() => {
    let cancelled = false;
    hotkeyProblems()
      .then((found) => {
        if (!cancelled && Array.isArray(found)) setProblems(found);
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
    };
  }, [labels, recheck]);
  return problems;
}
