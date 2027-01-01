import { useEffect, useId, useRef, type ReactNode } from "react";
import { isolateTopDialog, nextFocus, openDialog, topDialog } from "./isolate";

interface DialogProps {
  title: string;
  hideTitle?: boolean;
  className?: string;
  onClose: () => void;
  children: ReactNode;
}

const FOCUSABLE = 'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

function Dialog({ title, hideTitle = false, className = "", onClose, children }: DialogProps) {
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const latestClose = useRef(onClose);
  useEffect(() => {
    latestClose.current = onClose;
  });

  useEffect(() => {
    const dialog = box.current;
    if (!dialog) return;
    const previous = document.activeElement as HTMLElement | null;
    const closed = openDialog(dialog);
    let last: HTMLElement = dialog;
    const onFocus = (event: FocusEvent) => {
      last = event.target as HTMLElement;
    };
    dialog.addEventListener("focusin", onFocus);
    (dialog.querySelector<HTMLElement>("[data-autofocus]") ?? dialog).focus();
    const onKey = (event: KeyboardEvent) => {
      if (topDialog() !== dialog) return;
      if (event.key === "Escape" && !event.defaultPrevented) {
        event.preventDefault();
        event.stopPropagation();
        latestClose.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)];
      const focused = document.activeElement;
      const edge = items[event.shiftKey ? 0 : items.length - 1];
      const kept = dialog.contains(focused) && !focused?.matches(":disabled");
      if (kept && edge && focused !== edge && focused !== dialog) return;
      event.preventDefault();
      const from = kept && focused ? focused : last;
      nextFocus(items, from.isConnected ? from : dialog, event.shiftKey)?.focus();
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      dialog.removeEventListener("focusin", onFocus);
      closed();
      previous?.focus?.();
      if (!document.activeElement || document.activeElement === document.body) topDialog()?.focus();
    };
  }, []);

  useEffect(isolateTopDialog);

  return (
    <div
      className="dialog-backdrop"
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        ref={box}
        className={`dialog ${className}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
      >
        <h2 id={titleId} className={hideTitle ? "visually-hidden" : "dialog-title"}>
          {title}
        </h2>
        {children}
      </div>
    </div>
  );
}

export default Dialog;
