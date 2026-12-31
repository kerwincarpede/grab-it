import type { ReactNode } from "react";
import { tip } from "../app/tip";
import { CloseIcon } from "../app/icons";

interface SidePanelProps {
  title: string;
  onEscape: () => void;
  onClose: () => void;
  children: ReactNode;
}

export default function SidePanel({ title, onEscape, onClose, children }: SidePanelProps) {
  return (
    <aside
      className="recording-side"
      aria-label={title}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.defaultPrevented) return;
        event.preventDefault();
        onEscape();
      }}
    >
      <header>
        <h2>{title}</h2>
        <button type="button" className="icon-button" aria-label="Close" title={tip("Close", "Esc")} onClick={onClose}>
          <CloseIcon size={16} />
        </button>
      </header>
      <div className="recording-side-body">{children}</div>
    </aside>
  );
}
