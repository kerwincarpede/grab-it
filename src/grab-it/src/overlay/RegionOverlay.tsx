import {
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
} from "react";
import { flushSync } from "react-dom";
import {
  cancelOverlay,
  confirmElsewhere,
  chooseOverlay,
  rememberSetupSpot,
  finishOverlay,
  holdOverlay,
  imageType,
  isInstantOverlay,
  isWindowsOverlay,
  onCaptureKept,
  onOverlayRevealed,
  onOverlayChoice,
  onOverlayConfirm,
  onOverlayHold,
  onOverlayStart,
  openScrollDocs,
  overlayHeldElsewhere,
  overlayImage,
  overlayInfo,
  overlayOpaque,
  overlayReady,
  rememberScrollByHand,
  setupLevel,
  showOverlayToolbar,
  startSetupLevel,
  stopSetupLevel,
  type OverlayChoice,
  type OverlayInfo,
  type OverlayIntent,
  type OverlayWindow,
  type Selection,
} from "./api";
import {
  advanceDrag,
  arrowDelta,
  clampedDelta,
  contains,
  cutoutPath,
  distanceTo,
  hintTop,
  dragBox,
  frameParts,
  fromImagePixels,
  handlePoint,
  holeCorners,
  HANDLES,
  imageSize,
  keptIn,
  isDrag,
  isFlatDrag,
  labelPlacement,
  labelTransform,
  monitorToCss,
  moveTo,
  nudgeBox,
  resizeBox,
  showingPoint,
  snapToImage,
  clipToView,
  stretch,
  surround,
  topmostAt,
  translate,
  withRatio,
  withSize,
  type Box,
  type Drag,
  type Handle,
  type LabelPlacement,
  type Point,
  type Size,
} from "./geometry";
import Loupe from "./Loupe";
import { benchMark, benchSwitch, runBench, setupBench } from "./bench";
import RecordSetup, { ChipMenu, RecordOptionsFields } from "./RecordSetup";
import ScrollGuide from "./ScrollGuide";
import { guideBox, nextGuideSpot, showsGuide, type GuideRoom, type GuideSpot } from "./guidePlace";
import { startLabelY } from "./scrollStart";
import { useAccessibility } from "./useAccessibility";
import { nextCountdown } from "./recordOptions";
import { ChooserToolbar, Fold, SizeFields } from "./ChooserToolbar";
import { pressWithoutFocus } from "./pressButton";
import { EMPTY_TRAIL, movedTo, pointedAt, reachedToolbar } from "./pointerRest";
import { RATIOS, TIMER_KEY, TIMER_STEPS, TOOLS, toolbarLayout, type RatioId, type Tool } from "./chooser";
import { SOURCES, useRecordingOptions } from "./recordSources";
import { recordsMicrophone, type RecordingSource } from "../settings/api";
import { effectiveHotkeys, type BindingLabels } from "../app/api";
import { isMacPlatform } from "../settings/accelerator";
import "./overlay.css";

interface PickableWindow {
  window: OverlayWindow;
  box: Box;
}

const SIZE_LABEL: Size = { width: 130, height: 30 };
const TITLE_LABEL: Size = { width: 320, height: 30 };

const HINTS: Record<OverlayIntent, string> = {
  capture: "Drag a region, click a window, or click the desktop for the whole display. Esc cancels.",
  text: "Drag over the text to copy it. Esc cancels.",
  color: "Click to copy the colour under the cursor. Esc cancels.",
  scroll: "Drag an area or click a window, then press Enter to start scrolling. Esc cancels.",
  record: "Drag to choose the area to record, or click a window. Esc cancels.",
};
const NO_WINDOWS_HINT = "Drag a region, or click for the whole display. Esc cancels.";
const RECORD_HINTS: Record<RecordingSource, { open: string; held: string }> = {
  region: {
    open: "Drag to choose the area to record, or click a window.",
    held: "Drag the handles to adjust, then press Record.",
  },
  window: { open: "Click a window to record it.", held: "Press Record to start, or click another window." },
  screen: { open: "Click this display to record it.", held: "Press Record to record this display." },
};
const WINDOW_HINT = "Click a window to capture it. Esc cancels.";
const SIZE_CHIP: Size = { width: 300, height: 46 };
const SETUP_HALF = 23;
const SETUP_MARGIN = 8;
const SETUP_HINT_GAP = 10;
const HINT_HEIGHT = 50;
export const HINT_FADE_MS = 2000;
export const HINT_NEAR = 120;
const SETUP_EDGE = 40;
const SCROLL_GUIDE_HEIGHT = 110;
const SCROLL_GUIDE_WIDTH = 440;
const SCROLL_GUIDE_BOTTOM = 24;
const SCROLL_GUIDE_TOP_GAP = 8;
const SCROLL_START_INSET = 16;
const WINDOW_RADIUS = 10;

const TOOLBAR_ROOM = 58;
const TOOLBAR_BOTTOM = 12;
const RECORD_ROOM = 434;

const MIC_LEVEL_MS = 80;

let setupStarts = 0;
const HANDLE_REACH = 8;
const PAGE_ID = Math.random().toString(36).slice(2);

const CONFIRM_LABELS: Record<OverlayIntent, string> = {
  capture: "Capture",
  text: "Copy text",
  color: "Copy colour",
  record: "Record",
  scroll: "Start scrolling",
};

const MAIN_USES: Record<OverlayIntent, string> = {
  capture: "Captures the selection.",
  text: "Reads the text in the selection and copies it.",
  color: "Copies the colour of the pixel under the pointer.",
  record: "Starts recording.",
  scroll: "Starts the scrolling capture.",
};

const FIRST_STEPS: Record<OverlayIntent | "window", string> = {
  capture: "Drag an area or click a window first.",
  window: "Point at a window first.",
  text: "Drag over the text first.",
  color: "Point at a colour first.",
  record: "Drag an area or click a window first.",
  scroll: "Drag an area or click a window first.",
};


interface Grab {
  handle: Handle | "move";
  from: Point;
  box: Box;
}

function isField(target: EventTarget | null): boolean {
  return target instanceof HTMLInputElement;
}

function toolIntent(tool: Tool): OverlayIntent {
  return tool === "text" || tool === "color" || tool === "record" || tool === "scroll" ? tool : "capture";
}

function toolOf(choice: OverlayChoice): Tool {
  if (choice.intent !== "capture") return choice.intent;
  return choice.mode === "window" ? "window" : "region";
}

function isTimed(tool: Tool): boolean {
  return toolIntent(tool) === "capture";
}

function digitOf(event: KeyboardEvent): number | null {
  const match = /^(?:Digit|Numpad)([1-9])$/.exec(event.code) ?? /^([1-9])$/.exec(event.key);
  return match ? Number(match[1]) : null;
}

type MouseEvent = Pick<
  globalThis.MouseEvent,
  "button" | "clientX" | "clientY" | "shiftKey" | "target" | "timeStamp"
>;

function viewport(): Size {
  return { width: window.innerWidth, height: window.innerHeight };
}

function pointOf(event: MouseEvent): Point {
  return { x: event.clientX, y: event.clientY };
}

function toImageUrl(bytes: ArrayBuffer): string | null {
  if (typeof URL.createObjectURL !== "function") return null;
  return URL.createObjectURL(new Blob([bytes], { type: imageType(bytes) }));
}

const CORNERS = ["top-left", "top-right", "bottom-left", "bottom-right"] as const;

interface SelectionFrameProps {
  box: Box;
  label?: string;
  placement: LabelPlacement;
  handles?: boolean;
}

function SelectionFrame({ box, label, placement, handles = false }: SelectionFrameProps) {
  const { edges, ticks } = frameParts(box);
  return (
    <div className="overlay-frame" data-testid="overlay-selection">
      {edges.map((edge, at) => (
        <span key={at} className="overlay-frame-edge" style={{ transform: stretch(edge) }} />
      ))}
      {ticks.map((tick, at) => (
        <span
          key={at}
          className="overlay-frame-tick"
          data-corner={CORNERS[at]}
          style={{ transform: moveTo(tick), width: tick.width, height: tick.height }}
        />
      ))}
      {handles &&
        HANDLES.map((handle) => (
          <span
            key={handle}
            className="overlay-handle"
            data-handle={handle}
            data-testid={`overlay-handle-${handle}`}
            style={{ transform: `${moveTo(handlePoint(box, handle))} translate(-50%, -50%)` }}
          />
        ))}
      {label !== undefined && (
        <span
          className="overlay-label"
          data-testid="overlay-size"
          style={{ transform: labelTransform(box, placement) }}
        >
          {label}
        </span>
      )}
    </div>
  );
}

const SIZE_CHIP_ROOM = 34;

function sizeChipTransform(box: Box, view: Size): string {
  const bottom = box.y + box.height;
  return bottom + SIZE_CHIP_ROOM > view.height
    ? `translate3d(${box.x + 8}px, ${bottom - 8}px, 0) translate(0, -100%)`
    : `translate3d(${box.x}px, ${bottom + 6}px, 0)`;
}

function SizeChip({
  size,
  ratio,
  transform,
  up,
  onRatio,
}: {
  size: Size;
  ratio: RatioId;
  transform: string;
  up: boolean;
  onRatio: (ratio: RatioId) => void;
}) {
  const current = RATIOS.find((each) => each.id === ratio) ?? RATIOS[0];
  return (
    <div
      className="overlay-size-chip"
      data-testid="overlay-size-panel"
      data-chip="true"
      style={{ transform }}
      onMouseDown={(event) => {
        if ((event.target as HTMLElement).closest("button")) event.preventDefault();
      }}
    >
      <span data-testid="overlay-size">
        {size.width} × {size.height} px
      </span>
      <ChipMenu
        title="Aspect ratio"
        up={up}
        checks
        label={current.label}
        tip={{ name: "Aspect ratio", use: "Keeps the selection at a shape, or Free for any." }}
        options={RATIOS.map(({ id, label }) => ({
          key: id,
          title: label,
          selected: id === ratio,
          onPick: () => onRatio(id),
        }))}
      />
    </div>
  );
}

interface SizePanelProps {
  size: Size;
  ratio: RatioId;
  transform: string;
  onSize: (size: Size) => void;
  onRatio: (ratio: RatioId) => void;
}

function SizePanel({ size, ratio, transform, onSize, onRatio }: SizePanelProps) {
  return (
    <div
      className="overlay-size-panel"
      data-testid="overlay-size-panel"
      data-chip="true"
      style={{ transform }}
      onMouseDown={(event) => {
        if ((event.target as HTMLElement).closest("button")) pressWithoutFocus(event);
      }}
    >
      <div className="overlay-size-row">
        <SizeFields size={size} ratio={ratio} folded={false} up={false} onSize={onSize} onRatio={onRatio} />
      </div>
    </div>
  );
}

function savedText(kind: Selection["kind"], copied: boolean): string {
  if (kind === "screen") return copied ? "Copied every screen · Saved" : "Saved every screen";
  if (kind === "window") return copied ? "Copied the window · Saved" : "Saved the window";
  return copied ? "Copied · Saved to Library" : "Saved to Library";
}

function RegionOverlay() {
  const [info, setInfo] = useState<OverlayInfo | null>(null);
  const [imageUrl, setImageUrl] = useState<string | null>(null);
  const [image, setImage] = useState<HTMLImageElement | null>(null);
  const [imagePainted, setImagePainted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [pointer, setPointer] = useState<Point | null>(null);
  const trail = useRef(EMPTY_TRAIL);
  const [square, setSquare] = useState(false);
  const [moving, setMoving] = useState(false);
  const [revealed, setRevealed] = useState(false);
  const [, resized] = useReducer((count: number) => count + 1, 0);
  const done = useRef(false);
  const [toolbarShown, setToolbarShown] = useState(false);
  const [doneText, setDoneText] = useState<string | null>(null);
  const awaitingSave = useRef<Selection["kind"] | null>(null);
  const [micLevel, setMicLevel] = useState<number | null>(null);
  const [overBar, setOverBar] = useState(false);
  const reported = useRef(false);
  const madeOpaque = useRef(false);
  const [tool, setTool] = useState<Tool>("region");
  const [timer, setTimer] = useState(0);
  const [scrollByHand, setScrollByHand] = useState(false);
  const guideWrap = useRef<HTMLDivElement>(null);
  const [guideSize, setGuideSize] = useState<Size | null>(null);
  const [guideSpot, setGuideSpot] = useState<GuideSpot>("bottom");
  const [guideInUse, setGuideInUse] = useState(false);
  const [guideOpen, setGuideOpen] = useState(false);
  const [pointerOn, setPointerOn] = useState<boolean | null>(null);
  const [heldElsewhere, setHeldElsewhere] = useState(false);
  const toldHeld = useRef<string | null>(null);
  const toolbar = useRef<HTMLDivElement>(null);
  const [hotkeys, setHotkeys] = useState<BindingLabels>({});
  const colourText = useRef<HTMLSpanElement>(null);
  const colourSwatch = useRef<HTMLSpanElement>(null);
  const showColour = useCallback((hex: string | null) => {
    const text = colourText.current;
    const swatch = colourSwatch.current;
    if (text) text.textContent = hex ?? "—";
    if (swatch) swatch.style.backgroundColor = hex ?? "transparent";
  }, []);
  const [picked, setPicked] = useState<Box | null | undefined>(undefined);
  const [grab, setGrab] = useState<Grab | null>(null);
  const [byKeys, setByKeys] = useState(false);
  const [ratio, setRatio] = useState<RatioId>("free");
  const sizePanel = useRef<HTMLDivElement>(null);
  const setup = useRef<HTMLDivElement>(null);
  const [windowPick, setWindowPick] = useState<PickableWindow | null>(null);
  const [screenPick, setScreenPick] = useState<boolean | undefined>(undefined);
  const [setupAt, setSetupAt] = useState<Point | null>(null);
  const [setupWidth, setSetupWidth] = useState(0);
  const [gripping, setGripping] = useState<{ from: Point; centre: Point } | null>(null);

  const follow = useEffectEvent((choice: OverlayChoice) => {
    setTool(toolOf(choice));
    setTimer(TIMER_STEPS.includes(choice.delaySeconds) ? choice.delaySeconds : 0);
    if (typeof choice.scrollByHand === "boolean") setScrollByHand(choice.scrollByHand);
    setDrag(null);
  });

  useEffect(() => {
    let cancelled = false;
    let started = false;
    let url: string | null = null;
    let unlisten: (() => void) | null = null;

    function start() {
      benchMark("start");
      overlayInfo()
        .then((loaded) => {
          if (cancelled || started || !loaded) return;
          started = true;
          benchMark("info");
          setInfo(loaded);
          setScrollByHand(loaded.scrollByHand === true);
          setHeldElsewhere(loaded.heldElsewhere === true);
          if (loaded.allInOne && loaded.choice) follow(loaded.choice);
          return overlayImage().then((bytes) => {
            benchMark("bytes");
            if (cancelled) return;
            url = toImageUrl(bytes);
            setImageUrl(url);
          });
        })
        .catch((err: unknown) => {
          if (!cancelled) setError(String(err));
        });
    }

    onOverlayStart(start)
      .then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch(() => {
      })
      .finally(start);
    return () => {
      cancelled = true;
      unlisten?.();
      if (url) URL.revokeObjectURL(url);
    };
  }, []);

  const loadsHotkeys = info?.allInOne === true || toolbarShown;
  useEffect(() => {
    if (!loadsHotkeys) return;
    let cancelled = false;
    effectiveHotkeys()
      .then((labels) => {
        if (!cancelled) setHotkeys(labels ?? {});
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
    };
  }, [loadsHotkeys]);

  useEffect(() => {
    window.addEventListener("resize", resized);
    return () => window.removeEventListener("resize", resized);
  }, []);

  const instant = isInstantOverlay();
  const windows = isWindowsOverlay();
  const [hasRevealListener, setHasRevealListener] = useState<boolean | null>(null);
  useEffect(() => {
    if (!windows) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    onOverlayRevealed(() => setRevealed(true)).then((stop) => {
      if (cancelled) stop();
      else {
        unlisten = stop;
        setHasRevealListener(true);
      }
    }).catch(() => {
      if (!cancelled) setHasRevealListener(false);
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [windows]);
  const readyToShow =
    (info !== null && (image !== null || instant || windows)) || error !== null;
  useEffect(() => {
    if (!readyToShow || reported.current || (windows && hasRevealListener === null)) return;
    reported.current = true;
    overlayReady()
      .catch(() => {})
      .finally(() => {
        if (!hasRevealListener) setRevealed(true);
      });
  }, [hasRevealListener, readyToShow, windows]);
  const shown = revealed || (instant && info !== null);

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") {
        if (done.current) return;
        event.preventDefault();
        const target = event.target;
        if (target instanceof HTMLElement && target.closest('[data-testid="overlay-toolbar"]')) {
          target.blur();
          return;
        }
        done.current = true;
        void cancelOverlay();
      } else if (event.key === "Shift") {
        setSquare(true);
      } else if ((event.code === "Space" || event.key === " ") && !isField(event.target) && !(event.target instanceof HTMLButtonElement)) {
        event.preventDefault();
        setMoving(true);
      }
    }
    function onKeyUp(event: KeyboardEvent) {
      if (event.key === "Shift") setSquare(false);
      else if (event.code === "Space" || event.key === " ") setMoving(false);
    }
    const focusFollowsPointer = isInstantOverlay();
    function onBlur() {
      setSquare(false);
      setMoving(false);
      setGrab(null);
      setPointer(null);
      if (focusFollowsPointer) setPointerOn(false);
      trail.current = EMPTY_TRAIL;
    }
    function onFocus() {
      if (focusFollowsPointer) setPointerOn(true);
    }
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("focus", onFocus);
    };
  }, []);

  const { width: viewWidth, height: viewHeight } = viewport();
  const view = useMemo(() => ({ width: viewWidth, height: viewHeight }), [viewWidth, viewHeight]);

  useEffect(() => {
    if (!instant || !imagePainted || error !== null || madeOpaque.current) return;
    let second: number | null = null;
    const first = requestAnimationFrame(() => {
      if (done.current) return;
      second = requestAnimationFrame(() => {
        if (done.current) return;
        madeOpaque.current = true;
        overlayOpaque().catch(() => {});
      });
    });
    return () => {
      cancelAnimationFrame(first);
      if (second !== null) cancelAnimationFrame(second);
    };
  }, [error, imagePainted, instant]);

  const root = useRef<HTMLDivElement>(null);
  const benched = useRef(false);
  useEffect(() => {
    if (!image || benched.current || !root.current) return;
    benched.current = true;
    const target = root.current;
    void setupBench().then((on) => {
      if (!on) return;
      requestAnimationFrame(() => {
        benchMark("painted");
        void runBench(target);
      });
    });
  }, [image]);

  const allInOne = info?.allInOne === true || toolbarShown;
  const intent = allInOne ? toolIntent(tool) : (info?.intent ?? "capture");
  const accessibility = useAccessibility(intent === "scroll");
  const scrollManual = scrollByHand || accessibility === false;

  function chooseWhoScrolls(byHand: boolean) {
    setScrollByHand(byHand);
    share(tool, timer, byHand);
    rememberScrollByHand(byHand).catch(() => {
    });
  }
  const recording = useRecordingOptions(intent === "record", allInOne);
  const source: RecordingSource | null =
    intent === "record" ? (recording.recording?.source ?? "region") : null;
  const windowMode =
    (intent === "capture" && (allInOne ? tool === "window" : info?.mode === "window")) ||
    source === "window";
  const screenSource = source === "screen";
  const picksArea = intent === "capture" || intent === "record" || intent === "scroll";
  const canDrag = intent === "text" || (picksArea && !windowMode && !screenSource);
  const canPickWindow = picksArea && !screenSource;
  const regionCapture =
    intent === "capture" && info !== null && (!info.allInOne || info.regionShortcut) && !windowMode;
  const [hintGone, setHintGone] = useState(false);
  const hint = useRef<HTMLDivElement>(null);
  const hintRect = useRef<Box | null>(null);
  const fadesHint = regionCapture && !hintGone;
  useEffect(() => {
    if (!fadesHint || !shown) return;
    const timer = window.setTimeout(() => setHintGone(true), HINT_FADE_MS);
    return () => window.clearTimeout(timer);
  }, [fadesHint, shown]);

  const pickable = useMemo<PickableWindow[]>(() => {
    if (!info) return [];
    const monitor = { width: info.monitorWidth, height: info.monitorHeight };
    const size = { width: view.width, height: view.height };
    return info.windows.map((win) => ({ window: win, box: monitorToCss(win, monitor, size) }));
  }, [info, view.width, view.height]);

  const imageWidth = image?.naturalWidth || info?.imageWidth || 0;
  const scale = imageWidth > 0 && view.width > 0 ? imageWidth / view.width : 1;

  const imageBounds: Size = {
    width: imageWidth || view.width,
    height: image?.naturalHeight || Math.round(view.height * scale),
  };

  const adjustable = (allInOne || intent === "record" || byKeys) && canDrag;
  const ratioValue = adjustable ? (RATIOS.find((each) => each.id === ratio)?.value ?? null) : null;
  const preset = allInOne && info?.lastRegion ? fromImagePixels(info.lastRegion, scale) : null;
  const fullView: Box = { x: 0, y: 0, width: view.width, height: view.height };
  const screenPicked = screenPick ?? info?.pointerHere !== false;
  const held =
    source === "screen"
      ? screenPicked
        ? fullView
        : null
      : source === "window"
        ? (windowPick?.box ?? null)
        : adjustable
          ? picked === undefined
            ? preset
            : picked
          : null;

  const heldKey = held
    ? [
        Math.floor(held.x * scale),
        Math.floor(held.y * scale),
        Math.ceil((held.x + held.width) * scale),
        Math.ceil((held.y + held.height) * scale),
      ].join(",")
    : null;
  const reportsHold = allInOne && grab === null;
  useEffect(() => {
    if (!reportsHold || heldKey === toldHeld.current) return;
    toldHeld.current = heldKey;
    holdOverlay(heldKey !== null).catch(() => {
    });
  }, [heldKey, reportsHold]);

  const selection = drag && canDrag ? dragBox(drag, square, view, ratioValue) : null;
  const dragging = selection !== null && isDrag(selection);
  const grabbing = grab !== null && held !== null;
  const active = dragging || grabbing;
  const framed = dragging ? selection : held;
  const hovered =
    canPickWindow && !dragging && !held && pointer ? topmostAt(pickable, pointer) : undefined;
  const windowAreaAt = (point: Point): Box | null => {
    const under = topmostAt(pickable, point);
    const clipped = under ? clipToView(under.box, view) : null;
    return clipped && snapToImage(clipped, scale);
  };
  const swapsWindow = (intent === "record" || intent === "scroll") && adjustable && held !== null;
  const offered =
    swapsWindow && !drag && !grab && !overBar && pointer && distanceTo(held, pointer) > HANDLE_REACH
      ? windowAreaAt(pointer)
      : null;
  const overDesktop =
    regionCapture && canPickWindow && pointer !== null && !hovered && !framed && !drag && !overBar;
  const highlight = framed ?? hovered?.box ?? null;
  const dimPath = windows && highlight ? cutoutPath(highlight, view, framed ? 0 : WINDOW_RADIUS) : undefined;

  function cancel() {
    if (done.current) return;
    done.current = true;
    void cancelOverlay();
  }

  function openDocs() {
    if (done.current) return;
    done.current = true;
    openScrollDocs().catch(() => cancelOverlay());
  }

  function toolbarChoice(mode: OverlayChoice["mode"]): OverlayChoice {
    return {
      intent,
      mode,
      delaySeconds: isTimed(tool) ? timer : 0,
      ...(intent === "scroll" ? { scrollByHand: scrollManual } : {}),
    };
  }

  function share(nextTool: Tool, seconds: number, byHand: boolean = scrollByHand) {
    const choice: OverlayChoice = {
      intent: toolIntent(nextTool),
      mode: nextTool === "window" ? "window" : "region",
      delaySeconds: seconds,
      scrollByHand: byHand,
    };
    chooseOverlay(choice).catch(() => {
    });
  }

  function finish(picked: Selection) {
    if (done.current) return;
    done.current = true;
    const mode =
      picked.kind === "screen" ? "screen" : windowMode && intent !== "record" ? "window" : "region";
    if (ticks()) {
      if (intent === "capture") awaitingSave.current = picked.kind;
      else setDoneText(tickText());
    }
    finishOverlay(picked, allInOne ? toolbarChoice(mode) : undefined).catch((err: unknown) => {
      done.current = false;
      awaitingSave.current = null;
      setDoneText(null);
      setError(String(err));
    });
  }

  function ticks(): boolean {
    return allInOne && info?.toolbarTick === true && !(intent === "capture" && timer > 0);
  }

  function tickText(): string | null {
    if (intent === "color") return `Copied ${colourText.current?.textContent ?? ""}`.trim();
    return intent === "text" ? "Reading the text to copy" : null;
  }

  function chooseTool(chosen: Tool) {
    const next: Tool = chosen === "record" && tool === "record" ? (source === "window" ? "window" : "region") : chosen;
    if (next === "screen") {
      finish({ kind: "screen" });
      return;
    }
    setTool(next);
    setDrag(null);
    share(next, timer);
    setGrab(null);
  }

  function confirmHeld() {
    if (!held || !isDrag(held)) return;
    finish({
      kind: "region",
      rect: held,
      viewportWidth: view.width,
      ...(source === "window" && windowPick ? { windowId: windowPick.window.id } : {}),
    });
  }

  const pointsAtWindow = intent === "capture" && windowMode;
  const ready =
    intent === "color"
      ? pointer !== null
      : pointsAtWindow
        ? hovered !== undefined
        : held !== null && isDrag(held);

  function confirmMain() {
    if (intent === "color") {
      if (pointer) finish({ kind: "point", x: pointer.x, y: pointer.y, viewportWidth: view.width });
      return;
    }
    if (pointsAtWindow) {
      if (hovered) finish({ kind: "window", id: hovered.window.id });
      return;
    }
    confirmHeld();
  }

  function applySize(size: Size) {
    if (!held) return;
    setRatio("free");
    const corner = { x: Math.round(held.x * scale), y: Math.round(held.y * scale) };
    const image = { width: Math.round(view.width * scale), height: Math.round(view.height * scale) };
    const pixels = withSize({ ...corner, width: 0, height: 0 }, size, image);
    setPicked(fromImagePixels(pixels, scale));
  }

  function chooseRatio(next: RatioId) {
    setRatio(next);
    const value = RATIOS.find((each) => each.id === next)?.value;
    if (held && value) setPicked(snapToImage(withRatio(held, value, view), scale));
  }

  function chooseSource(next: RecordingSource) {
    const current = recording.recording;
    setDrag(null);
    setGrab(null);
    if (current && current.source !== next) recording.save({ ...current, source: next });
  }

  function stepCountdown() {
    const current = recording.recording;
    if (current) recording.save({ ...current, countdown: nextCountdown(current.countdown) });
  }

  function stepTimer() {
    if (intent === "record") {
      stepCountdown();
      return;
    }
    if (!isTimed(tool)) return;
    const seconds = TIMER_STEPS[(TIMER_STEPS.indexOf(timer) + 1) % TIMER_STEPS.length];
    setTimer(seconds);
    share(tool, seconds);
  }

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    onOverlayChoice((choice) => follow(choice))
      .then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    onOverlayHold(() => {
      overlayHeldElsewhere()
        .then((elsewhere) => {
          if (!cancelled) setHeldElsewhere(elsewhere);
        })
        .catch(() => {
        });
    })
      .then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const confirmHere = useEffectEvent(() => {
    if (held) confirmHeld();
    else if (allInOne && ready) confirmMain();
  });
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    onCaptureKept((copied) => {
      const kind = awaitingSave.current;
      awaitingSave.current = null;
      if (kind) setDoneText(savedText(kind, copied));
    })
      .then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    onOverlayConfirm(() => {
      overlayHeldElsewhere()
        .then((elsewhere) => {
          if (!cancelled && !elsewhere) confirmHere();
        })
        .catch(() => {
        });
    })
      .then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  function holdWindow(chosen: PickableWindow | undefined) {
    const clipped = chosen ? clipToView(chosen.box, view) : null;
    setWindowPick(chosen && clipped ? { window: chosen.window, box: snapToImage(clipped, scale) } : null);
  }

  function stepWindow(step: number): boolean {
    const showing = pickable.flatMap((each) => {
      const point = showingPoint(pickable, each, view);
      return point ? [{ ...each, point }] : [];
    });
    if (showing.length === 0) return false;
    const chosen = source === "window" ? windowPick?.window.id : hovered?.window.id;
    const at = showing.findIndex((each) => each.window.id === chosen);
    const next = at < 0 ? (step > 0 ? 0 : showing.length - 1) : (at + step + showing.length) % showing.length;
    if (source === "window") {
      holdWindow(showing[next]);
    } else {
      setOverBar(false);
      setPointer(showing[next].point);
    }
    return true;
  }

  function firstArea(): Box {
    const middle = { x: view.width / 4, y: view.height / 4, width: view.width / 2, height: view.height / 2 };
    return snapToImage(ratioValue ? withRatio(middle, ratioValue, view) : middle, scale);
  }

  function chooseWithArrows(event: KeyboardEvent): boolean {
    const target = event.target;
    const elsewhere =
      event.defaultPrevented ||
      event.ctrlKey ||
      event.metaKey ||
      (target instanceof HTMLElement && target.closest('input, [role="toolbar"], [role="menu"], [role="radiogroup"]'));
    if (!info || elsewhere || drag || grab) return false;
    const delta = arrowDelta(event.key, event.shiftKey);
    if (!delta) return false;
    if (windowMode) {
      const stepped = stepWindow(delta.x + delta.y > 0 ? 1 : -1);
      if (stepped) event.preventDefault();
      return stepped;
    }
    if (!canDrag) return false;
    event.preventDefault();
    if (!held) {
      setByKeys(true);
      setPicked(firstArea());
      return true;
    }
    setPicked(nudgeBox(held, delta, { scale, image: imageBounds, resize: event.altKey, ratio: ratioValue }));
    return true;
  }

  const onToolKey = useEffectEvent((event: KeyboardEvent) => {
    if (chooseWithArrows(event)) return;
    if (
      event.key === "Tab" &&
      !allInOne &&
      info?.intent === "capture" &&
      info.mode === "region" &&
      info.listsWindows &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    ) {
      event.preventDefault();
      setTool("region");
      setToolbarShown(true);
      showOverlayToolbar().catch(() => {
      });
      return;
    }
    const recordKeys = intent === "record";
    if (!(allInOne || adjustable || recordKeys || pointsAtWindow) || event.ctrlKey || event.metaKey || event.altKey || event.repeat) {
      return;
    }
    if (isField(event.target)) return;
    if (event.key === "Enter") {
      if (event.target instanceof HTMLButtonElement) return;
      if (held) {
        event.preventDefault();
        confirmHeld();
      } else if ((allInOne || pointsAtWindow) && ready) {
        event.preventDefault();
        confirmMain();
      } else if (!drag && (allInOne || recordKeys)) {
        event.preventDefault();
        confirmElsewhere().catch(() => {
        });
      }
      return;
    }
    if (recordKeys && !allInOne) {
      const digit = digitOf(event);
      if (digit === null || digit > SOURCES.length) return;
      event.preventDefault();
      chooseSource(SOURCES[digit - 1].source);
      return;
    }
    if (!allInOne) return;
    const digit = digitOf(event);
    if (digit === null || digit > TIMER_KEY) return;
    event.preventDefault();
    if (intent === "record" && digit <= SOURCES.length) chooseSource(SOURCES[digit - 1].source);
    else if (digit === TIMER_KEY) stepTimer();
    else chooseTool(TOOLS[digit - 1].tool);
  });
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => onToolKey(event);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  function onToolbar(event: MouseEvent): boolean {
    const target = event.target as Node;
    return (
      (toolbar.current?.contains(target) ?? false) ||
      (sizePanel.current?.contains(target) ?? false) ||
      (setup.current?.contains(target) ?? false) ||
      (guideWrap.current?.contains(target) ?? false)
    );
  }

  function onMouseDown(event: MouseEvent) {
    setPointerOn(true);
    if (event.button !== 0 || onToolbar(event)) return;
    const point = pointOf(event);
    setPointer(point);
    setSquare(event.shiftKey);
    if (source === "window" || source === "screen") return;
    if (held) {
      const handle = (event.target as HTMLElement).dataset?.handle as Handle | undefined;
      if (handle || contains(held, point)) {
        setGrab({ handle: handle ?? "move", from: point, box: held });
        return;
      }
    }
    setDrag({ anchor: point, head: point });
  }

  function grabbed(current: Grab, point: Point, shift: boolean): Box {
    const delta = { x: point.x - current.from.x, y: point.y - current.from.y };
    if (delta.x === 0 && delta.y === 0) return current.box;
    if (current.handle === "move") {
      const clamped = clampedDelta(current.box, delta, view);
      const whole = (value: number) => Math.trunc(value * scale) / scale;
      return translate(current.box, { x: whole(clamped.x), y: whole(clamped.y) });
    }
    return resizeBox(current.box, current.handle, delta, {
      bounds: view,
      ratio: shift ? 1 : ratioValue,
    });
  }

  function onMouseMove(event: MouseEvent) {
    if (!drag && !grab && !gripping && onToolbar(event)) {
      setPointerOn(true);
      setOverBar(true);
      trail.current = reachedToolbar(trail.current, event.timeStamp);
      const target = pointedAt(trail.current);
      if (target) setPointer(target);
      return;
    }
    const point = pointOf(event);
    trail.current = movedTo(trail.current, point, event.timeStamp);
    let hideHint = false;
    if (fadesHint && hintRect.current) {
      if (distanceTo(hintRect.current, point) <= HINT_NEAR) hideHint = true;
    }
    const follow = () => {
      setPointerOn(true);
      setOverBar(false);
      if (hideHint) setHintGone(true);
      if (gripping) setSetupAt(gripped(gripping, point));
      if (grab) setPicked(grabbed(grab, point, event.shiftKey));
      if (drag) {
        const options = { move: moving, square: event.shiftKey, bounds: view, ratio: ratioValue };
        setDrag(advanceDrag(drag, pointer ?? point, point, options));
      }
      setPointer(point);
      setSquare(event.shiftKey);
    };
    if (benchSwitch("lazy")) follow();
    else flushSync(follow);
  }

  function onMouseLeave() {
    if (drag || grab || gripping) return;
    setPointer(null);
    setPointerOn(false);
    trail.current = EMPTY_TRAIL;
  }

  function onMouseUp(event: MouseEvent) {
    if (event.button !== 0) return;
    if (gripping) {
      const centre = keptIn(gripped(gripping, pointOf(event)), { width: setupWidth, height: 2 * SETUP_HALF }, view, SETUP_MARGIN);
      setSetupAt(centre);
      setGripping(null);
      rememberSetupSpot(centre).catch(() => {
      });
      return;
    }
    if ((source === "window" || source === "screen") && onToolbar(event)) return;
    if (source === "window") {
      setDrag(null);
      holdWindow(topmostAt(pickable, pointOf(event)));
      return;
    }
    if (source === "screen") {
      setDrag(null);
      setScreenPick(true);
      return;
    }
    if (grab) {
      setPicked(grabbed(grab, pointOf(event), event.shiftKey));
      setGrab(null);
      return;
    }
    if (!drag) return;
    const end = pointOf(event);
    const options = { move: moving, square: event.shiftKey, bounds: view, ratio: ratioValue };
    const box = dragBox(
      advanceDrag(drag, pointer ?? end, end, options),
      event.shiftKey,
      view,
      ratioValue,
    );
    setDrag(null);
    if (intent === "color") {
      finish({ kind: "point", x: end.x, y: end.y, viewportWidth: view.width });
      return;
    }
    if (canDrag && isDrag(box)) {
      if (adjustable) setPicked(box);
      else finish({ kind: "region", rect: box, viewportWidth: view.width });
      return;
    }
    if (isFlatDrag(box)) return;
    if (held) {
      setPicked(swapsWindow ? windowAreaAt(end) : null);
      return;
    }
    const under = canPickWindow ? topmostAt(pickable, end) : undefined;
    if (!under) {
      if (regionCapture) finish({ kind: "region", rect: fullView, viewportWidth: view.width });
      return;
    }
    if ((intent === "record" || intent === "scroll") && adjustable) {
      const area = windowAreaAt(end);
      if (area) {
        setPicked(area);
        return;
      }
    }
    finish({ kind: "window", id: under.window.id });
  }

  function gripped(current: { from: Point; centre: Point }, point: Point): Point {
    const clamp = (value: number, max: number) =>
      Math.min(Math.max(value, Math.min(SETUP_EDGE, max / 2)), Math.max(max - SETUP_EDGE, max / 2));
    return {
      x: clamp(current.centre.x + point.x - current.from.x, view.width),
      y: clamp(current.centre.y + point.y - current.from.y, view.height),
    };
  }

  const followMove = useEffectEvent((event: MouseEvent) => onMouseMove(event));
  const followUp = useEffectEvent((event: MouseEvent) => onMouseUp(event));
  useEffect(() => {
    const move = (event: globalThis.MouseEvent) => followMove(event);
    const up = (event: globalThis.MouseEvent) => followUp(event);
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
  }, []);

  const adjusting =
    held !== null &&
    source !== "window" &&
    source !== "screen" &&
    pointer !== null &&
    (grab ? grab.handle === "move" : !drag && distanceTo(held, pointer) <= HANDLE_REACH);
  const plainHeld = byKeys && !allInOne && source === null;
  const measured = dragging ? selection : grabbing || plainHeld ? held : null;
  const captured = measured ? imageSize(measured, scale, imageBounds) : null;
  const label = captured
    ? `${captured.width} × ${captured.height}`
    : hovered?.window.title || hovered?.window.appName;
  const placement = highlight
    ? labelPlacement(
        highlight,
        active ? SIZE_LABEL : held ? (allInOne && intent !== "record" ? SIZE_LABEL : SIZE_CHIP) : TITLE_LABEL,
        view,
      )
    : null;
  const heldSize = held ? imageSize(held, scale, imageBounds) : null;

  const top = hintTop(info?.topInset, view.height);
  const layout = toolbarLayout(view.width - (allInOne && intent === "record" ? RECORD_ROOM : 0));
  const sizeChip =
    !allInOne || intent === "record" ? source === "region" : intent === "capture" || intent === "text" || intent === "scroll";
  const placedBy = intent === "scroll" && grab ? grab.box : held;
  const toolbarEdge: "top" | "bottom" =
    allInOne &&
    placedBy !== null &&
    placedBy.y < top + TOOLBAR_ROOM &&
    placedBy.y + placedBy.height <= view.height - TOOLBAR_BOTTOM - TOOLBAR_ROOM
      ? "bottom"
      : "top";
  const guideTop = top + (allInOne && toolbarEdge === "top" ? TOOLBAR_ROOM : 0);
  const guideBottom = SCROLL_GUIDE_BOTTOM + (allInOne && toolbarEdge === "bottom" ? TOOLBAR_ROOM : 0);
  const guideRoom: GuideRoom = {
    view,
    size: guideSize ?? { width: Math.min(SCROLL_GUIDE_WIDTH, view.width - 32), height: SCROLL_GUIDE_HEIGHT },
    top: guideTop + SCROLL_GUIDE_TOP_GAP,
    bottom: guideBottom,
  };
  const guideArea = grab ? grab.box : held;
  const placedGuide =
    intent === "scroll" && !grab ? nextGuideSpot(guideSpot, guideArea, guideRoom) : guideSpot;
  if (placedGuide !== guideSpot) setGuideSpot(placedGuide);
  const guideAt = guideBox(placedGuide, guideArea, guideRoom);
  const guideFolded = placedGuide === "inside" && !guideOpen && accessibility !== false && (grab !== null || !guideInUse);
  const showGuide =
    intent === "scroll" &&
    info !== null &&
    !dragging &&
    showsGuide(held !== null, heldElsewhere, pointerOn ?? info.pointerHere !== false);
  const startAt =
    intent === "scroll" && held
      ? startLabelY(held.y, held.x + SCROLL_START_INSET, [
          ...(allInOne && toolbarEdge === "top" ? [{ top, bottom: top + TOOLBAR_ROOM, left: 0, right: view.width }] : []),
          ...(showGuide
            ? [{ top: guideAt.y, bottom: guideAt.y + guideAt.height, left: guideAt.x, right: guideAt.x + guideAt.width }]
            : []),
        ])
      : null;
  const showSetup =
    info !== null && !allInOne && intent === "record" && (info.pointerHere !== false || held !== null);
  const setupSize = { width: setupWidth, height: 2 * SETUP_HALF };
  const setupCentre = keptIn(setupAt ?? info?.barCentre ?? { x: view.width / 2, y: top + SETUP_HALF }, setupSize, view, SETUP_MARGIN);

  const settingsNow = recording.recording;
  useLayoutEffect(() => {
    const bar = setup.current?.firstElementChild;
    if (showSetup && bar instanceof HTMLElement) setSetupWidth(bar.offsetWidth);
  }, [showSetup, source, settingsNow]);
  const listensTo =
    intent === "record" && (allInOne || showSetup) && settingsNow && settingsNow.format !== "gif" && recordsMicrophone(settingsNow.audio)
      ? { microphone: settingsNow.microphone }
      : null;
  const listenKey = listensTo ? `mic:${listensTo.microphone ?? ""}` : null;
  useEffect(() => {
    if (listenKey === null) return;
    let stopped = false;
    let timer: number | undefined;
    const owner = `${PAGE_ID}#${(setupStarts += 1)}`;
    const microphone = listenKey.slice(4) || null;
    startSetupLevel(microphone, owner)
      .then(() => {
        if (stopped) return;
        timer = window.setInterval(() => {
          setupLevel()
            .then((level) => {
              if (!stopped) setMicLevel(level);
            })
            .catch(() => {
            });
        }, MIC_LEVEL_MS);
      })
      .catch(() => {
      });
    return () => {
      stopped = true;
      window.clearInterval(timer);
      setMicLevel(null);
      stopSetupLevel(owner).catch(() => {
      });
    };
  }, [listenKey]);
  const setupLow = setupCentre.y > view.height / 2;
  const hintAt: { top: number; left?: number } = !showSetup
    ? { top: top + (allInOne ? TOOLBAR_ROOM : 0) }
    : {
        top: setupLow
          ? setupCentre.y - SETUP_HALF - SETUP_HINT_GAP - HINT_HEIGHT
          : setupCentre.y + SETUP_HALF + SETUP_HINT_GAP,
        left: setupCentre.x,
      };
  const nameTag =
    held && heldSize && source === "window" && windowPick
      ? `${windowPick.window.title || windowPick.window.appName} · ${heldSize.width} × ${heldSize.height}`
      : held && heldSize && source === "screen"
        ? `${info?.monitorName || "This display"} · ${heldSize.width} × ${heldSize.height}`
        : null;
  const showHint = error !== null || (!allInOne && (intent !== "record" || !showSetup));
  const hintText =
    error ??
    (source
      ? `${RECORD_HINTS[source][held ? "held" : "open"]} Esc cancels.`
      : windowMode
        ? WINDOW_HINT
        : plainHeld && held
          ? `Arrow keys move the area, and with ${isMacPlatform() ? "⌥" : "Alt"} they resize it. Esc cancels.`
          : intent === "capture" && info?.listsWindows === false
            ? NO_WINDOWS_HINT
            : HINTS[intent]);
  const hintMode = [hintText, allInOne, source, held !== null, canDrag].join("|");

  useLayoutEffect(() => {
    const element = hint.current;
    if (!fadesHint || !showHint || !element) {
      hintRect.current = null;
      return;
    }
    const measure = () => {
      const { left, top: rectTop, width, height } = element.getBoundingClientRect();
      hintRect.current = { x: left, y: rectTop, width, height };
    };
    measure();
    element.addEventListener("transitionend", measure);
    let observer: ResizeObserver | undefined;
    if (typeof ResizeObserver === "function") {
      observer = new ResizeObserver(measure);
      observer.observe(element);
    }
    return () => {
      element.removeEventListener("transitionend", measure);
      observer?.disconnect();
    };
  }, [fadesHint, showHint, hintMode, hintAt.top, hintAt.left, view.width, view.height]);

  const guideStage = held ? "adjust" : "choose";
  useLayoutEffect(() => {
    const rect = guideWrap.current?.firstElementChild?.getBoundingClientRect();
    if (!rect || rect.height === 0 || guideFolded) return;
    const { width, height } = rect;
    setGuideSize((current) =>
      current && current.width === width && current.height === height ? current : { width, height },
    );
  }, [showGuide, guideStage, guideOpen, guideFolded, scrollManual, accessibility, view.width]);

  return (
    <div
      ref={root}
      className="overlay"
      data-testid="overlay"
      data-ready={info ? "true" : "false"}
      data-intent={intent}
      data-mode={windowMode ? "window" : "region"}
      data-source={source ?? undefined}
      data-dragging={active ? "true" : "false"}
      data-moving={(dragging && moving) || grab?.handle === "move" ? "true" : "false"}
      data-selected={held && !dragging ? "true" : "false"}
      data-over={
        held && !dragging && pointer && contains(held, pointer) ? "selection" : undefined
      }
      data-shown={shown ? "true" : "false"}
      onMouseDown={onMouseDown}
      onMouseLeave={onMouseLeave}
      onContextMenu={(event) => {
        event.preventDefault();
        cancel();
      }}
    >
      {imageUrl && (
        <img
          className="overlay-image"
          src={imageUrl}
          alt=""
          draggable={false}
          onLoad={(event) => {
            const img = event.currentTarget;
            benchMark("loaded");
            let decodedOk = true;
            const decoded = typeof img.decode === "function" ? img.decode() : Promise.resolve();
            decoded
              .catch(() => {
                decodedOk = false;
              })
              .finally(() => {
                benchMark("decoded");
                setImage(img);
                if (decodedOk && img.naturalWidth > 0 && img.naturalHeight > 0) {
                  setImagePainted(true);
                }
              });
          }}
        />
      )}
      {intent !== "color" && !overDesktop && (
        <div
          key={highlight ? "hole" : "whole"}
          className={windows || !highlight ? "overlay-dim overlay-dim-fill" : "overlay-dim"}
          data-testid="overlay-dim"
          style={dimPath ? { clipPath: dimPath } : undefined}
        >
          {!windows && highlight && surround(highlight, view).map((piece, at) => (
            <span key={at} className="overlay-dim-piece" style={{ transform: stretch(piece) }} />
          ))}
          {!windows &&
            highlight &&
            !framed &&
            holeCorners(highlight, WINDOW_RADIUS).map((corner, at) => (
              <span
                key={at}
                className="overlay-dim-corner"
                data-corner={CORNERS[at]}
                style={{ transform: moveTo(corner) }}
              />
            ))}
        </div>
      )}
      {overDesktop && (
        <div className="overlay-screen-frame" data-testid="overlay-display" aria-hidden="true" />
      )}
      {selection && dragging && placement && (
        <SelectionFrame box={selection} label={label ?? ""} placement={placement} />
      )}
      {held && !dragging && placement && source !== "screen" && (
        <SelectionFrame box={held} label={grabbing || plainHeld ? label : undefined} placement={placement} handles={source === null || source === "region"} />
      )}
      {intent === "scroll" && held && startAt && !dragging && isDrag(held) && (
        <>
          <span
            className="scroll-start-label"
            data-testid="scroll-start-label"
            data-inside={startAt.inside ? "true" : "false"}
            style={{
              transform: `translate3d(${held.x + SCROLL_START_INSET}px, ${startAt.y}px, 0) translateY(-50%)`,
            }}
          >
            Image starts here
          </span>
          {!scrollManual && (
            <span
              className="scroll-direction"
              data-testid="scroll-direction"
              style={{
                transform: `translate3d(${held.x + held.width / 2}px, ${held.y + held.height - 12}px, 0) translate(-50%, -100%)`,
              }}
            >
              <span className="scroll-direction-arrow" aria-hidden="true">
                ↓
              </span>
              Grab-it scrolls down to the end
            </span>
          )}
        </>
      )}
      {held && source === "screen" && (
        <div className="overlay-screen-frame" data-testid="overlay-screen" aria-hidden="true" />
      )}
      {nameTag && held && placement && (
        <span
          className="overlay-name-tag"
          data-testid="overlay-name-tag"
          style={{
            transform:
              source === "screen"
                ? `translate3d(${view.width / 2}px, ${view.height / 2}px, 0) translate(-50%, -50%)`
                : labelTransform(held, placement),
          }}
        >
          {nameTag}
        </span>
      )}
      {sizeChip && held && !active && placement && heldSize && (
        <div ref={sizePanel}>
          {allInOne ? (
            <SizeChip
              size={heldSize}
              ratio={ratio}
              transform={sizeChipTransform(held, view)}
              up={held.y + held.height + SIZE_CHIP_ROOM > view.height}
              onRatio={chooseRatio}
            />
          ) : (
            <SizePanel
              size={heldSize}
              ratio={ratio}
              transform={labelTransform(held, placement)}
              onSize={applySize}
              onRatio={chooseRatio}
            />
          )}
        </div>
      )}
      {hovered && !framed && placement && (
        <div
          className="overlay-window"
          data-testid="overlay-selection"
          style={{
            left: hovered.box.x,
            top: hovered.box.y,
            width: hovered.box.width,
            height: hovered.box.height,
          }}
        >
          <span className="overlay-label" data-side={placement.side} data-align={placement.align}>
            {label}
          </span>
        </div>
      )}
      {offered && (
        <div
          className="overlay-window overlay-window-offered"
          data-testid="overlay-offered"
          aria-hidden="true"
          style={{ left: offered.x, top: offered.y, width: offered.width, height: offered.height }}
        />
      )}
      {canDrag && intent !== "record" && pointer && !active && !adjusting && !overBar && (
        <>
          <div
            className="overlay-guide overlay-guide-x"
            data-testid="overlay-guide-x"
            aria-hidden="true"
            style={{ transform: `translate3d(0, ${pointer.y}px, 0)` }}
          />
          <div
            className="overlay-guide overlay-guide-y"
            data-testid="overlay-guide-y"
            aria-hidden="true"
            style={{ transform: `translate3d(${pointer.x}px, 0, 0)` }}
          />
        </>
      )}
      {!windowMode &&
        !screenSource &&
        intent !== "record" &&
        pointer &&
        !adjusting &&
        !overBar &&
        !(windows && image === null) &&
        !benchSwitch("noloupe") && (
        <Loupe
          image={image}
          pointer={pointer}
          scale={scale}
          viewport={view}
          onColour={intent === "color" ? showColour : undefined}
        />
      )}
      {allInOne && (
        <ChooserToolbar
          barRef={toolbar}
          tool={tool}
          timer={timer}
          showTimer={isTimed(tool)}
          source={source}
          mainLabel={intent === "capture" && timer > 0 ? `Capture in ${timer} s` : CONFIRM_LABELS[intent]}
          ready={ready}
          mainUse={
            ready
              ? MAIN_USES[intent]
              : source
                ? (SOURCES.find((each) => each.source === source)?.first ?? FIRST_STEPS.record)
                : FIRST_STEPS[pointsAtWindow ? "window" : intent]
          }
          globals={hotkeys}
          layout={layout}
          edge={toolbarEdge}
          offset={toolbarEdge === "top" ? top : TOOLBAR_BOTTOM}
          hidden={active}
          done={doneText}
          middle={
            intent === "record" ? (
              <RecordOptionsFields
                options={recording}
                up={toolbarEdge === "bottom"}
                showsCountdown
                level={micLevel}
              />
            ) : intent === "color" ? (
              <>
                <span className="overlay-toolbar-colour" data-testid="overlay-toolbar-colour">
                  <span ref={colourSwatch} className="overlay-loupe-swatch" aria-hidden="true" />
                  <span ref={colourText}>—</span>
                </span>
                <span className="overlay-format-chip" data-testid="overlay-colour-format">
                  HEX
                </span>
              </>
            ) : intent === "text" ? (
              <span className="overlay-toolbar-hint" data-testid="overlay-text-hint">
                Drag over text
              </span>
            ) : null
          }
          onTool={chooseTool}
          onSource={chooseSource}
          onTimer={stepTimer}
          onMain={confirmMain}
          onCancel={cancel}
        />
      )}
      {showSetup && source && (
        <div ref={setup} data-hidden={active ? "true" : "false"}>
          <RecordSetup
            options={recording}
            level={micLevel}
            source={source}
            canRecord={held !== null && isDrag(held)}
            up={setupLow}
            transform={`translate3d(${setupCentre.x}px, ${setupCentre.y}px, 0) translate(-50%, -50%)`}
            onGrip={(event) => setGripping({ from: pointOf(event), centre: setupCentre })}
            onSource={chooseSource}
            onRecord={confirmHeld}
            onCancel={cancel}
          />
        </div>
      )}
      {showGuide && (
        <div ref={guideWrap}>
          <ScrollGuide
            stage={guideStage}
            byHand={scrollByHand}
            onByHand={chooseWhoScrolls}
            accessibility={accessibility}
            open={guideOpen}
            onOpen={setGuideOpen}
            spot={placedGuide}
            folded={guideFolded}
            onInUse={setGuideInUse}
            at={
              placedGuide === "top"
                ? { left: guideAt.x, top: guideAt.y }
                : { left: guideAt.x, bottom: view.height - guideAt.y - guideAt.height }
            }
            onDocs={openDocs}
          />
        </div>
      )}
      {showHint && (
        <div
          ref={hint}
          className="overlay-hint"
          data-hidden={(active || (regionCapture && hintGone && !(plainHeld && held))) && !error ? "true" : "false"}
          data-anchored={hintAt.left === undefined ? "false" : "true"}
          style={hintAt.left === undefined ? { top: hintAt.top } : { top: hintAt.top, left: hintAt.left }}
        >
          <Fold mode={hintMode} className="overlay-hint-fold" testId="overlay-hint-fold">
            <p className="overlay-hint-text" role="status" data-error={error ? "true" : "false"} key={hintText}>
              {hintText}
            </p>
            <span className="overlay-toolbar-gap" aria-hidden="true" />
            <ul className="overlay-keys" aria-label="Keyboard shortcuts">
              <li>
                <kbd>Esc</kbd> Cancel
              </li>
              {allInOne && (
                <li>
                  <kbd>1</kbd>–<kbd>{TIMER_KEY}</kbd> In this chooser
                </li>
              )}
              {source && !allInOne && (
                <li>
                  <kbd>1</kbd>–<kbd>{SOURCES.length}</kbd> Source
                </li>
              )}
              {!held && (canDrag || windowMode) && (
                <li>
                  <kbd>Arrows</kbd> {windowMode ? "Pick" : "Place"}
                </li>
              )}
              {(held || (pointsAtWindow && hovered)) && (
                <li>
                  <kbd>Enter</kbd> {CONFIRM_LABELS[intent]}
                </li>
              )}
              {canDrag && (
                <>
                  {intent !== "text" && (
                    <li>
                      <kbd>Shift</kbd> Square
                    </li>
                  )}
                  <li>
                    <kbd>Space</kbd> Move
                  </li>
                </>
              )}
            </ul>
          </Fold>
        </div>
      )}
    </div>
  );
}

export default RegionOverlay;
