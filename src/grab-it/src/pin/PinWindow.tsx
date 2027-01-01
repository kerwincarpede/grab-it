import { useEffect, useReducer, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./pin.css";
import { shortcutKey } from "../app/shortcutKey";
import { nudgeDelta } from "../editor/tools";
import {
  clampOpacity,
  imageLimit,
  MIN_OPACITY,
  OPACITY_STEP,
  pinClose,
  pinCopy,
  pinEdit,
  pinImage,
  pinInfo,
  pinLock,
  pinNudge,
  pinZoom,
  wheelFactor,
  wheelOpacity,
  ZOOM_STEP,
  type PinInfo,
  type PinPoint,
  type PinSize,
} from "./api";

const COVERED = "Other windows can cover this pin.";

function errorMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return "Something went wrong.";
}

function Icon({ children }: { children: ReactNode }) {
  return (
    <svg
      width="15"
      height="15"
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
  opacity: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 3.5a8.5 8.5 0 0 1 0 17Z" fill="currentColor" />
    </>
  ),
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
  lock: (
    <>
      <rect x="5" y="11" width="14" height="9" rx="2" />
      <path d="M8 11V8a4 4 0 0 1 8 0v3" />
    </>
  ),
  smaller: <path d="M5 12h14" />,
  larger: <path d="M5 12h14M12 5v14" />,
  close: <path d="M6 6l12 12M18 6 6 18" />,
};

const middle = (): PinPoint => ({ x: window.innerWidth / 2, y: window.innerHeight / 2 });
const barCorner = (): PinPoint => ({ x: window.innerWidth, y: 0 });

function PinWindow() {
  const [info, setInfo] = useState<PinInfo | null>(null);
  const [imageUrl, setImageUrl] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [opacity, setOpacity] = useState(1);
  const [shown, setShown] = useState<PinSize | null>(null);
  const [, resized] = useReducer((count: number) => count + 1, 0);
  const closed = useRef(false);

  useEffect(() => {
    let cancelled = false;
    let url: string | null = null;
    pinInfo()
      .then((loaded) => {
        if (cancelled) return;
        setInfo(loaded);
        setShown(loaded.shown);
        if (loaded.warnCovered) setMessage(COVERED);
      })
      .catch((err: unknown) => {
        if (!cancelled) setMessage(errorMessage(err));
      });
    pinImage()
      .then((bytes) => {
        if (cancelled || typeof URL.createObjectURL !== "function") return;
        url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
        setImageUrl(url);
      })
      .catch((err: unknown) => {
        if (!cancelled) setMessage(errorMessage(err));
      });
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, []);

  useEffect(() => {
    window.addEventListener("resize", resized);
    return () => window.removeEventListener("resize", resized);
  }, []);

  useEffect(() => {
    if (!message) return;
    const timer = window.setTimeout(() => setMessage(null), message === COVERED ? 8000 : 1600);
    return () => window.clearTimeout(timer);
  }, [message]);

  function close() {
    if (closed.current) return;
    closed.current = true;
    pinClose().catch((err: unknown) => {
      closed.current = false;
      setMessage(errorMessage(err));
    });
  }

  function zoom(factor: number | null, around: PinPoint) {
    if (factor === null) return;
    pinZoom(factor, around).then(setShown).catch((err: unknown) => setMessage(errorMessage(err)));
  }

  function fade(deltaY: number) {
    if (!info?.canFade) return;
    setOpacity((current) => wheelOpacity(current, deltaY));
  }

  function nudge(dx: number, dy: number) {
    pinNudge(dx, dy).catch((err: unknown) => setMessage(errorMessage(err)));
  }

  function lock() {
    pinLock()
      .then(() => setMessage("Locked. Unlock it from the tray menu."))
      .catch((err: unknown) => setMessage(errorMessage(err)));
  }

  function copy() {
    pinCopy()
      .then(() => setMessage("Copied"))
      .catch((err: unknown) => setMessage(errorMessage(err)));
  }

  function edit() {
    pinEdit().catch((err: unknown) => setMessage(errorMessage(err)));
  }

  const actions = useRef({ close, zoom, copy, fade, nudge });
  useEffect(() => {
    actions.current = { close, zoom, copy, fade, nudge };
  });
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      const mod = event.ctrlKey || event.metaKey;
      if (event.key === "Escape") actions.current.close();
      else if (mod && shortcutKey(event) === "c") actions.current.copy();
      else if (event.key === "+" || event.key === "=") actions.current.zoom(ZOOM_STEP, middle());
      else if (event.key === "-") actions.current.zoom(1 / ZOOM_STEP, middle());
      else {
        if (event.target instanceof HTMLInputElement) return;
        const delta = mod || event.altKey ? null : nudgeDelta(event.key, event.shiftKey);
        if (!delta) return;
        actions.current.nudge(delta.x, delta.y);
      }
      event.preventDefault();
    }
    function onWheel(event: WheelEvent) {
      event.preventDefault();
      if (event.ctrlKey || event.metaKey) actions.current.fade(event.deltaY);
      else actions.current.zoom(wheelFactor(event.deltaY), { x: event.clientX, y: event.clientY });
    }
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("wheel", onWheel);
    };
  }, []);

  function onMouseDown(event: MouseEvent) {
    if (event.button !== 0 || event.detail > 1) return;
    try {
      void getCurrentWindow()
        .startDragging()
        .catch(() => undefined);
    } catch {
    }
  }

  return (
    <main
      className="pin"
      data-testid="pin"
      data-ready={imageUrl ? "true" : "false"}
      style={{ "--pin-opacity": opacity } as CSSProperties}
      onMouseDown={onMouseDown}
      onDoubleClick={close}
      onContextMenu={(event) => event.preventDefault()}
    >
      {imageUrl && (
        <img
          className="pin-image"
          src={imageUrl}
          alt="Pinned capture"
          draggable={false}
          style={shown ? imageLimit(shown, { width: window.innerWidth, height: window.innerHeight }) : undefined}
        />
      )}
      <div
        className="pin-bar"
        role="toolbar"
        aria-label="Pin actions"
        onMouseDown={(event) => event.stopPropagation()}
        onDoubleClick={(event) => event.stopPropagation()}
      >
        {info?.canFade && (
          <label className="pin-fade" title="Opacity (Ctrl/⌘ + scroll)">
            <Icon>{ICONS.opacity}</Icon>
            <input
              type="range"
              className="pin-opacity"
              aria-label="Opacity"
              min={MIN_OPACITY * 100}
              max={100}
              step={OPACITY_STEP * 100}
              value={Math.round(opacity * 100)}
              aria-valuetext={`${Math.round(opacity * 100)}%`}
              onChange={(event) => setOpacity(clampOpacity(Number(event.target.value) / 100))}
            />
          </label>
        )}
        <button type="button" onClick={copy} aria-label="Copy" title="Copy (Ctrl+C)">
          <Icon>{ICONS.copy}</Icon>
          <span className="pin-label">Copy</span>
        </button>
        {info?.editable && (
          <button type="button" onClick={edit} aria-label="Annotate" title="Open in the editor">
            <Icon>{ICONS.edit}</Icon>
            <span className="pin-label">Annotate</span>
          </button>
        )}
        <button type="button" onClick={lock} aria-label="Lock" title="Lock: clicks pass through until you unlock it from the tray menu">
          <Icon>{ICONS.lock}</Icon>
          <span className="pin-label">Lock</span>
        </button>
        <button type="button" onClick={() => zoom(1 / ZOOM_STEP, barCorner())} aria-label="Smaller" title="Smaller (-)">
          <Icon>{ICONS.smaller}</Icon>
        </button>
        <button type="button" onClick={() => zoom(ZOOM_STEP, barCorner())} aria-label="Larger" title="Larger (+)">
          <Icon>{ICONS.larger}</Icon>
        </button>
        <button type="button" onClick={close} aria-label="Close" title="Close (Esc)">
          <Icon>{ICONS.close}</Icon>
        </button>
      </div>
      {message && (
        <p className="pin-message" role="status">
          {message}
        </p>
      )}
    </main>
  );
}

export default PinWindow;
