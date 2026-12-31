import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { ChevronDownIcon, ExportIcon } from "../editor/icons";
import { fitsGif, type ExportChoice } from "./exportChoices";
import "./playback.css";

interface ExportButtonProps {
  choices: ExportChoice[];
  durationMs: number;
  exporting: boolean;
  disabled: boolean;
  title: string;
  onExport: (choice: ExportChoice) => void;
}

export default function ExportButton({ choices, durationMs, exporting, disabled, title, onExport }: ExportButtonProps) {
  const [open, setOpen] = useState(false);
  const anchorRef = useRef<HTMLDivElement>(null);
  const togglerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const shown = open && !disabled;

  useEffect(() => {
    if (!shown) return;
    menuRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !anchorRef.current?.contains(event.target)) setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [shown]);

  const onMenuKey = (event: KeyboardEvent) => {
    if (event.key === "Escape" || event.key === "Tab") {
      setOpen(false);
      if (event.key === "Escape") {
        event.stopPropagation();
        togglerRef.current?.focus();
      }
      return;
    }
    const items = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
    const at = items.findIndex((item) => item === document.activeElement);
    const to = { ArrowDown: (at + 1) % items.length, ArrowUp: (at - 1 + items.length) % items.length, Home: 0, End: items.length - 1 }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    event.stopPropagation();
    items[to]?.focus();
  };

  return (
    <div className="export-button" ref={anchorRef}>
      <button type="button" className="primary" disabled={disabled} title={title} onClick={() => onExport(choices[0])}>
        <ExportIcon />
        {exporting ? "Exporting…" : "Export"}
      </button>
      <button
        type="button"
        ref={togglerRef}
        className="primary export-more"
        aria-label="Export size and format"
        title={disabled ? title : "Size and format"}
        aria-haspopup="menu"
        aria-expanded={shown}
        disabled={disabled}
        onClick={() => setOpen(!open)}
      >
        <ChevronDownIcon />
      </button>
      {shown && (
        <div className="export-menu" role="menu" aria-label="Export as" ref={menuRef} onKeyDown={onMenuKey}>
          {choices.map((choice) => {
            const long = choice.format === "gif" && !fitsGif(durationMs);
            return (
              <button
                key={`${choice.format}-${choice.maxSide}`}
                type="button"
                role="menuitem"
                disabled={long}
                onClick={() => {
                  setOpen(false);
                  onExport(choice);
                }}
              >
                <span>{choice.format === "gif" ? "GIF" : "MP4"}</span>
                <span className="export-size">{long ? "Up to 60 seconds" : `${choice.width}×${choice.height}`}</span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
