import { useState } from "react";
import { SpeakerIcon, SpeakerOffIcon } from "../app/icons";
import { FULL_VOLUME, volumeOf, type Sound } from "./volume";

interface VolumeControlProps {
  label: string;
  sound: Sound;
  disabled: boolean;
  onPreview: (change: Sound | null) => void;
  onCommit: (change: Sound) => void;
}

const STEP = 5;

export default function VolumeControl({ label, sound, disabled, onPreview, onCommit }: VolumeControlProps) {
  const [draft, setDraft] = useState<number | null>(null);
  const muted = sound.muted === true;
  const volume = draft ?? volumeOf(sound);
  const settle = () => {
    if (draft === null) return;
    setDraft(null);
    onPreview(null);
    onCommit({ volume: draft, muted: false });
  };
  return (
    <div className="bar-group volume-control" role="group" aria-label={`${label} volume`}>
      <button
        type="button"
        className="icon-button"
        aria-pressed={muted}
        aria-label={`${muted ? "Unmute" : "Mute"} ${label}`}
        title={muted ? "Muted: click to hear it" : "Mute"}
        disabled={disabled}
        onClick={() => onCommit({ muted: !muted })}
      >
        {muted ? <SpeakerOffIcon size={18} /> : <SpeakerIcon size={18} />}
      </button>
      <input
        type="range"
        aria-label={`${label} volume`}
        aria-valuetext={muted && draft === null ? "Muted" : `${volume}%`}
        min={0}
        max={FULL_VOLUME}
        step={STEP}
        value={muted && draft === null ? 0 : volume}
        disabled={disabled}
        onChange={(event) => {
          const next = Number(event.target.value);
          setDraft(next);
          onPreview({ volume: next, muted: false });
        }}
        onPointerUp={settle}
        onKeyUp={settle}
        onBlur={settle}
      />
      <output>{muted && draft === null ? "Muted" : `${volume}%`}</output>
    </div>
  );
}
