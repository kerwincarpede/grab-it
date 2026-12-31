import { useEffect, useRef, useState } from "react";
import { isMacPlatform } from "../settings/accelerator";
import { FoldPanel } from "./Fold";
import { nearestPreset, type WidthKind } from "./model";
import { StampPreview } from "./StampPicker";

interface WidthControlProps {
  kind: WidthKind;
  value: number;
  color: string;
  onChange: (width: number) => void;
}

const PREVIEW_MAX = 48;

export default function WidthControl({ kind, value, color, onChange }: WidthControlProps) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLDivElement>(null);
  const index = nearestPreset(kind.presets, value);

  useEffect(() => {
    if (!open) return;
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
  }, [open]);

  const shown = Math.min(value, PREVIEW_MAX);
  const diameter = Math.min(value * 2, PREVIEW_MAX);
  return (
    <div className="bar-group width-anchor" ref={anchor}>
      <button
        type="button"
        className="text-button width-button"
        aria-label={kind.label}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={`${kind.label}: ${value}px ([ and ], or ${isMacPlatform() ? "⌥" : "Alt"} + scroll)`}
        onClick={() => setOpen(!open)}
      >
        <span className="width-line" style={{ height: Math.max(1, Math.min(value, 8)) }} />
        <span className="width-value">{value}px</span>
      </button>
      {open && (
        <FoldPanel className="width-panel" label={kind.label}>
          <div className="width-preview" data-testid="width-preview" data-width={value}>
            {kind.preview === "stroke" && <span className="width-preview-line" style={{ height: shown, background: color }} />}
            {kind.preview === "text" && (
              <span className="width-preview-text" style={{ fontSize: shown, color }}>
                Aa
              </span>
            )}
            {kind.preview === "strength" && (
              <span className="width-preview-strength" style={{ backgroundSize: `${shown * 2}px ${shown * 2}px` }} />
            )}
            {kind.preview === "stamp" && (
              <span className="width-preview-stamp">
                <StampPreview id="check" color={color} size={shown} />
              </span>
            )}
            {kind.preview === "step" && (
              <span className="width-preview-step" style={{ width: diameter, height: diameter, background: color, fontSize: diameter * 0.55 }}>
                1
              </span>
            )}
          </div>
          <label className="backdrop-row">
            <span>{kind.label}</span>
            <input
              type="range"
              aria-label={kind.label}
              aria-valuetext={`${kind.presets[index]}px`}
              min={0}
              max={kind.presets.length - 1}
              step={1}
              value={index}
              onChange={(event) => onChange(kind.presets[Number(event.target.value)])}
            />
            <output>{value}px</output>
          </label>
          {kind.preview === "strength" && <p className="resize-note">New blurs get stronger when the text under them needs it.</p>}
        </FoldPanel>
      )}
    </div>
  );
}
