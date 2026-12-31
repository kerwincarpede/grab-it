import { useRef, useState } from "react";
import { isComposing } from "../app/composing";
import { MAX_BACKDROP_PRESETS } from "../settings/api";
import {
  BACKDROP_ASPECTS,
  BACKDROP_FILLS,
  BACKDROP_MAX_PADDING,
  BACKDROP_MAX_RADIUS,
  BACKDROP_MESHES,
  BACKDROP_PRESETS,
  BACKDROP_SOLIDS,
  DEFAULT_BACKDROP,
  DEFAULT_GRADIENT,
  DEFAULT_SHADOW_SIZE,
  DEFAULT_SHADOW_STRENGTH,
  sameBackdrop,
  type Backdrop,
} from "./model";
import { usePanelPlace } from "./panelPlace";
import type { SavedBackdrop } from "./preferences";
import { useStable } from "./useStable";

interface BackdropPanelProps {
  backdrop: Backdrop | null;
  start?: Backdrop | null;
  still?: boolean;
  docked?: boolean;
  onPreview: (backdrop: Backdrop) => void;
  onCommit: (backdrop: Backdrop | null) => void;
  onPickImage: () => Promise<string | null>;
  presets: SavedBackdrop[] | null;
  onSavePreset: () => void;
  onPresetsChange: (update: (presets: SavedBackdrop[]) => SavedBackdrop[]) => void;
}

const isHex = (fill: string) => /^#[0-9a-f]{6}$/i.test(fill);

function meshCss(mesh: (typeof BACKDROP_MESHES)[number]): string {
  const blobs = mesh.blobs.map(
    (blob) => `radial-gradient(circle at ${blob.x * 100}% ${blob.y * 100}%, ${blob.color}, ${blob.color}00 ${blob.radius * 100}%)`,
  );
  return [...blobs, mesh.base].join(", ");
}

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

function presetLook(backdrop: Backdrop): { background: string; className: string } {
  const gradient = BACKDROP_PRESETS.find((preset) => preset.id === backdrop.fill);
  if (gradient) return { background: `linear-gradient(135deg, ${gradient.colors.join(", ")})`, className: "" };
  const mesh = BACKDROP_MESHES.find((entry) => entry.id === backdrop.fill);
  if (mesh) return { background: meshCss(mesh), className: "" };
  switch (backdrop.fill) {
    case BACKDROP_FILLS.custom: {
      const custom = backdrop.gradient ?? DEFAULT_GRADIENT;
      return { background: `linear-gradient(${custom.angle}deg, ${custom.from}, ${custom.to})`, className: "" };
    }
    case BACKDROP_FILLS.transparent:
      return { background: "", className: "transparent" };
    case BACKDROP_FILLS.blur:
      return { background: "", className: "blurred" };
    case BACKDROP_FILLS.image:
      return { background: "", className: "image" };
    default:
      return { background: backdrop.fill, className: "" };
  }
}

function PresetName({ preset, onRename }: { preset: SavedBackdrop; onRename: (name: string) => void }) {
  const [text, setText] = useState(preset.name);
  return (
    <input
      type="text"
      aria-label="Preset name"
      value={text}
      maxLength={60}
      spellCheck={false}
      onChange={(event) => {
        setText(event.target.value);
        const name = event.target.value.trim();
        if (name) onRename(name);
      }}
      onBlur={() => setText(preset.name)}
      onKeyDown={(event) => {
        if (isComposing(event.nativeEvent)) return;
        if (event.key === "Enter") event.currentTarget.blur();
      }}
    />
  );
}

function withBalance(backdrop: Backdrop, balance: boolean): Backdrop {
  const next = { ...backdrop };
  if (balance) next.balance = true;
  else delete next.balance;
  return next;
}

export default function BackdropPanel({
  backdrop,
  start,
  still = true,
  docked = false,
  onPreview,
  onCommit,
  onPickImage,
  presets,
  onSavePreset,
  onPresetsChange,
}: BackdropPanelProps) {
  const root = useRef<HTMLDivElement>(null);
  usePanelPlace(root, !docked);
  const current = backdrop ?? start ?? DEFAULT_BACKDROP;
  const settle = () => backdrop && onCommit(backdrop);
  const gradient = current.gradient ?? DEFAULT_GRADIENT;
  const shadowSize = current.shadowSize ?? DEFAULT_SHADOW_SIZE;
  const shadowStrength = current.shadowStrength ?? DEFAULT_SHADOW_STRENGTH;

  const slider = (
    label: string,
    value: number,
    max: number,
    unit: string,
    change: (value: number) => Backdrop,
    disabled = !backdrop,
  ) => (
    <label className="backdrop-row">
      <span>{label}</span>
      <input
        type="range"
        aria-label={label}
        min={0}
        max={max}
        value={value}
        disabled={disabled}
        onChange={(event) => onPreview(change(Number(event.target.value)))}
        onPointerUp={settle}
        onKeyUp={settle}
        onBlur={settle}
      />
      <output>
        {value}
        {unit}
      </output>
    </label>
  );

  const swatch = (fill: string, label: string, background: string, extra: Partial<Backdrop> = {}, className = "") => (
    <button
      key={fill}
      type="button"
      className={`backdrop-swatch ${className}`.trim()}
      style={{ background }}
      aria-label={label}
      title={label}
      aria-pressed={backdrop?.fill === fill}
      onClick={() => onCommit({ ...current, ...extra, fill })}
    />
  );

  const active = backdrop ? [...(presets ?? [])].reverse().find((preset) => sameBackdrop(preset.backdrop, backdrop)) : undefined;
  const rename = (id: string, name: string) =>
    onPresetsChange((list) => list.map((preset) => (preset.id === id ? { ...preset, name } : preset)));
  const remove = (id: string) => onPresetsChange((list) => list.filter((preset) => preset.id !== id));

  const placeImage = useStable((path: string) => onCommit({ ...current, fill: BACKDROP_FILLS.image, image: path }));
  const pickImage = async () => {
    const path = await onPickImage().catch(() => null);
    if (path) placeImage(path);
  };

  return (
    <div ref={root} className="backdrop-panel" role="dialog" aria-label="Backdrop">
      {presets && (
        <>
          <div className="backdrop-section">Saved</div>
          <div className="backdrop-swatches" role="group" aria-label="Saved">
            {presets.map((preset) => {
              const look = presetLook(preset.backdrop);
              return (
                <button
                  key={preset.id}
                  type="button"
                  className={`backdrop-swatch ${look.className}`.trim()}
                  style={{ background: look.background || undefined }}
                  aria-label={preset.name}
                  title={preset.name}
                  aria-pressed={preset.id === active?.id}
                  onClick={() => onCommit(preset.backdrop)}
                />
              );
            })}
            {presets.length < MAX_BACKDROP_PRESETS && (
              <button
                type="button"
                className="backdrop-swatch add"
                aria-label="Save as preset"
                title={backdrop ? "Save this backdrop as a preset" : "Pick a backdrop to save it"}
                disabled={!backdrop}
                onClick={onSavePreset}
              >
                +
              </button>
            )}
          </div>
          {active && (
            <div className="backdrop-preset">
              <PresetName key={active.id} preset={active} onRename={(name) => rename(active.id, name)} />
              <button type="button" aria-label="Delete preset" title="Delete this preset" onClick={() => remove(active.id)}>
                Delete
              </button>
            </div>
          )}
        </>
      )}
      <div className="backdrop-section">Gradients</div>
      <div className="backdrop-swatches" role="group" aria-label="Gradients">
        <button
          type="button"
          className="backdrop-swatch none"
          aria-label="No backdrop"
          title="No backdrop"
          aria-pressed={!backdrop}
          onClick={() => onCommit(null)}
        />
        {BACKDROP_PRESETS.map((preset) => swatch(preset.id, `${preset.label} gradient`, `linear-gradient(135deg, ${preset.colors.join(", ")})`))}
        {swatch(
          BACKDROP_FILLS.custom,
          "Custom gradient",
          `linear-gradient(${gradient.angle}deg, ${gradient.from}, ${gradient.to})`,
          { gradient },
          "custom-gradient",
        )}
      </div>
      {backdrop?.fill === BACKDROP_FILLS.custom && (
        <div className="backdrop-gradient">
          <input
            type="color"
            className="backdrop-swatch"
            aria-label="Gradient start colour"
            title="Start colour"
            value={gradient.from}
            onChange={(event) => onPreview({ ...current, gradient: { ...gradient, from: event.target.value } })}
            onClick={settle}
            onBlur={settle}
          />
          <input
            type="color"
            className="backdrop-swatch"
            aria-label="Gradient end colour"
            title="End colour"
            value={gradient.to}
            onChange={(event) => onPreview({ ...current, gradient: { ...gradient, to: event.target.value } })}
            onClick={settle}
            onBlur={settle}
          />
          {slider("Angle", gradient.angle, 359, "°", (angle) => ({ ...current, gradient: { ...gradient, angle } }))}
        </div>
      )}
      <div className="backdrop-section">Mesh</div>
      <div className="backdrop-swatches" role="group" aria-label="Mesh">
        {BACKDROP_MESHES.map((mesh) => swatch(mesh.id, `${mesh.label} mesh`, meshCss(mesh)))}
      </div>
      <div className="backdrop-section">Solids</div>
      <div className="backdrop-swatches" role="group" aria-label="Solids">
        {BACKDROP_SOLIDS.map((solid) => swatch(solid.fill, solid.label, solid.fill))}
        <input
          type="color"
          className="backdrop-swatch"
          aria-label="Custom backdrop colour"
          title="Custom colour"
          value={isHex(current.fill) ? current.fill : "#4c8dff"}
          onChange={(event) => onPreview({ ...current, fill: event.target.value })}
          onClick={settle}
          onBlur={settle}
        />
        {swatch(BACKDROP_FILLS.transparent, "Transparent", "", {}, "transparent")}
        {swatch(BACKDROP_FILLS.blur, "Blurred capture", "", {}, "blurred")}
        <button
          type="button"
          className="backdrop-swatch image"
          aria-label="Image"
          title={current.image ? `Image: ${fileName(current.image)} (click to choose another)` : "Choose an image…"}
          aria-pressed={backdrop?.fill === BACKDROP_FILLS.image}
          onClick={() => void pickImage()}
        />
      </div>
      {slider("Padding", current.padding, BACKDROP_MAX_PADDING, "px", (padding) => ({ ...current, padding }))}
      {still && (
        <label className="backdrop-row check" title="Pads unevenly so a capture with empty margins looks centred">
          <input
            type="checkbox"
            checked={backdrop?.balance ?? false}
            disabled={!backdrop}
            onChange={(event) => onCommit(withBalance(current, event.target.checked))}
          />
          <span>Balance</span>
        </label>
      )}
      <div className="backdrop-row">
        <span>Aspect ratio</span>
        <div className="backdrop-aspects" role="group" aria-label="Aspect ratio">
          {BACKDROP_ASPECTS.map((entry) => (
            <button
              key={entry.aspect}
              type="button"
              disabled={!backdrop}
              aria-pressed={(current.aspect ?? "auto") === entry.aspect}
              onClick={() => onCommit({ ...current, aspect: entry.aspect })}
            >
              {entry.label}
            </button>
          ))}
        </div>
      </div>
      {slider("Corner radius", current.radius, BACKDROP_MAX_RADIUS, current.radiusUnit === "pt" ? "pt" : "px", (radius) => ({
        ...current,
        radius,
        radiusUnit: "pt",
      }))}
      <label className="backdrop-row check">
        <input
          type="checkbox"
          checked={backdrop?.shadow ?? false}
          disabled={!backdrop}
          onChange={(event) => onCommit({ ...current, shadow: event.target.checked })}
        />
        <span>Shadow</span>
      </label>
      {slider("Shadow size", shadowSize, 100, "%", (size) => ({ ...current, shadowSize: size }), !backdrop?.shadow)}
      {slider("Shadow strength", shadowStrength, 100, "%", (strength) => ({ ...current, shadowStrength: strength }), !backdrop?.shadow)}
    </div>
  );
}
