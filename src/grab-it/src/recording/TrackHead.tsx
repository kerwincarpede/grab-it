import { useRef, useState } from "react";
import { isComposing } from "../app/composing";
import { CloseIcon, SpeakerIcon, SpeakerOffIcon } from "../app/icons";
import { LockIcon, UnlockIcon } from "./icons";
import { FIRST_AUDIO_ID, isMain, type Track } from "./tracks";
import type { Sound } from "./volume";

export interface TrackHeadProps {
  track: Track;
  selected: boolean;
  onRename: (trackId: string, name: string) => void;
  onLock: (trackId: string, locked: boolean) => void;
  onSound: (trackId: string, change: Sound) => void;
  onRemove: (trackId: string) => void;
  onSelect: (trackId: string) => void;
}

function hintFor(track: Track): string {
  if (isMain(track)) return "Double-click to rename";
  return track.kind === "video" ? "Click to place recordings here; double-click to rename" : "Click to set its volume; double-click to rename";
}

export default function TrackHead({ track, selected, onRename, onLock, onSound, onRemove, onSelect }: TrackHeadProps) {
  const [draft, setDraft] = useState<string | null>(null);
  const cancelled = useRef(false);
  const main = isMain(track);
  const audio = track.kind === "audio";
  const muted = track.muted === true;

  if (draft !== null) {
    return (
      <input
        type="text"
        className="track-name-input"
        aria-label={`Rename ${track.name}`}
        value={draft}
        autoFocus
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => {
          setDraft(null);
          if (!cancelled.current) onRename(track.id, draft);
        }}
        onKeyDown={(event) => {
          if (isComposing(event.nativeEvent)) return;
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") {
            event.stopPropagation();
            cancelled.current = true;
            setDraft(null);
          }
        }}
      />
    );
  }

  return (
    <>
      <span
        className="track-name"
        title={`${track.name}. ${hintFor(track)}`}
        data-selected={selected ? "true" : undefined}
        onClick={main ? undefined : () => onSelect(track.id)}
        onDoubleClick={() => {
          cancelled.current = false;
          setDraft(track.name);
        }}
      >
        {track.name}
      </span>
      {!main && track.clips.length === 0 && track.id !== FIRST_AUDIO_ID && (
        <button type="button" className="head-button" aria-label={`Remove ${track.name}`} title="Remove this empty track" onClick={() => onRemove(track.id)}>
          <CloseIcon size={14} />
        </button>
      )}
      {audio && (
        <button
          type="button"
          className="head-button"
          aria-pressed={muted}
          aria-label={`${muted ? "Unmute" : "Mute"} ${track.name}`}
          title={muted ? "Muted: click to hear this track" : "Mute this track"}
          onClick={() => onSound(track.id, { muted: !muted })}
        >
          {muted ? <SpeakerOffIcon size={14} /> : <SpeakerIcon size={14} />}
        </button>
      )}
      <button
        type="button"
        className="head-button"
        aria-pressed={track.locked === true}
        aria-label={`${track.locked ? "Unlock" : "Lock"} ${track.name}`}
        title={track.locked ? "Locked: edits leave this track alone" : "Lock this track"}
        onClick={() => onLock(track.id, !track.locked)}
      >
        {track.locked ? <LockIcon /> : <UnlockIcon />}
      </button>
    </>
  );
}
