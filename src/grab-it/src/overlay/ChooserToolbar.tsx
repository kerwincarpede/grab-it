import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode, type Ref } from "react";
import { CheckIcon, CloseIcon, TimerIcon } from "../app/icons";
import type { RecordingSource } from "../settings/api";
import type { CaptureKind } from "../app/api";
import type { Size } from "./geometry";
import { pressWithoutFocus } from "./pressButton";
import { ChipMenu } from "./RecordSetup";
import {
  MODES,
  modeOf,
  RATIOS,
  TARGETS,
  TIMER_KEY,
  TOOLS,
  type ModeInfo,
  type RatioId,
  type Tool,
  type ToolInfo,
  type ToolbarLayout,
} from "./chooser";

import { SOURCES } from "./recordSources";
import { Tipped } from "./Tipped";

function parseLength(text: string): number | null {
  const value = Number(text.trim());
  return Number.isInteger(value) && value >= 1 ? value : null;
}

interface SizeFieldsProps {
  size: Size;
  ratio: RatioId;
  folded: boolean;
  up: boolean;
  onSize: (size: Size) => void;
  onRatio: (ratio: RatioId) => void;
}

export function SizeFields({ size, ratio, folded, up, onSize, onRatio }: SizeFieldsProps) {
  const [draft, setDraft] = useState<{ width: string; height: string } | null>(null);
  const shown = draft ?? { width: String(size.width), height: String(size.height) };

  function apply() {
    if (!draft) return;
    setDraft(null);
    const width = parseLength(draft.width);
    const height = parseLength(draft.height);
    if (width === null || height === null) return;
    if (width !== size.width || height !== size.height) onSize({ width, height });
  }

  function field(side: "width" | "height", label: string) {
    return (
      <Tipped tip={{ name: label, use: `Type an exact ${side} in pixels, then press Enter.` }}>
        {(describedBy) => (
          <input
            className="overlay-size-input"
            type="text"
            inputMode="numeric"
            aria-label={label}
            aria-describedby={describedBy}
            data-testid={`overlay-size-${side}`}
            value={shown[side]}
            onChange={(event) => setDraft({ ...shown, [side]: event.target.value })}
            onBlur={apply}
            onKeyDown={(event) => {
              if (event.key !== "Enter") return;
              event.preventDefault();
              event.stopPropagation();
              apply();
            }}
          />
        )}
      </Tipped>
    );
  }

  const current = RATIOS.find((each) => each.id === ratio) ?? RATIOS[0];
  return (
    <>
      {field("width", "Width")}
      <span aria-hidden="true">×</span>
      {field("height", "Height")}
      <span className="overlay-size-unit">px</span>
      <span className="overlay-toolbar-gap" aria-hidden="true" />
      {folded ? (
        <ChipMenu
          title="Aspect ratio"
          up={up}
          checks
          tip={{ name: "Aspect ratio", use: "Keeps the selection at a shape, or Free for any." }}
          label={current.label}
          options={RATIOS.map(({ id, label }) => ({
            key: id,
            title: label,
            selected: id === ratio,
            onPick: () => onRatio(id),
          }))}
        />
      ) : (
        <div className="overlay-ratios" role="group" aria-label="Aspect ratio">
          {RATIOS.map(({ id, label }) => (
            <Tipped
              key={id}
              tip={{ name: label, use: id === "free" ? "Any shape." : `Keeps the selection at ${label}.` }}
            >
              {(describedBy) => (
                <button
                  type="button"
                  className="overlay-tool overlay-ratio"
                  aria-pressed={id === ratio}
                  aria-describedby={describedBy}
                  onClick={() => onRatio(id)}
                >
                  {label}
                </button>
              )}
            </Tipped>
          ))}
        </div>
      )}
    </>
  );
}

function arrowWithinGroup(event: KeyboardEvent<HTMLDivElement>) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  const target = event.target as HTMLElement;
  if (!(target instanceof HTMLButtonElement)) return;
  const group = target.closest('[role="group"]');
  if (!group) return;
  const buttons = [...group.querySelectorAll<HTMLButtonElement>("button")].filter(
    (button) => button.closest('[role="group"]') === group && !button.disabled,
  );
  const at = buttons.indexOf(target);
  if (at < 0) return;
  event.preventDefault();
  const step = event.key === "ArrowRight" ? 1 : -1;
  buttons[(at + step + buttons.length) % buttons.length].focus();
}

function Slider({
  label,
  picked,
  layout,
  children,
}: {
  label: string;
  picked: string | null;
  layout?: ToolbarLayout;
  children: ReactNode;
}) {
  const group = useRef<HTMLDivElement>(null);
  const slide = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const pill = slide.current;
    const box = group.current;
    if (!pill || !box) return;
    const place = () => {
      pill.dataset.picked = picked ?? "";
      const labels = [...box.querySelectorAll<HTMLElement>(".overlay-mode-label")];
      const ends = new Map<HTMLElement, number>();
      for (const each of labels) {
        const open = each.dataset.open === "true";
        const end = open ? (each.firstElementChild?.getBoundingClientRect().width ?? 0) : 0;
        ends.set(each, end);
        each.style.width = `${end}px`;
      }
      const button = box.querySelector<HTMLElement>('[data-picked="true"]');
      if (!button) {
        pill.style.opacity = "0";
        return;
      }
      const still = (each: HTMLElement | null) =>
        each ? (ends.get(each) ?? 0) - each.getBoundingClientRect().width : 0;
      const anchor = (button.parentElement as HTMLElement | null) ?? button;
      let left = anchor.getBoundingClientRect().left - box.getBoundingClientRect().left;
      for (const each of labels) {
        if (anchor.compareDocumentPosition(each) & Node.DOCUMENT_POSITION_PRECEDING) left += still(each);
      }
      const width = button.getBoundingClientRect().width + still(button.querySelector(".overlay-mode-label"));
      pill.style.opacity = "1";
      pill.style.width = `${width}px`;
      pill.style.transform = `translateX(${left}px)`;
    };
    place();
    if (typeof ResizeObserver !== "function") return;
    const observer = new ResizeObserver(place);
    observer.observe(box);
    return () => observer.disconnect();
  }, [picked, label, layout]);
  return (
    <div className="overlay-toolbar-group overlay-slider" role="group" aria-label={label} ref={group}>
      <span className="overlay-slide" aria-hidden="true" ref={slide} data-testid="overlay-slide" />
      {children}
    </div>
  );
}

export function Fold({
  mode,
  className,
  testId = "overlay-fold",
  children,
}: {
  mode: string;
  className?: string;
  testId?: string;
  children: ReactNode;
}) {
  const fold = useRef<HTMLDivElement>(null);
  const contents = useRef<HTMLDivElement>(null);
  const width = useRef(0);
  const measured = useRef(false);
  const shown = useRef(mode);
  const ending = useRef<number | undefined>(undefined);
  useEffect(() => {
    const inner = contents.current;
    let observer: ResizeObserver | undefined;
    if (inner && typeof ResizeObserver === "function") {
      observer = new ResizeObserver((entries) => {
        const entry = entries[0];
        if (entry) {
          width.current = entry.borderBoxSize?.[0]?.inlineSize ?? entry.contentRect.width;
          measured.current = true;
        }
      });
      observer.observe(inner);
    }
    return () => {
      observer?.disconnect();
      window.clearTimeout(ending.current);
    };
  }, []);
  useLayoutEffect(() => {
    const element = fold.current;
    if (!element || !contents.current) return;
    const folding = element.dataset.folding === "true";
    if (shown.current === mode && !folding && measured.current) return;
    const from = width.current;
    const to = contents.current.getBoundingClientRect().width;
    width.current = to;
    measured.current = true;
    const end = () => {
      window.clearTimeout(ending.current);
      ending.current = window.setTimeout(() => {
        element.dataset.folding = "false";
        element.style.width = "";
      }, FOLD_MS + 40);
    };
    if (shown.current === mode) {
      if (folding && from !== to) {
        element.style.width = `${to}px`;
        end();
      }
      return;
    }
    shown.current = mode;
    if (from === to || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    element.dataset.folding = "true";
    element.style.width = `${from}px`;
    void element.offsetWidth;
    element.style.width = `${to}px`;
    end();
  });
  return (
    <div className={className ? `overlay-fold ${className}` : "overlay-fold"} ref={fold} data-testid={testId} data-mode={mode}>
      <div className="overlay-fold-contents" ref={contents}>
        {children}
      </div>
    </div>
  );
}

export const FOLD_MS = 220;

export interface ChooserToolbarProps {
  tool: Tool;
  timer: number;
  showTimer: boolean;
  source: RecordingSource | null;
  mainLabel: string;
  ready: boolean;
  mainUse: string;
  globals: Partial<Record<CaptureKind, string>>;
  layout: ToolbarLayout;
  edge: "top" | "bottom";
  offset: number;
  hidden: boolean;
  middle: ReactNode;
  done?: string | null;
  barRef: Ref<HTMLDivElement>;
  onTool: (tool: Tool) => void;
  onSource: (source: RecordingSource) => void;
  onTimer: () => void;
  onMain: () => void;
  onCancel: () => void;
}

export function ChooserToolbar({
  tool,
  timer,
  showTimer,
  source,
  mainLabel,
  ready,
  mainUse,
  globals,
  layout,
  edge,
  offset,
  hidden,
  middle,
  done = null,
  barRef,
  onTool,
  onSource,
  onTimer,
  onMain,
  onCancel,
}: ChooserToolbarProps) {
  const recording = source !== null;
  const mode = modeOf(tool);
  const hasTargets = mode === "capture" || mode === "record";
  const pickedTarget = recording ? source : hasTargets ? tool : null;

  function modeButton({ mode: each, label, title, icon, hotkey, use }: ModeInfo) {
    const key = each === "capture" ? 1 : TOOLS.findIndex((info) => info.tool === each) + 1;
    const picked = each === mode;
    const tip = {
      name: title ?? label,
      keyLabel: each === "capture" ? "1–3" : String(key),
      global: hotkey ? globals[hotkey] : undefined,
      use: each === "record" && recording ? `${use} Press ${key} again for screenshots.` : use,
    };
    return (
      <Tipped key={each} tip={tip}>
        {(describedBy) => (
          <button
            type="button"
            className="overlay-tool overlay-mode"
            data-tool={each}
            data-picked={picked ? "true" : "false"}
            aria-label={label}
            aria-describedby={describedBy}
            aria-pressed={picked}
            aria-keyshortcuts={String(key)}
            onClick={() => {
              if (picked && each !== "record") return;
              onTool(each === "capture" ? "region" : each);
            }}
          >
            {icon}
            <span className="overlay-mode-label" data-open={picked ? "true" : "false"} aria-hidden="true">
              <span>{label}</span>
            </span>
          </button>
        )}
      </Tipped>
    );
  }

  function targetButton({ tool: each, label, icon, hotkey, use }: ToolInfo) {
    const key = TOOLS.findIndex((info) => info.tool === each) + 1;
    const target = recording ? SOURCES.find((info) => info.source === each) : undefined;
    const picked = each === pickedTarget;
    const tip = target
      ? { name: label, keyLabel: String(key), use: target.use }
      : { name: label, keyLabel: String(key), global: hotkey ? globals[hotkey] : undefined, use };
    return (
      <Tipped key={each} tip={tip}>
        {(describedBy) => (
          <button
            type="button"
            className="overlay-tool overlay-mode overlay-target"
            data-tool={each}
            data-picked={picked ? "true" : "false"}
            aria-label={label}
            aria-describedby={describedBy}
            aria-pressed={each === "screen" && !target ? undefined : picked}
            aria-keyshortcuts={String(key)}
            onClick={() => (target ? onSource(target.source) : onTool(each))}
          >
            {icon}
          </button>
        )}
      </Tipped>
    );
  }

  const timerButton =
    showTimer && !recording ? (
      <Tipped tip={{ name: "Timer", keyLabel: String(TIMER_KEY), use: "Waits 3, 5 or 10 s, then captures. Press again to change it." }}>
        {(describedBy) => (
          <button
            type="button"
            className="overlay-tool"
            data-testid="overlay-timer"
            aria-label={timer > 0 ? `Timer ${timer} s` : "Timer off"}
            aria-describedby={describedBy}
            aria-pressed={timer > 0}
            aria-keyshortcuts={String(TIMER_KEY)}
            onClick={onTimer}
          >
            <TimerIcon />
            {timer > 0 && <span>{timer} s</span>}
          </button>
        )}
      </Tipped>
    ) : null;

  return (
    <div
      ref={barRef}
      className="overlay-toolbar"
      role="toolbar"
      aria-label="Capture & record"
      data-testid="overlay-toolbar"
      data-hidden={hidden ? "true" : "false"}
      data-layout={layout}
      data-edge={edge}
      data-mode={mode}
      data-done={done !== null ? "true" : undefined}
      style={edge === "top" ? { top: offset } : { bottom: offset }}
      onMouseDown={(event) => {
        if (!(event.target instanceof HTMLInputElement)) pressWithoutFocus(event);
      }}
      onKeyDown={arrowWithinGroup}
    >
      {done !== null ? (
        <div className="overlay-toolbar-done" data-testid="overlay-toolbar-done" role="status">
          <span className="overlay-done-tick" aria-hidden="true">
            <CheckIcon size={16} />
          </span>
          <span>{done}</span>
        </div>
      ) : (
        <>
          <Slider label="Modes" picked={mode} layout={layout}>
            {MODES.map(modeButton)}
          </Slider>
          <Fold mode={mode}>
            {hasTargets && (
              <div className="overlay-fold-part">
                <span className="overlay-toolbar-gap" aria-hidden="true" />
                <Slider label={recording ? "What to record" : "What to capture"} picked={pickedTarget} layout={layout}>
                  {TARGETS.map(targetButton)}
                </Slider>
              </div>
            )}
            {middle && (
              <div className="overlay-toolbar-middle overlay-fold-part" data-testid="overlay-toolbar-middle" key={mode}>
                {middle}
              </div>
            )}
          </Fold>
          <div className="overlay-toolbar-group overlay-toolbar-actions" role="group" aria-label="Actions">
            <Fold mode={timerButton ? `timer-${timer}` : "none"} className="overlay-timer-fold" testId="overlay-timer-fold">
              {timerButton && <div className="overlay-fold-part">{timerButton}</div>}
            </Fold>
            <Tipped tip={{ name: mainLabel, keyLabel: "Enter", use: mainUse }}>
              {(describedBy) => (
                <button
                  type="button"
                  className="overlay-main"
                  data-testid="overlay-confirm"
                  data-tone={recording ? "record" : undefined}
                  aria-disabled={ready ? undefined : "true"}
                  aria-describedby={describedBy}
                  aria-keyshortcuts="Enter"
                  onClick={() => {
                    if (ready) onMain();
                  }}
                >
                  <Fold mode={`${recording}-${mainLabel}`} className="overlay-main-fold" testId="overlay-main-fold">
                    {recording && <span className="overlay-setup-dot" aria-hidden="true" />}
                    <span className="overlay-main-label" key={mainLabel}>
                      {mainLabel}
                    </span>
                  </Fold>
                  <kbd aria-hidden="true">↵</kbd>
                </button>
              )}
            </Tipped>
            <Tipped tip={{ name: "Cancel", keyLabel: "Esc", use: "Closes the chooser without capturing." }}>
              {(describedBy) => (
                <button
                  type="button"
                  className="overlay-tool overlay-setup-icon"
                  aria-label="Cancel"
                  aria-describedby={describedBy}
                  aria-keyshortcuts="Escape"
                  onClick={onCancel}
                >
                  <CloseIcon size={14} />
                </button>
              )}
            </Tipped>
          </div>
        </>
      )}
    </div>
  );
}
