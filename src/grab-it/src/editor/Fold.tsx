import { useEffect, useRef, useState, type ReactNode } from "react";
import { ChevronDownIcon } from "./icons";
import { usePanelPlace } from "./panelPlace";

interface FoldProps {
  folded: boolean;
  label: string;
  shown: ReactNode;
  children: ReactNode;
}

export function FoldValue({ text }: { text?: string }) {
  return (
    <>
      {text}
      <ChevronDownIcon />
    </>
  );
}

export function FoldPanel({ label, className = "", children }: { label: string; className?: string; children: ReactNode }) {
  const panel = useRef<HTMLDivElement>(null);
  usePanelPlace(panel);
  return (
    <div ref={panel} className={`fold-panel ${className}`.trim()} role="dialog" aria-label={label}>
      {children}
    </div>
  );
}

export default function Fold({ folded, label, shown, children }: FoldProps) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLDivElement>(null);
  const showing = folded && open;

  useEffect(() => {
    if (!showing) return;
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !anchor.current?.contains(event.target)) setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [showing]);

  if (!folded) return <>{children}</>;
  return (
    <div className="bar-group fold-anchor" ref={anchor}>
      <button
        type="button"
        className="fold-button"
        aria-label={label}
        title={label}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {shown}
      </button>
      {open && <FoldPanel label={label}>{children}</FoldPanel>}
    </div>
  );
}
