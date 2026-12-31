import { useCallback, useRef, useState } from "react";
import { useOutsideClick } from "../library/useOutsideClick";
import { AddTrackIcon } from "./icons";
import type { TrackKind } from "./tracks";

const KINDS: { kind: TrackKind; label: string }[] = [
  { kind: "video", label: "Add video track" },
  { kind: "audio", label: "Add audio track" },
];

export default function TrackMenu({ disabled, onAdd }: { disabled: boolean; onAdd: (kind: TrackKind) => void }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  useOutsideClick(root, open, close);
  return (
    <div
      className="track-menu"
      ref={root}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || !open) return;
        event.preventDefault();
        close();
        button.current?.focus();
      }}
    >
      <button ref={button} type="button" className="text-button" aria-haspopup="menu" aria-expanded={open} disabled={disabled} title="Add a track" onClick={() => setOpen(!open)}>
        <AddTrackIcon />
        <span className="bar-label">Track</span>
      </button>
      {open && (
        <div className="track-menu-items" role="menu" aria-label="Add a track">
          {KINDS.map(({ kind, label }) => (
            <button
              key={kind}
              type="button"
              role="menuitem"
              className="text-button"
              onClick={() => {
                onAdd(kind);
                close();
              }}
            >
              {label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
