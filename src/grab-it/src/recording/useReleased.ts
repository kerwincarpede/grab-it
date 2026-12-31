import { useCallback, useEffect, useRef } from "react";

const SLIDERS = "input[type='range'], [role='slider']";

export function useReleased(): () => Promise<void> {
  const pointers = useRef(new Set<number>());
  const keys = useRef(new Set<string>());
  const waiting = useRef<(() => void)[]>([]);
  useEffect(() => {
    const settle = () => {
      if (pointers.current.size > 0 || keys.current.size > 0) return;
      for (const go of waiting.current.splice(0)) go();
    };
    const press = (event: PointerEvent) => void pointers.current.add(event.pointerId);
    const release = (event: PointerEvent) => {
      pointers.current.delete(event.pointerId);
      settle();
    };
    const move = (event: PointerEvent) => {
      if (event.buttons === 0 && pointers.current.has(event.pointerId)) release(event);
    };
    const keyDown = (event: KeyboardEvent) => {
      if (event.target instanceof Element && event.target.matches(SLIDERS) && !event.metaKey) keys.current.add(event.code);
    };
    const keyUp = (event: KeyboardEvent) => {
      keys.current.delete(event.code);
      settle();
    };
    const leave = () => {
      keys.current.clear();
      settle();
    };
    window.addEventListener("pointerdown", press, true);
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", release);
    window.addEventListener("pointermove", move);
    window.addEventListener("keydown", keyDown, true);
    window.addEventListener("keyup", keyUp);
    window.addEventListener("focusout", leave);
    window.addEventListener("blur", leave);
    return () => {
      window.removeEventListener("pointerdown", press, true);
      window.removeEventListener("pointerup", release);
      window.removeEventListener("pointercancel", release);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("keydown", keyDown, true);
      window.removeEventListener("keyup", keyUp);
      window.removeEventListener("focusout", leave);
      window.removeEventListener("blur", leave);
    };
  }, []);
  return useCallback(() => (pointers.current.size > 0 || keys.current.size > 0 ? new Promise<void>((resolve) => waiting.current.push(resolve)) : Promise.resolve()), []);
}
