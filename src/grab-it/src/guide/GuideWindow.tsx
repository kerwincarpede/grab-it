import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import "../app/app.css";
import "./guide.css";
import Dialog from "../app/Dialog";
import { shortcutKey } from "../app/shortcutKey";
import { beforeClose } from "../app/closing";
import { useOutsideClick } from "../library/useOutsideClick";
import {
  chooseExportPath,
  copyGuide,
  exportGuide,
  guideInfo,
  onGuideChanged,
  openInEditor,
  saveGuide,
  type ExportStep,
} from "./api";
import {
  EXPORT_FORMATS,
  insertStep,
  mergeDescriptions,
  mergeEdits,
  moveStep,
  readStep,
  removeStep,
  savedSteps,
  toBase64,
  withoutPictures,
  type GuideFormat,
  type GuideStep,
} from "./model";
import { pictureStore } from "./pictures";
import { onLibraryChanged } from "../library/api";

const TOAST_MS = 8000;

function inTextField(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || target.closest("input, textarea, select") !== null);
}

interface DeletedStep {
  step: GuideStep;
  index: number;
}

interface StepCardProps {
  step: GuideStep;
  number: number;
  count: number;
  pictureOf: ReturnType<typeof pictureStore>;
  onDescription: (description: string) => void;
  onCommit: () => void;
  onMove: (to: number) => void;
  onDelete: () => void;
}

function StepCard({ step, number, count, pictureOf, onDescription, onCommit, onMove, onDelete }: StepCardProps) {
  const { capture, annotations, parts, problem } = step;
  const [thumb, setThumb] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [viewing, setViewing] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void pictureOf({ capture, annotations, parts, problem }, number).then((picture) => {
      if (cancelled) return;
      setFailed("problem" in picture ? picture.problem : null);
      setThumb("problem" in picture ? null : URL.createObjectURL(new Blob([picture.png as BlobPart], { type: "image/png" })));
    });
    return () => {
      cancelled = true;
    };
  }, [pictureOf, capture, annotations, parts, problem, number]);

  useEffect(() => {
    if (!thumb) return;
    return () => URL.revokeObjectURL(thumb);
  }, [thumb]);

  return (
    <li className="guide-step">
      <div className="guide-step-number" aria-hidden="true">
        {number}
      </div>
      <div className="guide-step-image">
        {thumb ? (
          <button type="button" className="guide-step-view" aria-label={`View step ${number} larger`} onClick={() => setViewing(true)}>
            <img src={thumb} alt="" />
          </button>
        ) : (
          <div className="guide-step-placeholder">{failed ?? "Loading…"}</div>
        )}
      </div>
      <div className="guide-step-body">
        <label className="guide-step-label" htmlFor={`step-${step.capture}`}>
          Step {number}
        </label>
        <textarea
          id={`step-${step.capture}`}
          className="guide-step-text"
          rows={2}
          value={step.description}
          onChange={(event) => onDescription(event.target.value)}
          onBlur={onCommit}
        />
        <div className="guide-step-actions">
          <button type="button" className="btn btn-small" data-action="up" disabled={number === 1} onClick={() => onMove(number - 2)} aria-label={`Move step ${number} up`}>
            Move up
          </button>
          <button type="button" className="btn btn-small" data-action="down" disabled={number === count} onClick={() => onMove(number)} aria-label={`Move step ${number} down`}>
            Move down
          </button>
          <button type="button" className="btn btn-small" disabled={!step.exists} onClick={() => void openInEditor(step.capture)}>
            Open in editor
          </button>
          <button type="button" className="btn btn-small" data-action="delete" onClick={onDelete} aria-label={`Delete step ${number}`}>
            Delete
          </button>
        </div>
      </div>
      {viewing && thumb && (
        <Dialog title={`Step ${number}`} className="guide-view" onClose={() => setViewing(false)}>
          <img className="guide-view-image" src={thumb} alt={`Step ${number}`} />
          {step.description.trim() && <p className="guide-view-text">{step.description.trim()}</p>}
        </Dialog>
      )}
    </li>
  );
}

export default function GuideWindow() {
  const [title, setTitle] = useState("");
  const [steps, setSteps] = useState<GuideStep[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [toast, setToast] = useState<{ number: number } | null>(null);
  const deleted = useRef<DeletedStep[]>([]);
  const [pictureOf] = useState(pictureStore);
  const edited = useRef(new Set<string>());
  const list = useRef<HTMLOListElement>(null);
  const undoButton = useRef<HTMLButtonElement>(null);
  const refocus = useRef<{ index: number; action: "up" | "down" | "delete" } | null>(null);
  useLayoutEffect(() => {
    if (!refocus.current) return;
    const { index, action } = refocus.current;
    refocus.current = null;
    const card = list.current?.children[index];
    const button = card?.querySelector<HTMLElement>(`[data-action="${action}"]:not(:disabled)`) ?? card?.querySelector<HTMLElement>("[data-action]:not(:disabled)");
    (button ?? undoButton.current)?.focus();
  }, [steps]);
  const menu = useRef<HTMLDivElement>(null);
  useOutsideClick(menu, menuOpen, () => setMenuOpen(false));

  useEffect(() => {
    guideInfo()
      .then((info) => {
        setTitle(info.title);
        setSteps(info.steps.map(readStep));
      })
      .catch((err: unknown) => setError(String(err)));
    const refresh = () => {
      guideInfo()
        .then((info) => setSteps((current) => current && mergeEdits(mergeDescriptions(current, info.steps, edited.current), info.steps)))
        .catch(() => {});
    };
    const listening = [onGuideChanged(refresh), onLibraryChanged(refresh)];
    return () => {
      for (const stop of listening) stop.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);

  const unsaved = useRef<GuideStep[] | null>(null);
  const saving = useRef<Promise<void>>(Promise.resolve());
  const save = useCallback((next: GuideStep[]) => {
    unsaved.current = next;
    saving.current = saveGuide(savedSteps(next)).then(
      () => {
        if (unsaved.current === next) unsaved.current = null;
      },
      (err: unknown) => setError(String(err)),
    );
    return saving.current;
  }, []);
  const persist = useCallback(
    (next: GuideStep[]) => {
      setSteps(next);
      void save(next);
    },
    [save],
  );

  useEffect(() => {
    let warnedFor: GuideStep[] | null = null;
    return beforeClose(async () => {
      await saving.current;
      const kept = unsaved.current;
      if (!kept) return true;
      await save(kept);
      if (!unsaved.current || warnedFor === kept) return true;
      warnedFor = kept;
      setError("Could not save the guide. Close again to discard your changes.");
      return false;
    });
  }, [save]);

  const remove = (index: number) => {
    if (!steps) return;
    deleted.current.push({ step: steps[index], index });
    refocus.current = { index: Math.min(index, steps.length - 2), action: "delete" };
    persist(removeStep(steps, index));
    setToast({ number: index + 1 });
  };

  const undo = useCallback(() => {
    if (!steps) return;
    const last = deleted.current.pop();
    if (!last) return;
    refocus.current = { index: last.index, action: "delete" };
    persist(insertStep(steps, last.index, last.step));
    setToast(null);
  }, [steps, persist]);

  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => setToast(null), TOAST_MS);
    return () => clearTimeout(timer);
  }, [toast]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey || shortcutKey(event) !== "z") return;
      if (inTextField(event.target) || deleted.current.length === 0) return;
      event.preventDefault();
      undo();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [undo]);

  const drawnSteps = useCallback(async (): Promise<{ payload: ExportStep[]; note: string }> => {
    await saving.current;
    const shown = mergeEdits(steps ?? [], (await guideInfo()).steps);
    const pictures = await Promise.all(shown.map((step, index) => pictureOf(step, index + 1)));
    const payload = shown.map((step, index) => {
      const picture = pictures[index];
      return { description: step.description.trim(), png: "png" in picture ? toBase64(picture.png) : null };
    });
    return { payload, note: withoutPictures(payload.flatMap(({ png }, index) => (png === null ? [index + 1] : []))) };
  }, [steps, pictureOf]);

  const run = useCallback(async (work: () => Promise<string | null>) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const done = await work();
      if (done) setNotice(done);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }, []);

  const exportAs = (format: GuideFormat) => {
    setMenuOpen(false);
    void run(async () => {
      const path = await chooseExportPath(title, format);
      if (!path) return null;
      const { payload, note } = await drawnSteps();
      await exportGuide(format, path, payload);
      return note ? `Exported to ${path}.${note}` : `Exported to ${path}`;
    });
  };

  const copy = () =>
    void run(async () => {
      const { payload, note } = await drawnSteps();
      await copyGuide(payload);
      return `Copied the guide.${note}`;
    });

  if (error && !steps) {
    return (
      <main className="window guide">
        <p className="guide-error" role="alert">
          {error}
        </p>
      </main>
    );
  }

  return (
    <main className="window guide">
      <header className="guide-header">
        <h1>{title || "Guide"}</h1>
        <div className="guide-header-actions">
          <button type="button" className="btn" disabled={busy || !steps?.length} onClick={copy}>
            Copy
          </button>
          <div className="guide-menu" ref={menu}>
            <button
              type="button"
              className="btn btn-primary"
              aria-haspopup="menu"
              aria-expanded={menuOpen}
              disabled={busy || !steps?.length}
              onClick={() => setMenuOpen((open) => !open)}
            >
              Export
            </button>
            {menuOpen && (
              <div className="guide-menu-list" role="menu">
                {EXPORT_FORMATS.map((entry) => (
                  <button key={entry.format} type="button" role="menuitem" onClick={() => exportAs(entry.format)}>
                    {entry.label} <span className="guide-menu-ext">.{entry.extension}</span>
                  </button>
                ))}
              </div>
            )}
          </div>
        </div>
      </header>
      {error && (
        <p className="guide-error" role="alert">
          {error}
        </p>
      )}
      {notice && (
        <p className="guide-notice" role="status">
          {notice}
        </p>
      )}
      {steps === null ? (
        <p className="hint">Loading…</p>
      ) : steps.length === 0 ? (
        <p className="hint">This guide has no steps. Deleted steps stay in the Library.</p>
      ) : (
        <ol className="guide-steps" ref={list}>
          {steps.map((step, index) => (
            <StepCard
              key={step.capture}
              step={step}
              number={index + 1}
              count={steps.length}
              pictureOf={pictureOf}
              onDescription={(description) => {
                edited.current.add(step.capture);
                setSteps((current) => current && current.map((entry, at) => (at === index ? { ...entry, description } : entry)));
              }}
              onCommit={() => persist(steps)}
              onMove={(to) => {
                refocus.current = { index: to, action: to < index ? "up" : "down" };
                persist(moveStep(steps, index, to));
              }}
              onDelete={() => remove(index)}
            />
          ))}
        </ol>
      )}
      {toast && (
        <div className="guide-toast" role="status">
          <span>Step {toast.number} deleted.</span>
          <button type="button" ref={undoButton} className="guide-toast-undo" onClick={undo}>
            Undo
          </button>
        </div>
      )}
    </main>
  );
}
