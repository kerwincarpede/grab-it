import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import {
  CameraIcon,
  CameraOffIcon,
  CheckIcon,
  ChevronDownIcon,
  CloseIcon,
  GripIcon,
  MicIcon,
  MicOffIcon,
  RestartIcon,
  SlidersIcon,
  TimerIcon,
} from "../app/icons";
import {
  RECORDING_COUNTDOWNS,
  recordsMicrophone,
  recordsSystemSound,
  type RecordingSettings,
  type RecordingSource,
} from "../settings/api";
import {
  cameraLabel,
  COUNTDOWN_USE,
  countdownText,
  microphoneLabel,
  perceivedLevel,
  placePopup,
  nextCountdown,
  withCamera,
  withMicrophone,
  withSystemSound,
} from "./recordOptions";
import { closeToOpener, useEscape } from "../app/escape";
import { pressWithoutFocus } from "./pressButton";
import { SOURCES, type RecordingOptions } from "./recordSources";
import { Tipped, type TipText } from "./Tipped";

type FormatChoice = "mp4-30" | "mp4-60" | "gif";

const FORMAT_CHOICES: { value: FormatChoice; title: string }[] = [
  { value: "mp4-30", title: "MP4 · 30 fps" },
  { value: "mp4-60", title: "MP4 · 60 fps" },
  { value: "gif", title: "GIF · silent, 1 min" },
];

function formatChoice(recording: RecordingSettings): FormatChoice {
  if (recording.format === "gif") return "gif";
  return recording.fps === 60 ? "mp4-60" : "mp4-30";
}

function withFormat(recording: RecordingSettings, choice: FormatChoice): RecordingSettings {
  if (choice === "gif") return { ...recording, format: "gif" };
  return { ...recording, format: "mp4", fps: choice === "mp4-60" ? 60 : 30 };
}

function swallowClick() {
  const stopClick = (event: Event) => event.stopPropagation();
  const stopUp = (event: globalThis.MouseEvent) => {
    if (event.button !== 0) return;
    event.stopPropagation();
    window.removeEventListener("mouseup", stopUp, true);
    window.setTimeout(() => window.removeEventListener("click", stopClick, true), 0);
  };
  window.addEventListener("mouseup", stopUp, true);
  window.addEventListener("click", stopClick, { capture: true, once: true });
}

function placeIn(anchor: HTMLElement, popup: HTMLElement, preferUp: boolean, align: "start" | "end") {
  popup.style.maxHeight = "";
  const rect = anchor.getBoundingClientRect();
  const bar = anchor.closest(".overlay-options-popover") ? null : anchor.closest(".overlay-toolbar, .overlay-setup");
  const edge = bar?.getBoundingClientRect() ?? rect;
  const placed = placePopup(
    { top: edge.top, bottom: edge.bottom, left: rect.left, right: rect.right },
    { width: popup.offsetWidth, height: Math.max(popup.offsetHeight, popup.scrollHeight) },
    { width: window.innerWidth, height: window.innerHeight },
    preferUp,
    align,
  );
  popup.style.top = `${placed.top - rect.top}px`;
  popup.style.left = `${placed.left - rect.left}px`;
  popup.style.bottom = "auto";
  popup.style.right = "auto";
  popup.style.maxHeight = placed.maxHeight === null ? "" : `${placed.maxHeight}px`;
  popup.dataset.up = placed.up ? "true" : "false";
}

type ChipRow =
  | { kind?: "option"; key: string; title: string; detail?: string; selected: boolean; onPick: () => void }
  | { kind: "meter"; key: string; title: string; level: number | null }
  | { kind: "separator"; key: string }
  | { kind: "heading"; key: string; title: string }
  | { kind: "note"; key: string; title: string }
  | { kind: "action"; key: string; title: string; icon?: ReactNode; busy?: boolean; onPick: () => void };

interface ChipMenuProps {
  label?: ReactNode;
  icon?: ReactNode;
  title: string;
  disabled?: boolean;
  up: boolean;
  checks?: boolean;
  tip?: TipText;
  bare?: boolean;
  align?: "start" | "end";
  options: ChipRow[];
}

export function ChipMenu({
  label,
  icon,
  title,
  disabled,
  up,
  checks = false,
  tip,
  bare = false,
  align = "start",
  options,
}: ChipMenuProps) {
  const [open, setOpen] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  const root = useRef<HTMLDivElement>(null);
  useEscape(open, () => closeToOpener(root.current, () => setOpen(false)));
  useLayoutEffect(() => {
    if (open && root.current && list.current) placeIn(root.current, list.current, up, align);
  });
  useEffect(() => {
    if (!open) return;
    const close = (event: globalThis.MouseEvent) => {
      if (root.current?.contains(event.target as Node)) return;
      const inList = event.target instanceof Element && event.target.closest('[role="menu"], [role="dialog"]');
      if (event.button === 0 && !inList) {
        event.stopPropagation();
        event.preventDefault();
        swallowClick();
      }
      setOpen(false);
    };
    window.addEventListener("mousedown", close, true);
    return () => window.removeEventListener("mousedown", close, true);
  }, [open]);
  const chip = (describedBy?: string) => (
    <button
      type="button"
      className="overlay-tool overlay-chip"
      data-icon-only={label === undefined ? "true" : undefined}
      data-bare={bare ? "true" : undefined}
      aria-haspopup="menu"
      aria-expanded={open}
      aria-label={title}
      aria-describedby={describedBy}
      title={tip ? undefined : title}
      disabled={disabled}
      onClick={() => setOpen((was) => !was)}
    >
      {icon}
      {label !== undefined && <span>{label}</span>}
      {!bare && <ChevronDownIcon size={12} />}
    </button>
  );
  return (
    <div className="overlay-chip-menu" ref={root}>
      {tip ? <Tipped tip={tip}>{chip}</Tipped> : chip()}
      {open && (
        <div
          ref={list}
          className="overlay-chip-list"
          role="menu"
          aria-label={title}
          data-checks={checks ? "true" : undefined}
        >
          {options.map((row) => {
            switch (row.kind) {
              case "separator":
                return <div key={row.key} role="separator" className="overlay-chip-separator" />;
              case "meter":
                return (
                  <div key={row.key} role="presentation" className="overlay-chip-meter" data-testid="overlay-input-level">
                    <span>{row.title}</span>
                    <span className="overlay-chip-meter-track" aria-hidden="true">
                      <span style={{ transform: `scaleX(${perceivedLevel(row.level ?? 0)})` }} />
                    </span>
                  </div>
                );
              case "heading":
                return (
                  <div key={row.key} role="presentation" className="overlay-chip-heading">
                    {row.title}
                  </div>
                );
              case "note":
                return (
                  <div key={row.key} role="presentation" className="overlay-chip-note">
                    {row.title}
                  </div>
                );
              case "action":
                return (
                  <button
                    key={row.key}
                    type="button"
                    role="menuitem"
                    className="overlay-chip-option overlay-chip-action"
                    disabled={row.busy}
                    aria-busy={row.busy || undefined}
                    onClick={row.onPick}
                  >
                    <span className="overlay-chip-mark" aria-hidden="true">
                      {row.icon}
                    </span>
                    <span>{row.title}</span>
                  </button>
                );
              default:
                return (
                  <button
                    key={row.key}
                    type="button"
                    role="menuitemradio"
                    aria-checked={row.selected}
                    className="overlay-chip-option"
                    onClick={() => {
                      setOpen(false);
                      row.onPick();
                    }}
                  >
                    {checks && (
                      <span className="overlay-chip-mark" aria-hidden="true">
                        {row.selected && <CheckIcon size={14} />}
                      </span>
                    )}
                    <span>{row.title}</span>
                    {row.detail && <span className="overlay-chip-detail">{row.detail}</span>}
                  </button>
                );
            }
          })}
        </div>
      )}
    </div>
  );
}

const NOISE_USE = "Cleans fan hum, keyboard clatter and room noise from your microphone.";

interface SwitchRowProps {
  label: string;
  on: boolean;
  disabled?: boolean;
  use: string;
  onToggle: () => void;
}

interface RecordOptionsFieldsProps {
  options: RecordingOptions;
  up: boolean;
  showsCountdown?: boolean;
  level?: number | null;
}

export function RecordOptionsFields({ options, up, showsCountdown = false, level = null }: RecordOptionsFieldsProps) {
  const { recording, microphones, microphoneNote, cameras, refreshingCameras, refreshCameras, system, error, save } = options;
  if (!recording) {
    return <span className="overlay-record-note">{error ?? "Loading recording options…"}</span>;
  }
  const gif = recording.format === "gif";
  const silent = "A GIF is silent.";
  const micOn = recordsMicrophone(recording.audio);
  const defaultMic = microphones.find((mic) => mic.isDefault)?.name;
  const micOptions: ChipRow[] = [
    { kind: "heading", key: "microphone-heading", title: "Microphone" },
    {
      key: "default",
      title: "Default",
      detail: defaultMic,
      selected: micOn && recording.microphone === null,
      onPick: () => save(withMicrophone(recording, { kind: "default" })),
    },
    ...microphones.map((mic) => ({
      key: mic.id,
      title: mic.name,
      selected: micOn && recording.microphone === mic.id,
      onPick: () => save(withMicrophone(recording, { kind: "device", id: mic.id })),
    })),
    ...(microphoneNote ? [{ kind: "note" as const, key: "microphone-note", title: microphoneNote }] : []),
    { key: "none", title: "Off", selected: !micOn, onPick: () => save(withMicrophone(recording, { kind: "none" })) },
    { kind: "separator", key: "input-separator" },
    { kind: "meter", key: "input", title: "Input", level: micOn && !gif ? level : null },
  ];
  const micLabel = gif ? "No sound" : microphoneLabel(recording, microphones);
  const micUse = gif ? silent : "Picks the microphone that records your voice.";
  const webcamOn = recording.showWebcam;
  const webcamLabel = cameraLabel(recording, cameras);
  const webcamUse = "Picks the webcam shown in a bubble over the recording.";
  const cameraSection: ChipRow[] =
    cameras.length === 0
      ? []
      : [
          ...cameras.map((camera) => ({
            key: `camera-${camera.id}`,
            title: camera.name,
            selected: webcamOn && recording.camera === camera.id,
            onPick: () => save(withCamera(recording, { kind: "device", id: camera.id })),
          })),
        ];
  const cameraRows: ChipRow[] = [
    { kind: "heading", key: "camera-heading", title: "Camera" },
    {
      key: "default",
      title: "Default",
      selected: webcamOn && recording.camera === null,
      onPick: () => save(withCamera(recording, { kind: "default" })),
    },
    ...cameraSection,
    { kind: "separator", key: "off-separator" },
    { key: "none", title: "Off", selected: !webcamOn, onPick: () => save(withCamera(recording, { kind: "none" })) },
    { kind: "separator", key: "refresh-separator" },
    {
      kind: "action",
      key: "refresh",
      title: "Refresh camera list",
      icon: <RestartIcon size={14} />,
      busy: refreshingCameras,
      onPick: refreshCameras,
    },
  ];
  const format = FORMAT_CHOICES.find((choice) => choice.value === formatChoice(recording))?.title;
  const micIcon = micOn && !gif ? <MicIcon size={16} /> : <MicOffIcon size={16} />;
  const countdown = countdownText(recording.countdown);
  return (
    <div className="overlay-record-setup" data-testid="overlay-record-setup" role="group" aria-label="Recording options">
      <ChipMenu
        title="Microphone"
        up={up}
        checks
        bare
        disabled={gif}
        icon={
          <>
            {micIcon}
            {micOn && !gif && <MicLevel level={level ?? 0} />}
          </>
        }
        tip={{ name: "Microphone", use: `${micLabel}. ${micUse}` }}
        options={micOptions}
      />
      <ChipMenu
        title="Camera"
        up={up}
        checks
        bare
        icon={webcamOn ? <CameraIcon size={16} /> : <CameraOffIcon size={16} />}
        tip={{ name: "Camera", use: `${webcamLabel}. ${webcamUse}` }}
        options={cameraRows}
      />
      <OptionsPopover up={up} countdown={showsCountdown && recording.countdown > 0 ? countdown.text : null}>
        <div className="overlay-options-heading">Recording options</div>
        <OptionRow label="Format">
          <ChipMenu
            title="Format"
            up={false}
            align="end"
            checks
            label={format}
            tip={{ name: "Format", use: "MP4 at 30 or 60 fps, or a silent GIF of up to a minute." }}
            options={FORMAT_CHOICES.map((choice) => ({
              key: choice.value,
              title: choice.title,
              selected: choice.value === formatChoice(recording),
              onPick: () => save(withFormat(recording, choice.value)),
            }))}
          />
        </OptionRow>
        <OptionRow label="Countdown">
          <ChipMenu
            title="Countdown"
            up={false}
            align="end"
            checks
            label={countdown.text}
            tip={{ name: "Countdown", use: COUNTDOWN_USE }}
            options={RECORDING_COUNTDOWNS.map((seconds) => ({
              key: String(seconds),
              title: countdownText(seconds).text,
              selected: seconds === recording.countdown,
              onPick: () => save({ ...recording, countdown: seconds }),
            }))}
          />
        </OptionRow>
        <div className="overlay-options-rule" role="separator" />
        <OptionRow label="Microphone">
          <ChipMenu
            title="Microphone device"
            up={false}
            align="end"
            checks
            disabled={gif}
            label={gif ? "No sound" : micOn ? (recording.microphone === null ? "Default" : micLabel) : "Off"}
            tip={{ name: "Microphone", use: micUse }}
            options={micOptions}
          />
        </OptionRow>
        <OptionRow label="Camera">
          <ChipMenu
            title="Camera device"
            up={false}
            align="end"
            checks
            label={webcamOn ? (recording.camera === null ? "Default" : webcamLabel) : "Off"}
            tip={{ name: "Camera", use: webcamUse }}
            options={cameraRows}
          />
        </OptionRow>
        <div className="overlay-options-rule" role="separator" />
        {system && (
          <SwitchRow
            label="System sound"
            on={!gif && recordsSystemSound(recording.audio)}
            disabled={gif}
            use={gif ? silent : "Records what your computer plays."}
            onToggle={() => save(withSystemSound(recording, !recordsSystemSound(recording.audio)))}
          />
        )}
        <SwitchRow
          label="Remove background noise"
          on={!gif && micOn && recording.removeNoise}
          disabled={gif || !micOn}
          use={gif ? silent : micOn ? NOISE_USE : "Turn on a microphone first."}
          onToggle={() => save({ ...recording, removeNoise: !recording.removeNoise })}
        />
        <SwitchRow
          label="Show clicks"
          on={recording.showClicks}
          use="Draws a ring where you click."
          onToggle={() => save({ ...recording, showClicks: !recording.showClicks })}
        />
        <SwitchRow
          label="Show keystrokes"
          on={recording.showKeystrokes}
          use="Shows the keys you press at the bottom of the recording."
          onToggle={() => save({ ...recording, showKeystrokes: !recording.showKeystrokes })}
        />
      </OptionsPopover>
      {error && (
        <span className="overlay-record-note overlay-record-error" role="alert">
          {error}
        </span>
      )}
    </div>
  );
}

function OptionRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="overlay-options-row">
      <span>{label}</span>
      {children}
    </div>
  );
}

function SwitchRow({ label, on, disabled, use, onToggle }: SwitchRowProps) {
  return (
    <Tipped tip={{ name: `${label} · ${on ? "on" : "off"}`, use }}>
      {(describedBy) => (
        <button
          type="button"
          className="overlay-options-row overlay-options-switch"
          aria-pressed={on}
          aria-label={label}
          aria-describedby={describedBy}
          disabled={disabled}
          onClick={onToggle}
        >
          <span>{label}</span>
          <span className="overlay-switch" aria-hidden="true" />
        </button>
      )}
    </Tipped>
  );
}

function MicLevel({ level }: { level: number }) {
  const shown = perceivedLevel(level);
  return (
    <span className="overlay-mic-level" data-testid="overlay-mic-level" data-level={shown.toFixed(2)} aria-hidden="true">
      {[0.2, 0.5, 0.8].map((at) => (
        <span key={at} data-lit={shown >= at ? "true" : "false"} />
      ))}
    </span>
  );
}

function OptionsPopover({ up, countdown, children }: { up: boolean; countdown: string | null; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  useEscape(open, () => closeToOpener(root.current, () => setOpen(false)));
  useLayoutEffect(() => {
    if (open && root.current && panel.current) placeIn(root.current, panel.current, up, "end");
  });
  useEffect(() => {
    if (!open) return;
    const close = (event: globalThis.MouseEvent) => {
      if (root.current?.contains(event.target as Node)) return;
      const inList = event.target instanceof Element && event.target.closest('[role="menu"], [role="dialog"]');
      if (event.button === 0 && !inList) {
        event.stopPropagation();
        event.preventDefault();
        swallowClick();
      }
      setOpen(false);
    };
    window.addEventListener("mousedown", close, true);
    return () => window.removeEventListener("mousedown", close, true);
  }, [open]);
  return (
    <div className="overlay-chip-menu" ref={root}>
      <Tipped tip={{ name: "Recording options", use: "The format, system sound, noise removal, clicks and keys." }}>
        {(describedBy) => (
          <button
            type="button"
            className="overlay-tool overlay-setup-icon"
            data-testid="overlay-record-options"
            aria-haspopup="dialog"
            aria-expanded={open}
            aria-label="Recording options"
            aria-describedby={describedBy}
            onClick={() => setOpen((was) => !was)}
          >
            <SlidersIcon size={16} />
            {countdown && <span className="overlay-options-countdown">{countdown}</span>}
          </button>
        )}
      </Tipped>
      {open && (
        <div
          ref={panel}
          className="overlay-options-popover"
          role="dialog"
          aria-label="Recording options"
          data-testid="overlay-record-options-popover"
        >
          {children}
        </div>
      )}
    </div>
  );
}

interface RecordSetupProps {
  options: RecordingOptions;
  level?: number | null;
  source: RecordingSource;
  canRecord: boolean;
  up: boolean;
  transform: string;
  onGrip: (event: MouseEvent) => void;
  onSource: (source: RecordingSource) => void;
  onRecord: () => void;
  onCancel: () => void;
}

function RecordSetup({ options, level = null, source, canRecord, up, transform, onGrip, onSource, onRecord, onCancel }: RecordSetupProps) {
  const { recording, save } = options;
  const first = SOURCES.find((each) => each.source === source)?.first ?? "";
  const countdown = recording ? countdownText(recording.countdown) : null;

  return (
    <div
      className="overlay-setup"
      data-testid="overlay-setup"
      data-up={up ? "true" : "false"}
      role="toolbar"
      aria-label="Record"
      style={{ transform }}
      onMouseDown={(event) => {
        if ((event.target as HTMLElement).closest("button")) pressWithoutFocus(event);
      }}
    >
      <Tipped tip={{ name: "Move", use: "Drag to move this toolbar. The recording toolbar opens where you leave it." }}>
        {() => (
          <span
            className="overlay-setup-grip"
            data-testid="overlay-setup-grip"
            aria-hidden="true"
            onMouseDown={(event) => {
              if (event.button !== 0) return;
              event.preventDefault();
              onGrip(event);
            }}
          >
            <GripIcon size={14} />
          </span>
        )}
      </Tipped>
      <div className="overlay-setup-sources" role="group" aria-label="What to record">
        {SOURCES.map(({ source: each, label, icon, use }, at) => (
          <Tipped key={each} tip={{ name: label, keyLabel: String(at + 1), use }}>
            {(describedBy) => (
              <button
                type="button"
                className="overlay-tool"
                aria-pressed={each === source}
                aria-describedby={describedBy}
                aria-keyshortcuts={String(at + 1)}
                onClick={() => onSource(each)}
              >
                {icon}
                <span>{label}</span>
                <kbd aria-hidden="true">{at + 1}</kbd>
              </button>
            )}
          </Tipped>
        ))}
      </div>
      <span className="overlay-toolbar-gap" aria-hidden="true" />
      <RecordOptionsFields options={options} up={up} level={level} />
      {recording && countdown && (
        <Tipped tip={{ name: "Countdown", use: COUNTDOWN_USE }}>
          {(describedBy) => (
            <button
              type="button"
              className="overlay-tool overlay-setup-countdown"
              aria-pressed={recording.countdown > 0}
              aria-label={countdown.label}
              aria-describedby={describedBy}
              onClick={() => save({ ...recording, countdown: nextCountdown(recording.countdown) })}
            >
              <TimerIcon size={16} />
              <span>{countdown.text}</span>
            </button>
          )}
        </Tipped>
      )}
      <Tipped tip={{ name: "Record", keyLabel: "Enter", use: canRecord ? "Starts recording." : first }}>
        {(describedBy) => (
          <button
            type="button"
            className="overlay-setup-record"
            data-testid="overlay-record"
            aria-disabled={canRecord ? undefined : "true"}
            aria-describedby={describedBy}
            aria-keyshortcuts="Enter"
            onClick={() => {
              if (canRecord) onRecord();
            }}
          >
            <span className="overlay-setup-dot" aria-hidden="true" />
            <span>Record</span>
            <kbd aria-hidden="true">↵</kbd>
          </button>
        )}
      </Tipped>
      <Tipped tip={{ name: "Cancel", keyLabel: "Esc", use: "Closes without recording." }}>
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
  );
}

export default RecordSetup;
