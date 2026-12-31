import { useEffect, useRef, useState } from "react";
import { FolderIcon } from "../app/icons";
import { useInView, useThumbnail } from "../library/thumbnails";
import { recordingChoices, type RecordingChoice } from "./api";
import { sourceName } from "./film";
import { rulerLabel } from "./ruler";

interface RecordingPickerProps {
  own: string;
  busy: string | null;
  onPick: (path: string) => void;
  onBrowse: () => void;
}

const errorText = (err: unknown) => String(err instanceof Error ? err.message : err);

const dateOf = (ms: number) => new Date(ms).toLocaleString(undefined, { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });

function Choice({ choice, own, busy, onPick }: { choice: RecordingChoice; own: boolean; busy: string | null; onPick: (path: string) => void }) {
  const ref = useRef<HTMLButtonElement>(null);
  const { url } = useThumbnail(choice, useInView(ref));
  const length = choice.durationMs === null ? "" : rulerLabel(choice.durationMs, 1000);
  const date = dateOf(choice.capturedAt);
  return (
    <li>
      <button
        ref={ref}
        type="button"
        className="recording-choice"
        aria-label={`Add ${sourceName(choice.source)}, recorded ${date}${length ? `, ${length} long` : ""}${own ? ", the one you are editing" : ""}`}
        title={sourceName(choice.source)}
        disabled={busy !== null}
        aria-busy={busy === choice.path}
        onClick={() => onPick(choice.path)}
      >
        <span className="recording-choice-picture">{url && <img src={url} alt="" />}</span>
        <span className="recording-choice-text">
          <span>{sourceName(choice.source)}</span>
          <span className="recording-choice-detail">{[length, own ? "This recording" : date].filter(Boolean).join(" · ")}</span>
        </span>
      </button>
    </li>
  );
}

export default function RecordingPicker({ own, busy, onPick, onBrowse }: RecordingPickerProps) {
  const [choices, setChoices] = useState<RecordingChoice[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let closed = false;
    recordingChoices()
      .then((found) => !closed && setChoices(found))
      .catch((err: unknown) => !closed && setError(errorText(err)));
    return () => {
      closed = true;
    };
  }, []);

  return (
    <div className="recording-picker">
      {error !== null && <p role="alert">Could not list your recordings: {error}</p>}
      {choices?.length === 0 && <p>The Library has no recordings to add.</p>}
      {choices && choices.length > 0 && (
        <ul aria-label="Recordings">
          {choices.map((choice) => (
            <Choice key={choice.id} choice={choice} own={choice.source === own} busy={busy} onPick={onPick} />
          ))}
        </ul>
      )}
      <button type="button" className="text-button" disabled={busy !== null} onClick={onBrowse}>
        <FolderIcon size={16} />
        Choose a file…
      </button>
    </div>
  );
}
