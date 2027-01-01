import { useEffect, useRef, useState, type FocusEvent, type KeyboardEvent } from "react";
import PrintScreenNotice from "../app/PrintScreenNotice";
import { acceleratorFromEvent, currentPlatform, isMacPlatform, isModifier, worksEverywhere } from "./accelerator";
import { hotkeyProblems, pauseHotkeys, resumeHotkeys, type Hotkeys, type HotkeysUpdate } from "./api";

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
  { key: "record", label: "Record" },
  { key: "recordPause", label: "Pause or resume recording" },
  { key: "recordStop", label: "Stop recording" },
];

const MAY_BE_EMPTY: ReadonlySet<keyof Hotkeys> = new Set(["scroll", "record", "recordPause", "recordStop"]);

interface HotkeysSectionProps {
  saved: Hotkeys;
  disabled: boolean;
  onSave: (hotkeys: Hotkeys) => Promise<HotkeysUpdate | null>;
}

function HotkeysSection({ saved, disabled, onSave }: HotkeysSectionProps) {
  const [draft, setDraft] = useState<Hotkeys | null>(null);
  const [busy, setBusy] = useState(false);
  const [saves, setSaves] = useState(0);
  const [resumes, setResumes] = useState(0);
  const [refused, setRefused] = useState<{ field: keyof Hotkeys; keys: string | null } | null>(null);
  const [problems, setProblems] = useState<string[]>([]);
  const current = draft ?? saved;
  const changed = FIELDS.some(({ key }) => current[key] !== saved[key]);
  const paused = useRef(false);
  const printScreenDown = useRef<keyof Hotkeys | null>(null);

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
  }, [saves, resumes]);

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
    void resumeHotkeys()
      .then(() => setResumes((count) => count + 1))
      .catch(() => undefined);
  }

  function clearPrintScreenDown() {
    printScreenDown.current = null;
  }

  function apply(field: keyof Hotkeys, event: KeyboardEvent<HTMLInputElement>) {
    event.preventDefault();
    const accelerator = acceleratorFromEvent(event, currentPlatform());
    if (!accelerator) return isModifier(event) ? undefined : setRefused({ field, keys: null });
    const erases = accelerator === "Backspace" || accelerator === "Delete";
    if (erases && MAY_BE_EMPTY.has(field)) return change(field, "");
    if (!worksEverywhere(accelerator)) return setRefused({ field, keys: accelerator });
    change(field, accelerator);
  }

  function change(field: keyof Hotkeys, accelerator: string) {
    setRefused(null);
    setDraft({ ...current, [field]: accelerator });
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
        setRefused(null);
        setSaves((count) => count + 1);
      }
    } finally {
      setBusy(false);
    }
  }

  const modifiers = isMacPlatform() ? "⌘, ⌥ or ⌃" : "Ctrl, Alt or Super";

  return (
    <section className="hotkeys" aria-labelledby="hotkeys-heading">
      <h2 className="group-heading" id="hotkeys-heading">
        Capture hotkeys
      </h2>
      <PrintScreenNotice recheck={saves} hotkeysPlace="below" />
      {problems.length > 0 && (
        <div className="hotkey-problems" role="status" aria-label="Hotkeys that are not working">
          {problems.map((problem) => (
            <p className="status-warning" key={problem}>
              {problem}
            </p>
          ))}
        </div>
      )}
      <div className="group">
        {FIELDS.map(({ key, label }) => (
          <div className="row hotkey-row" key={key}>
            <label className="row-title" htmlFor={`hotkey-${key}`}>
              {label}
            </label>
            {MAY_BE_EMPTY.has(key) && current[key] !== "" && (
              <button
                type="button"
                className="pill"
                aria-label={`Clear the ${label} hotkey`}
                disabled={disabled}
                onClick={() => change(key, "")}
              >
                Clear
              </button>
            )}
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
                setRefused(null);
                resume(event);
              }}
              disabled={disabled}
              aria-describedby="hotkeys-hint"
            />
          </div>
        ))}
        <div className="row">
          <span className="row-text">
            <span className="row-hint" id="hotkeys-hint">
              Click a field and press the new keys. Each needs {modifiers}, except PrintScreen and F1 to F24. The
              pause and stop hotkeys are taken only while you record.
            </span>
            <span className="status-error" role="alert">
              {refused?.keys === null && "Grab-it can't use that key. Press another one."}
              {refused?.keys &&
                `${refused.keys} would stop working in every other app. Add ${modifiers} to it.`}
            </span>
          </span>
          <span className="row-control">
            <button type="button" className="pill" onClick={() => { setDraft(null); setRefused(null); }} disabled={busy || !changed}>
              Revert
            </button>
            <button type="button" className="pill is-primary" onClick={save} disabled={disabled || busy || (!changed && problems.length === 0)}>
              Save hotkeys
            </button>
          </span>
        </div>
      </div>
    </section>
  );
}

export default HotkeysSection;
