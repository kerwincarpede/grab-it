import { useCallback, useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./recordbar.css";
import { CountdownRing, Rolling } from "./countdown";
import { isBareKey, useCountdownTotal } from "./countdownState";
import { errorText, useBarStatus } from "./useBarStatus";
import { useAway } from "./useAway";
import { useTip } from "./useTip";
import { useEffectiveHotkeys } from "../app/useEffectiveHotkeys";
import {
  CameraIcon,
  CloseIcon,
  GripIcon,
  MicIcon,
  MicOffIcon,
  PauseIcon,
  PinIcon,
  PlayIcon,
  RestartIcon,
  SpeakerIcon,
  SpeakerOffIcon,
  TrashIcon,
} from "../app/icons";
import {
  countdownLeft,
  discardRecording,
  fitBar,
  formatClock,
  isSolid,
  microphoneLevel,
  muteInput,
  pauseRecording,
  recordedMs,
  resetBarPosition,
  restartRecording,
  showWebcam,
  startNow,
  stopRecording,
  type BarExtra,
  type BarStatus,
} from "./api";

const EDGE = 10;
const MENU_GAP = 6;
const TIP_INSET = 4;
const TIP_RADIUS = 8;
const MENU_RADIUS = 12;
const ASK_BEFORE_LOSING_MS = 10_000;
const ASK_FOR_MS = 5_000;
const CLOSE_MENU_AFTER_MS = 1_500;
const LEVEL_MS = 100;
const METER_STEPS = [0.02, 0.08, 0.2, 0.4];

function run(action: () => Promise<unknown>) {
  action().catch((err: unknown) => console.error(`Grab-it: ${errorText(err)}`));
}

function useLevel(listening: boolean): number {
  const [level, setLevel] = useState(0);
  useEffect(() => {
    if (!listening) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      microphoneLevel()
        .then((next) => {
          if (!cancelled) setLevel(next ?? 0);
        })
        .catch(() => {
        });
    }, LEVEL_MS);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [listening]);
  return listening ? level : 0;
}

function inLowerHalf(): boolean {
  const { availTop = 0, availHeight } = window.screen as Screen & { availTop?: number };
  return window.screenY + window.outerHeight / 2 > availTop + availHeight / 2;
}

function keepFocus(event: MouseEvent) {
  event.preventDefault();
}

function startDragging() {
  try {
    void getCurrentWindow()
      .startDragging()
      .catch(() => undefined);
  } catch {
  }
}

interface ToolProps {
  label: string;
  tip: string;
  onClick: (event: MouseEvent) => void;
  children: ReactNode;
  className?: string;
  pressed?: boolean;
  expanded?: boolean;
  disabled?: boolean;
}

function MoreIcon({ size }: { size: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" focusable="false">
      <circle cx="5.5" cy="12" r="1.6" />
      <circle cx="12" cy="12" r="1.6" />
      <circle cx="18.5" cy="12" r="1.6" />
    </svg>
  );
}

function Tool({ label, tip, onClick, children, className, pressed, expanded, disabled }: ToolProps) {
  return (
    <button
      type="button"
      className={className ? `bar-tool ${className}` : "bar-tool"}
      aria-label={label}
      data-tip={tip}
      aria-pressed={pressed}
      aria-expanded={expanded}
      disabled={disabled}
      onMouseDown={keepFocus}
      onClick={onClick}
    >
      {children}
    </button>
  );
}

interface MenuProps {
  status: BarStatus;
  recorded: number;
  wide: boolean;
  away: boolean;
  onDone: () => void;
}

type MenuFit = "tall" | "wide" | "over-area";

function Menu({ status, recorded, wide, away, onDone }: MenuProps) {
  const [asking, setAsking] = useState<"restart" | "discard" | null>(null);
  useEffect(() => {
    if (!asking) return;
    const timer = window.setTimeout(() => setAsking(null), ASK_FOR_MS);
    return () => window.clearTimeout(timer);
  }, [asking]);
  useEffect(() => {
    if (!away || asking) return;
    const timer = window.setTimeout(onDone, CLOSE_MENU_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, [away, asking, onDone]);
  const recording = status.phase === "recording";
  const clock = formatClock(recorded);
  const choose = (action: () => Promise<unknown>) => () => {
    onDone();
    run(action);
  };
  const chooseToLose = (what: "restart" | "discard", action: () => Promise<unknown>) => () => {
    if (asking !== what && recorded >= ASK_BEFORE_LOSING_MS) setAsking(what);
    else choose(action)();
  };
  const toggle = (label: string, on: boolean, icon: ReactNode, change: () => Promise<unknown>) => (
    <button type="button" role="menuitemcheckbox" aria-checked={on} className="recordbar-item" onClick={() => run(change)}>
      {icon}
      <span className="recordbar-item-label">{label}</span>
      <span className="recordbar-switch" data-on={on ? "true" : "false"} aria-hidden="true" />
    </button>
  );
  return (
    <div className="recordbar-menu" role="menu" aria-label="Recording options" data-wide={wide ? "true" : undefined}>
      {status.microphone !== null &&
        !status.microphoneLost &&
        toggle("Microphone", !status.microphone, <MicIcon size={15} />, () => muteInput("microphone", !status.microphone))}
      {status.system !== null &&
        !status.systemLost &&
        toggle("System sound", !status.system, <SpeakerIcon size={15} />, () => muteInput("system", !status.system))}
      {toggle("Webcam", status.webcam, <CameraIcon size={15} />, () => showWebcam(!status.webcam))}
      <div className="recordbar-separator" role="separator" />
      <button
        type="button"
        role="menuitem"
        className="recordbar-item"
        data-asking={asking === "restart" ? "true" : undefined}
        disabled={!recording}
        onClick={chooseToLose("restart", restartRecording)}
      >
        <RestartIcon size={15} />
        <span className="recordbar-item-label">{asking === "restart" ? `Restart, lose ${clock}?` : "Restart"}</span>
      </button>
      <button
        type="button"
        role="menuitem"
        className="recordbar-item recordbar-danger"
        data-asking={asking === "discard" ? "true" : undefined}
        disabled={status.phase === "saving"}
        onClick={chooseToLose("discard", discardRecording)}
      >
        <TrashIcon size={15} />
        <span className="recordbar-item-label">{asking === "discard" ? `Discard ${clock}?` : "Discard"}</span>
      </button>
      <button type="button" role="menuitem" className="recordbar-item" onClick={choose(resetBarPosition)}>
        <PinIcon size={15} />
        <span className="recordbar-item-label">Move back to the top</span>
      </button>
    </div>
  );
}

interface RecordBarProps {
  status?: BarStatus | null;
}

function RecordBar({ status: given }: RecordBarProps) {
  const { status, now } = useBarStatus(given);
  const hotkeys = useEffectiveHotkeys();
  const { away, setTyping, stayed, entered, exited } = useAway();
  const [solid] = useState(() => isSolid(window.location.hash));
  const [menuChosen, setMenuOpen] = useState(false);
  const [up, setUp] = useState(false);
  const { tip, follow, leave, hide } = useTip(() => setUp(inLowerHalf()));
  const [shown, setShown] = useState(false);
  const [menuFit, setMenuFit] = useState<MenuFit>("tall");
  const [, setFontsReady] = useState(false);
  const pill = useRef<HTMLDivElement>(null);
  const below = useRef<HTMLDivElement>(null);
  const bubble = useRef<HTMLDivElement>(null);
  const fitted = useRef<string>("");

  const phase = status?.phase ?? null;
  const paused = status?.pausedAt !== null && status?.pausedAt !== undefined;
  const micLost = status?.microphoneLost === true;
  const systemLost = status?.systemLost === true;
  const micOn = status?.microphone === false && !micLost;
  const menuOpen = menuChosen && phase !== "saving";
  const level = useLevel(micOn && phase === "recording" && !paused);
  const counting = status?.phase === "countdown" && status.countdownEndsAt !== null;
  const left = counting ? countdownLeft(status, now) : 0;
  const total = useCountdownTotal(status?.countdownEndsAt ?? null, left);

  useLayoutEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (!status || menuOpen || !isBareKey(event)) return;
      if (status.phase === "countdown") {
        if (event.key === "Enter") run(startNow);
        else if (event.key === "Escape") run(stopRecording);
        else return;
      } else if (status.phase === "recording") {
        if (event.key === "Enter") run(stopRecording);
        else if (event.key === " ") run(() => pauseRecording(!paused));
        else return;
      } else return;
      event.preventDefault();
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  useLayoutEffect(() => {
    const look = solid ? "recordbar-solid" : "recordbar-clear";
    document.documentElement.classList.add(look);
    return () => document.documentElement.classList.remove(look);
  }, [solid]);

  useLayoutEffect(() => {
    const box = pill.current;
    if (!box) return;
    const edge = solid ? 0 : EDGE;
    const pillWidth = Math.ceil(box.offsetWidth);
    const width = pillWidth + 2 * edge;
    const height = Math.ceil(box.offsetHeight) + 2 * edge;
    let extra: BarExtra | null = null;
    if (below.current) {
      const tall = Math.ceil(below.current.offsetHeight) + MENU_GAP;
      const place = { height: tall, gap: MENU_GAP };
      if (bubble.current && tip) {
        const wide = bubble.current.offsetWidth;
        const left = Math.round(Math.max(TIP_INSET, Math.min(tip.at - wide / 2, pillWidth - wide - TIP_INSET)));
        bubble.current.style.left = `${left}px`;
        extra = { ...place, left: edge + left, width: wide, radius: TIP_RADIUS, overArea: false };
      } else {
        extra = { ...place, left: edge, width: pillWidth, radius: MENU_RADIUS, overArea: menuFit === "over-area" };
      }
    }
    const key = `${width}x${height}+${JSON.stringify(extra)}+${extra ? menuFit : ""}`;
    if (key === fitted.current) return;
    fitted.current = key;
    fitBar(width, height, extra)
      .then((layout) => {
        if (extra) setUp(layout.up);
        setShown(layout.shown);
        if (extra && !layout.shown && menuOpen) setMenuFit((fit) => (fit === "tall" ? "wide" : "over-area"));
      })
      .catch(() => {
      });
  });

  const drawn = phase !== null;
  useEffect(() => {
    if (!drawn) return;
    let cancelled = false;
    void document.fonts?.ready.then(() => {
      if (!cancelled) setFontsReady(true);
    });
    return () => {
      cancelled = true;
    };
  }, [drawn]);

  const closeMenu = useCallback(() => {
    setMenuFit("tall");
    setMenuOpen(false);
  }, []);

  if (!status) return null;

  function toggleMenu(event: MouseEvent) {
    if (event.detail === 0) setTyping(true);
    if (!menuOpen) setUp(inLowerHalf());
    setMenuFit("tall");
    setMenuOpen(!menuOpen);
  }

  function onPillMouseDown(event: MouseEvent) {
    hide();
    if (event.button !== 0) return;
    if ((event.target as HTMLElement).closest("button")) return;
    event.preventDefault();
    if (menuOpen) {
      closeMenu();
      return;
    }
    startDragging();
  }

  const recorded = recordedMs(status, now);
  const micLabel = micLost ? "Microphone disconnected" : status.microphone ? "Turn the microphone on" : "Mute the microphone";
  const systemOff = systemLost || status.system === true;
  const systemLabel = systemLost ? "System sound disconnected" : status.system ? "Turn the system sound on" : "Mute the system sound";
  const grip = { text: "Drag to move" };
  const stopKeys = hotkeys.recordStop;
  let tips: Record<string, { text: string; keys?: string }> = { grip };
  if (counting) {
    tips = { grip, start: { text: "Skip the countdown", keys: hotkeys.recordPause }, cancel: { text: "Cancel recording", keys: stopKeys } };
  } else if (status.phase !== "saving") {
    tips = {
      grip,
      microphone: { text: micLabel },
      system: { text: systemLabel },
      pause: { text: paused ? "Resume recording" : "Pause recording", keys: hotkeys.recordPause },
      more: { text: "More" },
      stop: { text: "Stop and save", keys: stopKeys },
    };
  }
  let body: ReactNode;
  if (counting) {
    body = (
      <>
        <CountdownRing left={left} total={total} tone="record" />
        <span className="bar-strong">Recording in</span>
        <Rolling value={left} label="Seconds left" />
        <span className="recordbar-gap" aria-hidden="true" />
        <button
          type="button"
          className="bar-main"
          data-tone="record"
          data-tip="start"
          onMouseDown={keepFocus}
          onClick={() => run(startNow)}
        >
          <span className="bar-main-dot" aria-hidden="true" />
          Start now
        </button>
        <button
          type="button"
          className="bar-tool recordbar-cancel"
          aria-label="Cancel recording"
          data-tip="cancel"
          onMouseDown={keepFocus}
          onClick={() => run(stopRecording)}
        >
          <CloseIcon size={16} />
        </button>
      </>
    );
  } else if (status.phase === "saving") {
    body = (
      <>
        <span className="recordbar-spinner" aria-hidden="true" />
        <span className="recordbar-note" role="status">
          Saving…
        </span>
      </>
    );
  } else {
    body = (
      <>
        <span className="bar-dot recordbar-dot" data-paused={paused ? "true" : "false"} aria-hidden="true" />
        <span className="bar-stack bar-strong" aria-hidden="true">
          <span data-shown={paused ? "false" : "true"}>Recording</span>
          <span data-shown={paused ? "true" : "false"}>Paused</span>
        </span>
        <span className="recordbar-time" role="timer" aria-label={paused ? "Paused" : "Recording"}>
          {formatClock(recorded)}
          {status.maxSeconds !== null && <span className="recordbar-limit"> / {formatClock(status.maxSeconds * 1000)}</span>}
        </span>
        <span className="bar-sep" aria-hidden="true" />
        {status.microphone !== null && (
          <>
            <span className="recordbar-meter" data-testid="recordbar-meter" data-off={micOn && !paused ? "false" : "true"} aria-hidden="true">
              {METER_STEPS.map((step) => (
                <i key={step} data-on={level >= step ? "true" : "false"} />
              ))}
            </span>
            <Tool
              label={micLabel}
              tip="microphone"
              className={micOn ? undefined : "recordbar-off"}
              pressed={micLost ? undefined : status.microphone}
              disabled={micLost}
              onClick={() => run(() => muteInput("microphone", !status.microphone))}
            >
              {micOn ? <MicIcon size={16} /> : <MicOffIcon size={16} />}
            </Tool>
          </>
        )}
        {status.system !== null && (status.microphone === null || systemLost) && (
          <Tool
            label={systemLabel}
            tip="system"
            className={systemOff ? "recordbar-off" : undefined}
            pressed={systemLost ? undefined : status.system}
            disabled={systemLost}
            onClick={() => run(() => muteInput("system", !status.system))}
          >
            {systemOff ? <SpeakerOffIcon size={16} /> : <SpeakerIcon size={16} />}
          </Tool>
        )}
        <button
          type="button"
          className="bar-tool bar-labelled recordbar-pause"
          aria-label={paused ? "Resume" : "Pause"}
          data-tip="pause"
          onMouseDown={keepFocus}
          onClick={() => run(() => pauseRecording(!paused))}
        >
          <span className="bar-stack" aria-hidden="true">
            <span data-shown={paused ? "false" : "true"}>
              <PauseIcon size={14} />
            </span>
            <span data-shown={paused ? "true" : "false"}>
              <PlayIcon size={14} />
            </span>
          </span>
          <span className="bar-stack" aria-hidden="true">
            <span data-shown={paused ? "false" : "true"}>Pause</span>
            <span data-shown={paused ? "true" : "false"}>Resume</span>
          </span>
        </button>
        <Tool label="More" tip="more" className="recordbar-more" expanded={menuOpen} onClick={toggleMenu}>
          <MoreIcon size={16} />
        </Tool>
        <button
          type="button"
          className="bar-main recordbar-stop"
          data-tone="record"
          aria-label="Stop"
          data-tip="stop"
          onMouseDown={keepFocus}
          onClick={() => run(stopRecording)}
        >
          <span className="bar-main-square" aria-hidden="true" />
          Stop
        </button>
      </>
    );
  }

  const shownTip = !menuOpen && tip ? tips[tip.id] : undefined;
  const extra = menuOpen ? (
    <div ref={below} className="recordbar-below" data-shown={shown ? "true" : "false"}>
      <Menu status={status} recorded={recorded} wide={menuFit !== "tall"} away={away} onDone={closeMenu} />
    </div>
  ) : (
    shownTip && (
      <div ref={below} className="recordbar-below recordbar-tip-row" data-shown={shown ? "true" : "false"}>
        <div ref={bubble} className="recordbar-tip" role="tooltip">
          {shownTip.text}
          {shownTip.keys && <kbd>{shownTip.keys}</kbd>}
        </div>
      </div>
    )
  );
  return (
    <main
      className="recordbar"
      data-testid="recordbar"
      data-up={up ? "true" : "false"}
      data-solid={solid ? "true" : "false"}
      onContextMenu={(event) => event.preventDefault()}
      onMouseMove={stayed}
      onMouseOver={(event) => {
        entered();
        follow(event);
      }}
      onMouseLeave={() => {
        exited();
        leave();
      }}
      onKeyDown={() => setTyping(true)}
    >
      {up && extra}
      <div
        ref={pill}
        className="bar-pill recordbar-pill"
        data-phase={status.phase}
        data-paused={paused ? "true" : "false"}
        onMouseDown={onPillMouseDown}
      >
        <span className="recordbar-grip" data-tip="grip" aria-hidden="true">
          <GripIcon size={14} />
        </span>
        {body}
      </div>
      {!up && extra}
    </main>
  );
}

export default RecordBar;
