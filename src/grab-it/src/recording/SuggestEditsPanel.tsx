import { useEffect, useMemo, useRef, useState } from "react";
import { recordingAudition, recordingPauses, type RecordingPauses } from "./api";
import { isGap, sequenceDuration, type Clip } from "./clips";
import { formatTime } from "./edits";
import type { Track } from "./tracks";
import {
  applyCuts,
  applyTimelineCuts,
  cutSequenceMs,
  cutsLength,
  INITIAL_TUNING,
  inTimelineOrder,
  isValidCut,
  MIN_CUT_RANGE,
  NOISE_DB_RANGE,
  PAD_RANGE,
  proposeCuts,
  reasonLabel,
  soundLabel,
  type CutProposal,
  type CutTuning,
  type PauseSound,
  type ShownCut,
  type SkipReason,
} from "./suggestions";

const AUDITION_CONTEXT_MS = 2000;
const PREVIEW_LEAD_MS = 2000;
const CUT_PREVIEW_CONTEXT_MS = 2000;

const seconds = (ms: number) => `${Number((ms / 1000).toFixed(2))} s`;

const SKIPPED: Record<SkipReason, string> = {
  overlap: "Skipped: it overlaps a clip not linked to its picture",
  locked: "Skipped: it would change a clip on a locked track",
};

const heardKey = (source: string, noiseDb: number) => `${noiseDb} ${source}`;

export interface ShownCuts {
  cuts: ShownCut[];
  focusId: string | null;
}

const errorText = (err: unknown) => String(err instanceof Error ? err.message : err);

export interface SuggestEditsPanelProps {
  clips: Clip[];
  own: string;
  previewing: boolean;
  tracks?: Track[];
  onPreview: (next: Clip[] | null, fromMs?: number, endMs?: number, returnMs?: number, tracks?: Track[]) => void;
  onApply: (next: Clip[], tracks?: Track[]) => void;
  onShowCuts?: (shown: ShownCuts | null) => void;
  focusRequest?: { id: string } | null;
}

function cutWith(clips: Clip[], tracks: Track[] | undefined, cuts: readonly CutProposal[]): { timeline: { main: Clip[]; tracks?: Track[] }; skipped: ReadonlyMap<string, SkipReason> } {
  return tracks ? applyTimelineCuts({ main: clips, tracks }, cuts) : { timeline: { main: applyCuts(clips, cuts) }, skipped: new Map() };
}

type Heard = { pauses: RecordingPauses } | { error: string };

export default function SuggestEditsPanel({ clips, own, previewing, tracks, onPreview, onApply, onShowCuts, focusRequest = null }: SuggestEditsPanelProps) {
  const sources = useMemo(() => [...new Set(clips.filter((clip) => !isGap(clip)).map((clip) => clip.source))].sort(), [clips]);
  const [heard, setHeard] = useState<Record<string, Heard>>({});
  const [sounds, setSounds] = useState<Record<string, PauseSound>>({});
  const [noiseDb, setNoiseDb] = useState(NOISE_DB_RANGE.initial);
  const [noiseDraft, setNoiseDraft] = useState(NOISE_DB_RANGE.initial);
  const [tuning, setTuning] = useState<CutTuning>(INITIAL_TUNING);
  const [dropped, setDropped] = useState<ReadonlySet<string>>(() => new Set());
  const [focusId, setFocusId] = useState<string | null>(null);
  const [previewCutId, setPreviewCutId] = useState<string | null>(null);
  const [previewSkipped, setPreviewSkipped] = useState<SkipReason | null>(null);
  const [audition, setAudition] = useState<{ cutId: string; cleaned: boolean; url: string } | null>(null);
  const [auditionBusy, setAuditionBusy] = useState<string | null>(null);
  const [auditionError, setAuditionError] = useState<{ cutId: string; text: string } | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const auditionTicket = useRef(0);

  const requested = useRef(new Map<string, number | "done">());
  const listenTicket = useRef(0);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      auditionTicket.current += 1;
    };
  }, []);
  useEffect(() => {
    const ticket = listenTicket.current;
    for (const source of sources) {
      const at = heardKey(source, noiseDb);
      const asked = requested.current.get(at);
      if (asked === "done" || asked === ticket) continue;
      requested.current.set(at, ticket);
      const keep = (found: Heard) => {
        if (!mounted.current) return;
        if (ticket !== listenTicket.current) {
          if (requested.current.get(at) === ticket) requested.current.delete(at);
          return;
        }
        requested.current.set(at, "done");
        setHeard((known) => ({ ...known, [at]: found }));
        if ("pauses" in found) setSounds((known) => ({ ...known, [source]: found.pauses.sound }));
      };
      recordingPauses(source, noiseDb)
        .then((pauses) => keep({ pauses }))
        .catch((err: unknown) => keep({ error: errorText(err) }));
    }
  }, [sources, noiseDb]);

  const heardNow = (source: string) => heard[heardKey(source, noiseDb)] as Heard | undefined;
  const proposals = useMemo(
    () =>
      inTimelineOrder(
        clips,
        sources.flatMap((source) => {
          const found = heard[heardKey(source, noiseDb)] as Heard | undefined;
          if (!found || "error" in found) return [];
          return proposeCuts(clips, source, found.pauses.sound, found.pauses.pauses, found.pauses.pointer, tuning);
        }),
      ),
    [sources, heard, noiseDb, clips, tuning],
  );
  const loading = sources.some((source) => !heardNow(source));
  const errors = sources.flatMap((source) => {
    const found = heardNow(source);
    return found && "error" in found ? [`${source}: ${found.error}`] : [];
  });
  const selected = useMemo(() => proposals.filter((cut) => !dropped.has(cut.id) && isValidCut(clips, cut)), [proposals, dropped, clips]);
  const applied = useMemo(() => cutWith(clips, tracks, selected), [clips, tracks, selected]);
  const made = selected.filter((cut) => !applied.skipped.has(cut.id));
  const skippedFor = (reason: SkipReason) => [...applied.skipped.values()].filter((each) => each === reason).length;
  const overlapping = skippedFor("overlap");
  const onLocked = skippedFor("locked");
  const focus = proposals.find((cut) => cut.id === focusId) ?? selected[0] ?? proposals[0] ?? null;
  const focusSound = focus ? heardNow(focus.source) : undefined;
  const focusPauses = focusSound && "pauses" in focusSound ? focusSound.pauses : null;
  const ownSound = sounds[own] as PauseSound | undefined;
  const soundHint = ownSound ? soundLabel(ownSound) : null;
  const thresholdOff = sources.length > 0 && sources.every((source) => sounds[source] === "system" || sounds[source] === "silent");

  const focusedId = focus?.id ?? null;
  useEffect(() => {
    const chosenIds = new Set(selected.map((cut) => cut.id));
    onShowCuts?.({ cuts: proposals.map((cut) => ({ ...cut, chosen: chosenIds.has(cut.id) && !applied.skipped.has(cut.id) })), focusId: focusedId });
  }, [proposals, selected, applied, focusedId, onShowCuts]);
  useEffect(() => () => onShowCuts?.(null), [onShowCuts]);

  const [seenRequest, setSeenRequest] = useState(focusRequest);
  if (focusRequest !== seenRequest) {
    setSeenRequest(focusRequest);
    if (focusRequest && focusRequest.id !== focus?.id) {
      setAudition(null);
      setAuditionBusy(null);
      setAuditionError(null);
      setFocusId(focusRequest.id);
    }
  }
  const listRef = useRef<HTMLUListElement>(null);
  useEffect(() => {
    if (!focusRequest) return;
    listRef.current?.querySelector('[data-focus="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [focusRequest]);

  if (!previewing && previewCutId !== null) setPreviewCutId(null);

  const shownAudition = audition && audition.cutId === focus?.id ? audition : null;
  useEffect(
    () => () => {
      if (audition) URL.revokeObjectURL(audition.url);
    },
    [audition],
  );

  const toggle = (cut: CutProposal) => {
    const next = new Set(dropped);
    if (next.has(cut.id)) next.delete(cut.id);
    else next.add(cut.id);
    setDropped(next);
    if (previewing) stopPreview();
  };

  const startPreview = () => {
    if (made.length === 0) return;
    const first = Math.min(...made.map((cut) => cutSequenceMs(clips, cut) ?? 0));
    setPreviewCutId(null);
    setPreviewSkipped(null);
    onPreview(applied.timeline.main, Math.max(0, first - PREVIEW_LEAD_MS), undefined, undefined, applied.timeline.tracks);
  };

  const previewCut = (cut: CutProposal) => {
    const at = cutSequenceMs(clips, cut);
    if (at === null) return;
    letGoOfAudition();
    setFocusId(cut.id);
    setPreviewCutId(cut.id);
    const returnMs = Math.min(at + (cut.endMs - cut.startMs) + CUT_PREVIEW_CONTEXT_MS, sequenceDuration(clips));
    const single = cutWith(clips, tracks, [cut]);
    const skipped = single.skipped.get(cut.id) ?? null;
    setPreviewSkipped(skipped);
    onPreview(single.timeline.main, Math.max(0, at - CUT_PREVIEW_CONTEXT_MS), skipped ? returnMs : at + CUT_PREVIEW_CONTEXT_MS, returnMs, single.timeline.tracks);
  };

  const stopPreview = () => onPreview(null);

  const commitThreshold = () => {
    if (noiseDraft === noiseDb) return;
    listenTicket.current += 1;
    setNoiseDb(noiseDraft);
    if (previewing) stopPreview();
  };

  const retune = (next: Partial<CutTuning>) => {
    setTuning((now) => ({ ...now, ...next }));
    if (previewing) stopPreview();
  };

  const apply = () => {
    if (made.length === 0) return;
    onApply(applied.timeline.main, applied.timeline.tracks);
  };

  const listen = async (cleaned: boolean) => {
    if (!focus) return;
    const cut = focus;
    const ticket = ++auditionTicket.current;
    audioRef.current?.pause();
    setAudition(null);
    setAuditionBusy(cut.id);
    setAuditionError(null);
    const current = () => ticket === auditionTicket.current && mounted.current;
    try {
      const blob = await recordingAudition(cut.source, Math.max(0, cut.startMs - AUDITION_CONTEXT_MS), cut.endMs + AUDITION_CONTEXT_MS, cleaned);
      if (current()) setAudition({ cutId: cut.id, cleaned, url: URL.createObjectURL(blob) });
    } catch (err) {
      if (current()) setAuditionError({ cutId: cut.id, text: errorText(err) });
    } finally {
      if (current()) setAuditionBusy(null);
    }
  };

  const focusOn = (id: string) => {
    if (id === focus?.id) return;
    letGoOfAudition();
    setFocusId(id);
  };

  function letGoOfAudition() {
    auditionTicket.current += 1;
    audioRef.current?.pause();
    setAudition(null);
    setAuditionBusy(null);
    setAuditionError(null);
  }

  const stopAudition = () => {
    auditionTicket.current += 1;
    audioRef.current?.pause();
    setAudition(null);
    setAuditionBusy(null);
  };

  const range = (cut: CutProposal) => {
    const startMs = cutSequenceMs(clips, cut) ?? cut.startMs;
    return `${formatTime(startMs)}–${formatTime(startMs + cut.endMs - cut.startMs)}`;
  };

  return (
    <section
      className="recording-suggest-panel"
      aria-label="Suggested edits"
    >
      <div className="suggest-tuning" role="group" aria-label="Tuning">
        <label title={thresholdOff ? "No voice to listen for" : "Quieter than this counts as a pause"}>
          <span>Threshold</span>
          <input
            type="range"
            min={NOISE_DB_RANGE.min}
            max={NOISE_DB_RANGE.max}
            step={NOISE_DB_RANGE.step}
            value={noiseDraft}
            aria-label="Threshold"
            disabled={thresholdOff}
            aria-valuetext={`${noiseDraft} dB`}
            onChange={(event) => setNoiseDraft(Number(event.target.value))}
            onPointerUp={commitThreshold}
            onKeyUp={commitThreshold}
            onBlur={commitThreshold}
          />
          <output>{noiseDraft} dB</output>
        </label>
        <label title="Shortest cut to suggest">
          <span>Minimum cut</span>
          <input
            type="range"
            min={MIN_CUT_RANGE.min}
            max={MIN_CUT_RANGE.max}
            step={MIN_CUT_RANGE.step}
            value={tuning.minCutMs}
            aria-label="Minimum cut"
            aria-valuetext={seconds(tuning.minCutMs)}
            onChange={(event) => retune({ minCutMs: Number(event.target.value) })}
          />
          <output>{seconds(tuning.minCutMs)}</output>
        </label>
        <label title="Pause kept at each end of a cut">
          <span>Keep padding</span>
          <input
            type="range"
            min={PAD_RANGE.min}
            max={PAD_RANGE.max}
            step={PAD_RANGE.step}
            value={tuning.padMs}
            aria-label="Keep padding"
            aria-valuetext={seconds(tuning.padMs)}
            onChange={(event) => retune({ padMs: Number(event.target.value) })}
          />
          <output>{seconds(tuning.padMs)}</output>
        </label>
      </div>
      <div className="suggest-rows">
        {loading && <p role="status">Listening for pauses…</p>}
        {errors.map((error) => (
          <p key={error} role="alert">
            Could not listen for pauses in {error}
          </p>
        ))}
        {!loading && proposals.length === 0 && errors.length === 0 && <p>No pauses long enough to cut were found.</p>}
        {proposals.length > 0 && (
          <ul className="suggest-list" aria-label="Proposed cuts" ref={listRef}>
            {proposals.map((cut) => {
              const skipped = applied.skipped.get(cut.id);
              return (
                <li key={cut.id} data-focus={focus?.id === cut.id ? "true" : undefined} title={reasonLabel(cut.reason)}>
                  <input type="checkbox" aria-label={`Cut ${range(cut)}, ${reasonLabel(cut.reason)}`} checked={!skipped && selected.some((each) => each.id === cut.id)} disabled={skipped !== undefined} title={skipped && SKIPPED[skipped]} onChange={() => toggle(cut)} />
                  <button type="button" className="suggest-range" onClick={() => focusOn(cut.id)} aria-label={`Listen around ${range(cut)}`}>
                    {range(cut)}
                  </button>
                  {skipped ? (
                    <span className="suggest-length skipped" title={SKIPPED[skipped]}>
                      Skipped
                    </span>
                  ) : (
                    <span className="suggest-length">{seconds(cut.endMs - cut.startMs)}</span>
                  )}
                  {previewing && previewCutId === cut.id ? (
                    <button type="button" className="text-button" onClick={stopPreview} aria-label={`Stop preview of ${range(cut)}`}>
                      Stop
                    </button>
                  ) : (
                    <button type="button" className="text-button" onClick={() => previewCut(cut)} disabled={!isValidCut(clips, cut)} aria-label={`Preview ${range(cut)}`}>
                      Preview
                    </button>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </div>
      {(proposals.length > 0 || soundHint) && (
        <div className="suggest-foot">
          {proposals.length > 0 && (
            <div className="suggest-actions">
              {previewing ? (
                <button type="button" className="text-button" onClick={stopPreview}>
                  Stop preview
                </button>
              ) : (
                <button type="button" className="text-button" onClick={startPreview} disabled={made.length === 0} title="Play it with the chosen cuts">
                  Preview
                </button>
              )}
              <button type="button" className="text-button primary" onClick={apply} disabled={made.length === 0}>
                Apply {made.length} {made.length === 1 ? "cut" : "cuts"} ({formatTime(cutsLength(made))})
              </button>
              {!previewing && onLocked > 0 && (
                <span role="status" className="suggest-skips">
                  {onLocked} skipped: {onLocked === 1 ? "it" : "they"} would change a locked track.
                </span>
              )}
              {!previewing && overlapping > 0 && (
                <span role="status" className="suggest-skips">
                  {overlapping} skipped: {overlapping === 1 ? "it overlaps" : "they overlap"} an unlinked clip.
                </span>
              )}
              {previewing && (
                <span role="status">
                  {previewCutId
                    ? previewSkipped === "locked"
                      ? "Previewing one cut, which is skipped: it would change a clip on a locked track."
                      : previewSkipped === "overlap"
                        ? "Previewing one cut, which is skipped: it overlaps a clip not linked to its picture."
                        : "Previewing one cut."
                    : "Previewing: press Play to hear the chosen cuts."}
                </span>
              )}
            </div>
          )}
          {focus && focusPauses && focusPauses.sound !== "silent" && (
            <div className="suggest-audition" role="group" aria-label={`Listen around ${range(focus)}`}>
              <span>{range(focus)}</span>
              <button type="button" className="text-button" aria-pressed={shownAudition?.cleaned === false} disabled={auditionBusy !== null} onClick={() => void listen(false)}>
                Original
              </button>
              <button
                type="button"
                className="text-button"
                aria-pressed={shownAudition?.cleaned === true}
                disabled={auditionBusy !== null || !focusPauses.canClean}
                title={focusPauses.canClean ? "With background noise removed" : "Mixed sound can’t be cleaned"}
                onClick={() => void listen(true)}
              >
                Cleaned
              </button>
              {shownAudition && (
                <button type="button" className="text-button" onClick={stopAudition}>
                  Stop
                </button>
              )}
              {auditionBusy === focus.id && <span role="status">Preparing…</span>}
              {auditionError?.cutId === focus.id && <span role="alert">{auditionError.text}</span>}
              {shownAudition && <audio ref={audioRef} src={shownAudition.url} autoPlay aria-label={shownAudition.cleaned ? "Cleaned audio" : "Original audio"} />}
            </div>
          )}
          {soundHint && <p className="suggest-sound">{soundHint}</p>}
        </div>
      )}
    </section>
  );
}
