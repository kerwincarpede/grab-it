import { useEffect, useRef, useState, type FocusEvent, type KeyboardEvent } from "react";
import PrintScreenNotice from "../app/PrintScreenNotice";
import { acceleratorFromEvent, isMacPlatform } from "./accelerator";
import { pauseHotkeys, resumeHotkeys, type Hotkeys, type HotkeysUpdate } from "./api";

const FIELDS: { key: keyof Hotkeys; label: string }[] = [
  { key: "allInOne", label: "Capture & record…" },
  { key: "region", label: "Region" },
  { key: "window", label: "Window" },
  { key: "screen", label: "Screen" },
  { key: "text", label: "Capture text" },
  { key: "colour", label: "Pick a colour" },
  { key: "library", label: "Open library" },
  { key: "steps", label: "Step capture" },
  { key: "scroll", label: "Scrolling capture" },
];

interface HotkeysSectionProps {
  saved: Hotkeys;
  disabled: boolean;
  onSave: (hotkeys: Hotkeys) => Promise<HotkeysUpdate | null>;
}

function HotkeysSection({ saved, disabled, onSave }: HotkeysSectionProps) {
  const [draft, setDraft] = useState<Hotkeys | null>(null);
  const [busy, setBusy] = useState(false);
  const [saves, setSaves] = useState(0);
  const current = draft ?? saved;
  const changed = FIELDS.some(({ key }) => current[key] !== saved[key]);
  const paused = useRef(false);
  const printScreenDown = useRef<keyof Hotkeys | null>(null);

  useEffect(
    () => () => {
      if (paused.current) {
        paused.current = false;
        void resumeHotkeys().catch(() => undefined);
      }
    },
    [],
  );

  function pause() {
    if (paused.current) return;
    paused.current = true;
    void pauseHotkeys().catch(() => undefined);
  }

  function resume(event: FocusEvent<HTMLInputElement>) {
    const next = event.relatedTarget;
    if (next instanceof HTMLElement && next.dataset.hotkeyField !== undefined) return;
    if (!paused.current) return;
    paused.current = false;
    void resumeHotkeys().catch(() => undefined);
  }

  function clearPrintScreenDown() {
    printScreenDown.current = null;
  }

  function apply(field: keyof Hotkeys, event: KeyboardEvent<HTMLInputElement>) {
    event.preventDefault();
    const accelerator = acceleratorFromEvent(event, isMacPlatform());
    if (accelerator) setDraft({ ...current, [field]: accelerator });
  }

  function record(field: keyof Hotkeys) {
    return (event: KeyboardEvent<HTMLInputElement>) => {
      const plainTab =
        event.key === "Tab" && !event.ctrlKey && !event.altKey && !event.metaKey;
      if (plainTab) return;
      if (event.code === "PrintScreen") printScreenDown.current = field;
      apply(field, event);
    };
  }

  function recordPrintScreen(field: keyof Hotkeys) {
    return (event: KeyboardEvent<HTMLInputElement>) => {
      if (event.code !== "PrintScreen") return;
      const sawKeyDown = printScreenDown.current === field;
      printScreenDown.current = null;
      if (sawKeyDown) {
        event.preventDefault();
        return;
      }
      apply(field, event);
    };
  }

  async function save() {
    setBusy(true);
    try {
      const update = await onSave(current);
      if (update) {
        setDraft(null);
        setSaves((count) => count + 1);
      }
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="hotkeys" aria-labelledby="hotkeys-heading">
      <h2 className="group-heading" id="hotkeys-heading">
        Capture hotkeys
      </h2>
      <PrintScreenNotice recheck={saves} hotkeysPlace="below" />
      <div className="group">
        {FIELDS.map(({ key, label }) => (
          <div className="row hotkey-row" key={key}>
            <label className="row-title" htmlFor={`hotkey-${key}`}>
              {label}
            </label>
            <input
              id={`hotkey-${key}`}
              type="text"
              readOnly
              value={current[key]}
              placeholder="None"
              data-hotkey-field=""
              onKeyDown={record(key)}
              onKeyUp={recordPrintScreen(key)}
              onFocus={pause}
              onBlur={(event) => {
                clearPrintScreenDown();
                resume(event);
              }}
              disabled={disabled}
              aria-describedby="hotkeys-hint"
            />
          </div>
        ))}
        <div className="row">
          <span className="row-hint" id="hotkeys-hint">
            Click a field and press the new keys.
          </span>
          <span className="row-control">
            <button type="button" className="pill" onClick={() => setDraft(null)} disabled={busy || !changed}>
              Revert
            </button>
            <button type="button" className="pill is-primary" onClick={save} disabled={disabled || busy || !changed}>
              Save hotkeys
            </button>
          </span>
        </div>
      </div>
    </section>
  );
}

export default HotkeysSection;
