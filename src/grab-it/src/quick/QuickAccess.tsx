import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import "./quick.css";
import {
  codeFormats,
  describeCodes,
  describeText,
  dismissAfter,
  firstLink,
  formatBytes,
  formatElapsed,
  formatName,
  isStructured,
  onQuickChanged,
  quickAction,
  quickInfo,
  quickDrag,
  quickHovered,
  quickThumbnail,
  type QuickAction,
  type QuickItem,
  type QuickShown,
} from "./api";
import { runFinished, type DrawnAction } from "./finished";
import { copyShotText, hasShotText, textCopied, watchShotText, type ShotText } from "../library/api";

const SECOND_CLICK_MS = 500;
const HOVER_CHECK_MS = 1000;

function drawnAction(action: QuickAction, item: QuickItem): DrawnAction | null {
  return item.kind === "capture" && (action === "copy" || action === "pin") ? action : null;
}

function errorMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return "Something went wrong.";
}

function Icon({ children }: { children: ReactNode }) {
  return (
    <svg
      width="16"
      height="16"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

const ICONS = {
  copy: (
    <>
      <rect x="9" y="9" width="12" height="12" rx="2" />
      <path d="M5 15V5a2 2 0 0 1 2-2h10" />
    </>
  ),
  edit: (
    <>
      <path d="M12 20h9" />
      <path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z" />
    </>
  ),
  pin: (
    <>
      <path d="M12 17v5" />
      <path d="M9 3h6l-1 6 4 4H6l4-4Z" />
    </>
  ),
  folder: <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" />,
  trash: (
    <>
      <path d="M4 7h16" />
      <path d="M9 7V4h6v3" />
      <path d="M6 7l1 13h10l1-13" />
    </>
  ),
  close: (
    <>
      <path d="M6 6l12 12" />
      <path d="M18 6 6 18" />
    </>
  ),
  check: <path d="M5 12.5 10 17.5 19 7" />,
  play: <path d="M8 5.5v13l11-6.5Z" fill="currentColor" />,
  undo: (
    <>
      <path d="M9 14 4 9l5-5" />
      <path d="M4 9h10a6 6 0 0 1 0 12h-3" />
    </>
  ),
  warning: (
    <>
      <path d="M12 4 2.5 20h19Z" />
      <path d="M12 10v4M12 17h.01" />
    </>
  ),
  text: <path d="M5 7V5h14v2M12 5v14M9 19h6" />,
  link: (
    <>
      <path d="M14 4h6v6" />
      <path d="M20 4 11 13" />
      <path d="M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5" />
    </>
  ),
};

function useStoredText(path: string | null): { id: number; text: ShotText } | null {
  const [stored, setStored] = useState<{ path: string; id: number; text: ShotText } | null>(null);
  useEffect(() => {
    if (!path) return;
    return watchShotText(path, (id, text) => setStored(id !== null && text ? { path, id, text } : null));
  }, [path]);
  return stored !== null && stored.path === path ? stored : null;
}

function useThumbnail(item: QuickItem | null): string | null {
  const [loaded, setLoaded] = useState<{ path: string; url: string } | null>(null);
  const path = item?.kind === "capture" || item?.kind === "recorded" ? item.path : null;
  useEffect(() => {
    if (!path) return;
    let cancelled = false;
    let made: string | null = null;
    quickThumbnail()
      .then((bytes) => {
        if (cancelled || typeof URL.createObjectURL !== "function") return;
        made = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
        setLoaded({ path, url: made });
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
      if (made) URL.revokeObjectURL(made);
    };
  }, [path]);
  return loaded && loaded.path === path ? loaded.url : null;
}

function QuickAccess() {
  const [current, setCurrent] = useState<QuickShown | null>(null);
  const item = current?.item ?? null;
  const [flash, setFlash] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [hovered, setHovered] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [drawing, setDrawing] = useState(false);
  const dragActive = useRef(false);
  const pendingDrag = useRef<{ x: number; y: number; pointer: number; target: QuickShown } | null>(null);
  const suppressClick = useRef<number | null>(null);
  const [shown, setShown] = useState(0);
  const swapping = useRef(false);
  const settling = useRef<number | undefined>(undefined);
  const busy = useRef(false);
  const latest = useRef<QuickShown | null>(null);
  const thumbnail = useThumbnail(item);
  const stored = useStoredText(item?.kind === "capture" ? item.path : null);

  const show = useCallback((next: QuickShown | null) => {
    busy.current = false;
    if (swapping.current) {
      window.clearTimeout(settling.current);
      settling.current = window.setTimeout(() => {
        settling.current = undefined;
      }, SECOND_CLICK_MS);
    }
    swapping.current = false;
    pendingDrag.current = null;
    suppressClick.current = null;
    latest.current = next;
    setCurrent(next);
    setFlash(null);
    setError(null);
    setDrawing(false);
    setShown((count) => count + 1);
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    quickInfo()
      .then((loaded) => {
        if (!cancelled) show(loaded);
      })
      .catch((err: unknown) => {
        if (!cancelled) setError(errorMessage(err));
      });
    onQuickChanged((next) => {
      if (!cancelled) show(next);
    })
      .then((stop) => {
        if (cancelled) {
          stop();
          return;
        }
        unlisten = stop;
        return quickInfo().then((fresh) => {
          if (cancelled || fresh === null) return;
          if (latest.current?.generation !== fresh.generation) show(fresh);
        });
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [show]);

  const run = useCallback((action: QuickAction, done?: string) => {
    const target = latest.current;
    if (!target || busy.current || dragActive.current) return;
    if (settling.current !== undefined) return;
    const swaps = action === "delete" || action === "undo";
    const ends = !swaps && action !== "copy" && action !== "copyOriginal" && action !== "copyText" && action !== "reveal";
    const drawn = drawnAction(action, target.item);
    if (ends || swaps || drawn) busy.current = true;
    swapping.current = swaps;
    setError(null);
    if (drawn) setDrawing(true);
    (drawn ? runFinished(drawn, target.generation, () => latest.current === target) : quickAction(action, target.generation))
      .then(() => {
        if (latest.current !== target) return;
        setDrawing(false);
        if (drawn === "copy") busy.current = false;
        if (done) setFlash(done);
        if (ends) {
          latest.current = null;
          setCurrent(null);
          setHovered(false);
        }
      })
      .catch((err: unknown) => {
        if (latest.current !== target) return;
        busy.current = false;
        setDrawing(false);
        swapping.current = false;
        setError(errorMessage(err));
      });
  }, []);

  const beginDrag = (event: ReactPointerEvent<HTMLElement>) => {
    if (event.button !== 0 || !latest.current || busy.current || dragActive.current) return;
    if ((event.target as HTMLElement).closest("button") && event.currentTarget.tagName !== "BUTTON") return;
    suppressClick.current = null;
    pendingDrag.current = { x: event.clientX, y: event.clientY, pointer: event.pointerId, target: latest.current };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  useEffect(() => {
    const move = (event: PointerEvent) => {
      const pending = pendingDrag.current;
      if (!pending || event.pointerId !== pending.pointer || latest.current !== pending.target) return;
      if (Math.hypot(event.clientX - pending.x, event.clientY - pending.y) < 5) return;
      pendingDrag.current = null;
      suppressClick.current = pending.target.generation;
      dragActive.current = true;
      setDragging(true);
      setError(null);
      quickDrag(pending.target.generation)
        .catch((err: unknown) => {
          if (latest.current === pending.target) setError(errorMessage(err));
        })
        .finally(() => {
          dragActive.current = false;
          setDragging(false);
          setShown((count) => count + 1);
        });
    };
    const end = () => { pendingDrag.current = null; };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
    };
  }, []);

  const copyText = useCallback((id: number) => {
    const target = latest.current;
    if (!target) return;
    setError(null);
    copyShotText(id)
      .then((text) => {
        if (latest.current === target) setFlash(textCopied(text));
      })
      .catch((err: unknown) => {
        if (latest.current === target) setError(errorMessage(err));
      });
  }, []);

  useEffect(() => {
    if (!hovered) return;
    let stopped = false;
    const check = () => {
      quickHovered()
        .then((over) => {
          if (!stopped && !over) setHovered(false);
        })
        .catch(() => {
        });
    };
    check();
    const timer = window.setInterval(check, HOVER_CHECK_MS);
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
  }, [hovered, shown]);

  const lifetime = item ? dismissAfter(item, current?.seconds ?? 8) : null;
  const paused = hovered || dragging || drawing || error !== null;
  useEffect(() => {
    if (lifetime === null || paused) return;
    const timer = window.setTimeout(() => run("close"), lifetime);
    return () => window.clearTimeout(timer);
  }, [lifetime, paused, shown, flash, run]);

  const close = (
    <button type="button" className="quick-close" aria-label="Dismiss" title="Dismiss" onClick={() => run("close")}>
      <Icon>{ICONS.close}</Icon>
    </button>
  );
  const timerBar = lifetime !== null && (
    <div
      key={`${shown}:${flash ?? ""}`}
      className="quick-timer"
      style={{ animationDuration: `${lifetime}ms`, animationPlayState: paused ? "paused" : "running" }}
    />
  );
  const hover = { "data-hovered": hovered || undefined, onMouseMove: () => setHovered(true), onMouseEnter: () => setHovered(true), onMouseLeave: () => setHovered(false) };

  if (!item) {
    return (
      <main className="quick quick-message" data-testid="quick" {...hover}>
        {error && (
          <>
            <p role="alert">{error}</p>
            {close}
          </>
        )}
      </main>
    );
  }

  if (item.kind === "capture") {
    const badge = flash ?? (item.copied ? "Copied" : null);
    return (
      <main className="quick quick-capture" data-testid="quick" {...hover}>
        <header className="quick-head">
          {badge && (
            <span className="quick-badge" role="status">
              <Icon>{ICONS.check}</Icon>
              {badge}
            </span>
          )}
          {stored?.text.state === "waiting" ? (
            <button type="button" className="quick-copy-text" disabled>
              Reading text…
            </button>
          ) : (
            stored &&
            hasShotText(stored.text) && (
              <button
                type="button"
                className="quick-copy-text"
                onClick={() => copyText(stored.id)}
                title="Copy the text in the capture"
              >
                <Icon>{ICONS.text}</Icon>
                Copy text
              </button>
            )
          )}
          <span className="quick-size">
            {item.width} × {item.height}
          </span>
          {close}
        </header>
        <div className="quick-stage">
          <button
            type="button"
            className="quick-preview quick-drag-source"
            onPointerDown={beginDrag}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") suppressClick.current = null;
            }}
            onDragStart={(event) => event.preventDefault()}
            aria-label={`Annotate ${item.fileName}`}
            title="Click to annotate, or drag to share the original PNG"
            onClick={(event) => {
              if (suppressClick.current === current?.generation) {
                event.preventDefault();
                return;
              }
              run("edit");
            }}
          >
            {thumbnail && <img src={thumbnail} alt="" draggable={false} />}
          </button>
        </div>
        {item.note && (
          <p className="quick-note" title={item.note}>
            <Icon>{ICONS.warning}</Icon>
            <span>{item.note}</span>
          </p>
        )}
        {error ? (
          <p className="quick-error" role="alert">
            {error}
          </p>
        ) : (
          <div className="quick-actions" role="toolbar" aria-label="Capture actions">
            <button type="button" onClick={() => run("copy", "Copied")} title="Copy to the clipboard">
              <Icon>{ICONS.copy}</Icon>
              Copy
            </button>
            <button type="button" onClick={() => run("edit")} title="Open in the editor">
              <Icon>{ICONS.edit}</Icon>
              Annotate
            </button>
            <button type="button" onClick={() => run("pin")} title="Float above other windows">
              <Icon>{ICONS.pin}</Icon>
              Pin
            </button>
            <button type="button" className="icon-only" aria-label="Show in folder" title="Show in folder" onClick={() => run("reveal")}>
              <Icon>{ICONS.folder}</Icon>
            </button>
            <button type="button" className="icon-only danger" aria-label="Delete" title="Delete this capture" onClick={() => run("delete")}>
              <Icon>{ICONS.trash}</Icon>
            </button>
          </div>
        )}
        {timerBar}
      </main>
    );
  }

  if (item.kind === "recorded") {
    const video = item.format === "mp4";
    const what = video ? "Video" : "GIF";
    return (
      <main className="quick quick-capture quick-recorded" data-testid="quick" {...hover}>
        <header className="quick-head">
          <span className="quick-badge" role="status">
            <Icon>{ICONS.check}</Icon>
            {flash ?? `${what} saved`}
          </span>
          <span className="quick-size">
            {formatElapsed(item.durationMs)} · {formatBytes(item.bytes)}
          </span>
          {close}
        </header>
        <div className="quick-stage">
          <button
            type="button"
            className="quick-preview quick-drag-source"
            onPointerDown={beginDrag}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") suppressClick.current = null;
            }}
            onDragStart={(event) => event.preventDefault()}
            aria-label={`Play ${item.fileName}`}
            onClick={(event) => {
              if (suppressClick.current === current?.generation) {
                event.preventDefault();
                return;
              }
              run("open");
            }}
          >
            {thumbnail && <img src={thumbnail} alt="" draggable={false} />}
            <span className="quick-play" aria-hidden="true">
              <Icon>{ICONS.play}</Icon>
            </span>
          </button>
        </div>
        <div className="quick-body quick-recording-details quick-drag-source"
          onPointerDown={beginDrag} onDragStart={(event) => event.preventDefault()}>
          <p className="quick-detail">{item.fileName}</p>
        </div>
        {item.fallback && (
          <p className="quick-note" title={item.fallback}>
            <Icon>{ICONS.warning}</Icon>
            <span>{item.fallback}</span>
          </p>
        )}
        {error ? (
          <p className="quick-error" role="alert">
            {error}
          </p>
        ) : (
          <div className="quick-actions" role="toolbar" aria-label="Recording actions">
            <button type="button" onClick={() => run("copy", "Copied")}>
              <Icon>{ICONS.copy}</Icon>
              Copy
            </button>
            {video && (
              <button type="button" onClick={() => run("edit")}>
                <Icon>{ICONS.edit}</Icon>
                Edit
              </button>
            )}
            <button type="button" className="icon-only" aria-label="Show in folder" onClick={() => run("reveal")}>
              <Icon>{ICONS.folder}</Icon>
            </button>
            <button
              type="button"
              className="icon-only danger"
              aria-label="Delete"
              onClick={() => run("delete")}
            >
              <Icon>{ICONS.trash}</Icon>
            </button>
          </div>
        )}
        {timerBar}
      </main>
    );
  }

  if (item.kind === "deleted") {
    return (
      <main className="quick quick-deleted" data-testid="quick" {...hover}>
        <div className="quick-body" role={error ? "alert" : "status"}>
          <p className="quick-title">Deleted</p>
          <p className="quick-detail" title={item.fileName}>
            <span>{error ?? item.fileName}</span>
          </p>
        </div>
        <button type="button" className="quick-undo" onClick={() => run("undo")} title="Bring it back">
          <Icon>{ICONS.undo}</Icon>
          Undo
        </button>
        {close}
        {timerBar}
      </main>
    );
  }

  if (item.kind === "colour") {
    return (
      <main className="quick quick-colour" data-testid="quick" {...hover}>
        <span className="quick-swatch" style={{ background: item.hex }} aria-hidden="true" />
        <div className="quick-body" role="status">
          <p className="quick-title">{item.hex}</p>
          <p className="quick-detail">{item.rgb}</p>
          <p className="quick-detail">
            <Icon>{ICONS.check}</Icon> Copied to the clipboard
          </p>
        </div>
        {close}
        {timerBar}
      </main>
    );
  }

  if (item.kind === "text") {
    const tidy = item.tidy;
    const done = tidy?.state === "done" ? tidy : null;
    const waiting = done !== null && !done.copied;
    const format = done ? formatName(done.format, done.language) : null;
    const showActions = item.original !== undefined || waiting || flash !== null;
    return (
      <main className="quick quick-text" data-testid="quick" {...hover}>
        <div className="quick-body" role="status">
          <p className="quick-title">
            {waiting && flash === null ? (
              "Text tidied"
            ) : (
              <>
                <Icon>{ICONS.check}</Icon> {flash ?? "Text copied"}
              </>
            )}
          </p>
          {!tidy && <p className="quick-detail">{describeText(item.text)}</p>}
          {tidy?.state === "working" && (
            <p className="quick-detail quick-tidy" data-testid="quick-tidy">
              <span className="quick-spinner is-small" aria-hidden="true" />
              {tidy.by} is tidying it up…
            </p>
          )}
          {done && (
            <p className="quick-detail quick-tidy" data-testid="quick-tidy" title={describeText(item.text)}>
              {done.changed ? `Tidied by ${done.by}` : `Checked by ${done.by}`}
              {format && ` · ${format}`}
            </p>
          )}
          {tidy?.state === "failed" && (
            <p className="quick-detail quick-tidy quick-error-text" data-testid="quick-tidy" title={tidy.message}>
              {tidy.by} could not tidy it up
            </p>
          )}
          {item.missesLetters && (
            <p className="quick-detail">Grab-it can't read letters such as é or ü on this computer, and put a ? instead.</p>
          )}
        </div>
        <pre className={`quick-text-preview${isStructured(done?.format) ? " is-code" : ""}`}>{item.text}</pre>
        {error && (
          <p className="quick-detail quick-error-text" role="alert">
            {error}
          </p>
        )}
        {showActions && (
          <div className="quick-inline-actions quick-text-actions" role="toolbar" aria-label="Text actions">
            <button type="button" onClick={() => run("copy", "Copied")} title="Copy this text">
              <Icon>{ICONS.copy}</Icon>
              Copy
            </button>
            {item.original !== undefined && (
              <button
                type="button"
                onClick={() => run("copyOriginal", "Copied as read")}
                title="Copy the text as OCR read it, before tidying"
              >
                Copy as read
              </button>
            )}
          </div>
        )}
        {close}
        {timerBar}
      </main>
    );
  }

  if (item.kind === "code") {
    const link = firstLink(item.codes);
    const hasText = item.text.trim().length > 0;
    return (
      <main className="quick quick-text quick-code" data-testid="quick" {...hover}>
        <div className="quick-body" role="status">
          <p className="quick-title">
            <Icon>{ICONS.check}</Icon> {flash ?? describeCodes(item.codes)}
          </p>
          <p className="quick-detail">{codeFormats(item.codes)}</p>
        </div>
        <pre className="quick-text-preview is-code" data-testid="quick-codes">
          {item.codes.map((code) => code.value).join("\n")}
        </pre>
        {error && (
          <p className="quick-detail quick-error-text" role="alert">
            {error}
          </p>
        )}
        <div className="quick-inline-actions quick-text-actions" role="toolbar" aria-label="Code actions">
          <button
            type="button"
            onClick={() => run("copy", "Copied")}
            title={item.codes.length === 1 ? "Copy the code's value" : "Copy every code's value, one per line"}
          >
            <Icon>{ICONS.copy}</Icon>
            Copy
          </button>
          {hasText && (
            <button type="button" onClick={() => run("copyText", "Text copied")} title="Copy the text around the code">
              Copy text
            </button>
          )}
          {link !== null && (
            <button type="button" onClick={() => run("openLink")} title={`Open ${link} in your browser`}>
              <Icon>{ICONS.link}</Icon>
              Open link
            </button>
          )}
        </div>
        {close}
        {timerBar}
      </main>
    );
  }

  const title = item.kind === "notice" ? item.title : item.kind === "error" ? "Capture failed" : item.message;
  return (
    <main className={`quick quick-message quick-${item.kind}`} data-testid="quick" {...hover}>
      {item.kind === "working" && <span className="quick-spinner" aria-hidden="true" />}
      <div className="quick-body" role={item.kind === "error" ? "alert" : "status"}>
        <p className="quick-title">{title}</p>
        {item.kind !== "working" && <p className="quick-detail">{item.message}</p>}
      </div>
      {close}
      {timerBar}
    </main>
  );
}

export default QuickAccess;
