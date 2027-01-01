import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { flushSync } from "react-dom";
import "../editor/editor.css";
import "./recording.css";
import { beforeClose, settleFocus } from "../app/closing";
import { shortcutKey } from "../app/shortcutKey";
import { isComposing } from "../app/composing";
import { tip } from "../app/tip";
import Tips from "../app/Tips";
import { NoiseIcon } from "../app/icons";
import { MAX_BACKDROP_PRESETS } from "../settings/api";
import { chooseBackdropImage, saveBackdropPresetImage } from "../editor/api";
import BackdropPanel from "../editor/BackdropPanel";
import { BackdropIcon, CopyIcon, FitIcon, RedoIcon, TrashIcon, UndoIcon, ZoomInIcon, ZoomOutIcon } from "../editor/icons";
import { canRedo, canUndo, commit, initHistory, redo, undo, type History } from "../editor/history";
import { BACKDROP_FILLS, type Backdrop } from "../editor/model";
import { presetName } from "../editor/preferences";
import { newId } from "../editor/tools";
import { useBackdropImage } from "../editor/useBackdropImage";
import type { BackdropSources } from "../editor/flatten";
import {
  cancelExport,
  cancelTranscribe,
  chooseSubtitlesFile,
  exportRecording,
  onExportProgress,
  onTranscribeProgress,
  recordingInfo,
  recordingPickSource,
  recordingFrame,
  recordingProbe,
  recordingSource,
  recordingTranscribe,
  recordingTranscript,
  saveEdits,
  saveSubtitles,
  transcribeModel,
  type AudioKind,
  type ExportEntry,
  type ExportOverlayImage,
  type ExportProgress,
  type RecordingInfo,
  type RecordingSource,
  type TranscribeModel,
  type TranscribeProgress,
} from "./api";
import {
  canRemove,
  clipLength,
  clipStarts,
  clipsOf,
  duplicateClip,
  fitInside,
  insertClip,
  keepPlace,
  isGap,
  movedIndex,
  leaveGap,
  moveClip,
  newClipId,
  sequenceDuration,
  tagZoom,
  toSequence,
  toSource,
  zoomOnSource,
  zoomOwners,
  zoomsIn,
  zoomsWithin,
  type Clip,
  type ClipAt,
} from "./clips";
import ClipFilm from "./ClipFilm";
import ClipTrack, { MAIN_LANE_PX } from "./ClipTrack";
import CutMarks from "./CutMarks";
import CaptionPreview from "./CaptionPreview";
import CaptionTrack, { type CueSpan } from "./CaptionTrack";
import {
  CAPTION_LOOKS,
  CAPTION_POSITIONS,
  CAPTION_SIZES,
  cueOnSource,
  cuePng,
  cueShowings,
  shownText,
  withSpoken,
  cuesFromTranscript,
  DEFAULT_CUE_MS,
  emptyCaptions,
  MIN_CUE_MS,
  removeCue,
  replaceCue,
  showingAt,
  sortCues,
  styleOf,
  subtitleCues,
  tagCue,
  newCueId,
  withStyle,
  type Captions,
  type CaptionStyle,
  type Cue,
  type CueShowing,
} from "./captions";
import { AddClipIcon, CaptionsIcon, CutsIcon, GapIcon, LinkIcon, PauseIcon, PlayIcon, SplitIcon, UnlinkIcon } from "./icons";
import RecordingPicker from "./RecordingPicker";
import { frameStep, rangeLabel } from "./ruler";
import SidePanel from "./SidePanel";
import SuggestEditsPanel, { type ShownCuts } from "./SuggestEditsPanel";
import TrackAudio from "./TrackAudio";
import TrackMenu from "./TrackMenu";
import TrackRows from "./TrackRows";
import { addTrack, canSplitAt, clipPlaces, deleteTrackClip, exportAudio, flattenPicture, hasOverlay, heardClips, isLockedClip, isMain, isRefusal, linkClips, linkedIds, lockTrack, mainTrack, moveInTime, needsTracks, placeRecording, reconcile, removeTrack, renameTrack, rippleDelete, setClipSound, setTrackSound, splitAt, timelineOf, trackOf, trimLone, unlinkClips, withTimeline, type Timeline as Tracks, type TrackKind } from "./tracks";
import RecordingVideo from "./RecordingVideo";
import { chooseRecording, probeVideo, type SourceMeta } from "./sources";
import { clampTrim, emptyEdits, formatClock, formatTime, isWhole, parseEdits, serializeEdits, trimOf, type RecordingEdits, type Trim } from "./edits";
import ExportButton from "./ExportButton";
import { exportChoices, type ExportChoice } from "./exportChoices";
import { exportShare, stageText, timeLeftMs, timeLeftText, type ExportFormat, type ExportStart } from "./exportProgress";
import { exportLayers, paintUnderlay, recordingLayout } from "./layout";
import TrimStrip from "./TrimStrip";
import { nextStart, opened } from "./openOrder";
import { LoadingNotice, UnplayableNotice } from "./PreviewNotice";
import { Seeker } from "./seeker";
import { useBackdropPresets } from "./useBackdropPresets";
import { useFilmstrips } from "./useFilmstrips";
import { isEditingText, isTyping, onTimelineItem, takesSpace } from "./keys";
import { useReleased } from "./useReleased";
import { useStable } from "./useStable";
import VolumeControl from "./VolumeControl";
import type { Sound } from "./volume";
import Timeline, { type TimelineView } from "./Timeline";
import { maxZoom, stepScale, zoomFor, type TimelineScale } from "./timelineZoom";
import ZoomAreaPicker from "./ZoomAreaPicker";
import ZoomTrack from "./ZoomTrack";
import WaveformLanes from "./WaveformLanes";
import {
  addZoom,
  clampCentre,
  cursorAt,
  FULL_VIEW,
  MAX_ZOOM_SCALE,
  MIN_ZOOM_MS,
  MIN_ZOOM_SCALE,
  removeZoom,
  updateZoom,
  viewAt,
  viewTransform,
  zoomLabel,
  ZOOM_SCALE_STEP,
  type Zoom,
  type ZoomFocus,
} from "./zooms";

type SaveStatus = "idle" | "saving" | "saved" | "error";

type Panel = "recordings" | "suggest" | "backdrop" | "captions";

const PANEL_TITLES: Record<Panel, string> = {
  recordings: "Add a recording",
  suggest: "Suggested edits",
  backdrop: "Backdrop",
  captions: "Captions",
};

const NOTICE_MS = 5000;

const PREVIEW_BLOCKS_EDITS = "Stop the preview or apply the suggested cuts before editing.";

const EXPORT_BLOCKS_EDITS = "Wait for the export to finish before editing.";

const TRANSCRIBE_CANCELLED = "Transcribing cancelled";
const errorText = (err: unknown) => String(err instanceof Error ? err.message : err);
const CAPTION_STYLE_CONTROLS: { label: string; key: keyof CaptionStyle; options: { value: string; label: string }[] }[] = [
  { label: "Look", key: "look", options: CAPTION_LOOKS },
  { label: "Size", key: "size", options: CAPTION_SIZES },
  { label: "Position", key: "position", options: CAPTION_POSITIONS },
];

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

function keptOf(edits: RecordingEdits, durationMs: number): Trim {
  const only = edits.tracks && edits.clips?.length === 1 ? edits.clips[0] : null;
  return only && !isGap(only) ? { startMs: only.startMs, endMs: only.endMs } : trimOf(edits, durationMs);
}

const isJoined = (clips: Clip[], own: string) => clips.length > 1 || (clips.length === 1 && clips[0].source !== own);

function positionIn(clips: Clip[], own: string, ms: number, joinedView = false): ClipAt | null {
  if (clips.length === 0) return null;
  if (!joinedView && !isJoined(clips, own)) return { index: 0, clip: clips[0], sourceMs: ms };
  return toSource(clips, ms);
}

function timelineMs(clips: Clip[], own: string, index: number, sourceMs: number, joinedView = false): number {
  return joinedView || isJoined(clips, own) ? toSequence(clips, index, sourceMs) : sourceMs;
}

function spanOf(clips: Clip[], own: string, index: number, ownDurationMs: number, joinedView = false): { offset: number; low: number; high: number } {
  if (!joinedView && !isJoined(clips, own)) return { offset: 0, low: 0, high: ownDurationMs };
  const start = clipStarts(clips)[index] ?? 0;
  const clip = clips[index];
  return { offset: start - clip.startMs, low: start, high: start + clipLength(clip) };
}

function momentNear(clips: Clip[], index: number, sourceMs: number): { source: string; ms: number } | null {
  if (!isGap(clips[index])) return { source: clips[index].source, ms: sourceMs };
  const before = clips.slice(0, index).reverse().find((clip) => !isGap(clip));
  if (before) return { source: before.source, ms: before.endMs };
  const after = clips.slice(index).find((clip) => !isGap(clip));
  return after ? { source: after.source, ms: after.startMs } : null;
}

async function frameBehind(source: string, ms: number): Promise<BackdropSources["capture"]> {
  const image = await recordingFrame(source, ms)
    .then((frame) => createImageBitmap(frame))
    .catch((err: unknown) => Promise.reject(`could not read the picture for the blurred backdrop: ${errorText(err)}`));
  return { image, area: { x: 0, y: 0, width: image.width, height: image.height } };
}

const TICK_MS = 12;

const STILL_LOADING = "The recording is still loading. Try again in a moment.";

const LOCKED_CLIP = "That clip's track is locked. Unlock it first.";

const MIXED_SOUND_HINT = "Microphone and system sound in one track";

const SOURCE_NAMES: Record<AudioKind, string> = {
  microphone: "Microphone",
  system: "System sound",
  mixed: "Mixed sound",
};

const sourceNameOf = (kind: AudioKind) => SOURCE_NAMES[kind];
const sourceHintOf = (kind: AudioKind) => (kind === "mixed" ? MIXED_SOUND_HINT : undefined);

function SoundSources({ audio }: { audio: AudioKind[] }) {
  if (audio.length === 0) return null;
  if (audio.includes("mixed")) return <span title={MIXED_SOUND_HINT}>{SOURCE_NAMES.mixed}</span>;
  return <span>{audio.map((kind) => SOURCE_NAMES[kind]).join(" · ")}</span>;
}

function saveText(status: SaveStatus): string {
  switch (status) {
    case "saving":
      return "Saving…";
    case "saved":
      return "Edits saved";
    case "error":
      return "Could not save edits";
    default:
      return "";
  }
}

export default function RecordingEditor() {
  const [info, setInfo] = useState<RecordingInfo | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [history, setHistory] = useState<History<RecordingEdits>>(() => initHistory(emptyEdits()));
  const edits = history.present;
  const historyRef = useRef(history);
  const showHistory = useCallback((next: History<RecordingEdits>) => {
    historyRef.current = next;
    setHistory(next);
  }, []);
  const [readOnly, setReadOnly] = useState(false);
  const [saveStatus, setSaveStatus] = useState<SaveStatus>("idle");
  const [message, setMessage] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [panel, setPanel] = useState<Panel | null>(null);
  const [adding, setAdding] = useState<string | null>(null);

  const videoRef = useRef<HTMLVideoElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [meta, setMeta] = useState<Record<string, SourceMeta>>({});
  const [sourceInfo, setSourceInfo] = useState<Record<string, RecordingSource>>({});
  const [missing, setMissing] = useState<ReadonlySet<string>>(() => new Set());
  const requested = useRef(new Set<string>());
  const [clipDraft, setClipDraft] = useState<Clip[] | null>(null);
  const [suggestPreview, setSuggestPreview] = useState<Clip[] | null>(null);
  const [previewStop, setPreviewStop] = useState<{ clips: Clip[]; endMs: number; returnMs?: number } | null>(null);
  const [shownCuts, setShownCuts] = useState<ShownCuts | null>(null);
  const [cutFocusRequest, setCutFocusRequest] = useState<{ id: string } | null>(null);
  const [suggestTracks, setSuggestTracks] = useState<Tracks["tracks"] | null>(null);
  const [selectedClipId, setSelectedClipId] = useState<string | null>(null);
  const gapClockRef = useRef<{ at: number; ms: number } | null>(null);
  const throughGapRef = useRef(false);
  const pendingRef = useRef<{ source: string; sourceMs: number; play: boolean } | null>(null);
  const loadedRef = useRef<string | null>(null);
  const [seeker] = useState(() => new Seeker());
  const [unplayable, setUnplayable] = useState<ReadonlyMap<string, string | null>>(() => new Map());
  const [currentMs, setCurrentMs] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [timelineScale, setTimelineScale] = useState<TimelineScale>(null);
  const [timelineView, setTimelineView] = useState<TimelineView | null>(null);
  const timelineWidth = timelineView?.width ?? 0;
  const [frameTick, setFrameTick] = useState(0);

  const [trimDraft, setTrimDraft] = useState<Trim | null>(null);
  const [backdropDraft, setBackdropDraft] = useState<Backdrop | null | undefined>(undefined);
  const [zoomDraft, setZoomDraft] = useState<Zoom[] | null>(null);
  const [selectedZoomId, setSelectedZoomId] = useState<string | null>(null);
  const sideRef = useRef<HTMLDivElement>(null);
  const [captionDraft, setCaptionDraft] = useState<CueSpan | null>(null);
  const [selectedCueKey, setSelectedCueKey] = useState<string | null>(null);
  const [cueTextDraft, setCueTextDraft] = useState<string | null>(null);
  const captionFieldRef = useRef<HTMLInputElement>(null);
  const [captionFocus, setCaptionFocus] = useState(0);
  const [transcribing, setTranscribing] = useState<TranscribeProgress | null>(null);
  const [cancellingTranscribe, setCancellingTranscribe] = useState(false);
  const [confirmReplace, setConfirmReplace] = useState(false);
  const [captionsMessage, setCaptionsMessage] = useState<string | null>(null);
  const [model, setModel] = useState<TranscribeModel | null>(null);
  const [progress, setProgress] = useState<ExportProgress | null>(null);
  const [exportFormat, setExportFormat] = useState<ExportFormat>("mp4");
  const [exportStart, setExportStart] = useState<ExportStart | null>(null);
  const [exportNowMs, setExportNowMs] = useState(0);
  const [cancelling, setCancelling] = useState(false);
  const [cancelError, setCancelError] = useState<string | null>(null);
  const exporting = progress !== null;
  const suggestOpen = panel === "suggest";

  useEffect(() => {
    if (notice === null) return;
    const timer = window.setTimeout(() => setNotice(null), NOTICE_MS);
    return () => window.clearTimeout(timer);
  }, [notice]);

  const presets = useBackdropPresets(setNotice);

  useEffect(() => {
    let cancelled = false;
    let loading: Promise<RecordingInfo>;
    try {
      loading = recordingInfo();
    } catch (err) {
      loading = Promise.reject(err);
    }
    loading
      .then((loaded) => {
        if (cancelled) return;
        setInfo(loaded);
        try {
          showHistory(initHistory(parseEdits(loaded.edits)));
        } catch (err) {
          setReadOnly(true);
          setMessage(`The edits cannot be read, so they will not be saved: ${errorText(err)}`);
        }
      })
      .catch((err: unknown) => !cancelled && setLoadError(errorText(err)));
    return () => {
      cancelled = true;
    };
  }, [showHistory]);

  const own = info?.source ?? "";
  const ownMeta = meta[own] as SourceMeta | undefined;
  const durationMs = ownMeta?.durationMs ?? 0;
  const videoSize = useMemo(() => (ownMeta ? { width: ownMeta.width, height: ownMeta.height } : null), [ownMeta]);
  const backdrop = backdropDraft !== undefined ? backdropDraft : (edits.backdrop ?? null);
  const hasAudio = useCallback(
    (source: string) => (source === own ? (info?.audio.length ?? 0) > 0 : (sourceInfo[source]?.hasAudio ?? true)),
    [own, info, sourceInfo],
  );
  const sequenceClips = useMemo(() => clipsOf(edits, own, durationMs), [edits, own, durationMs]);
  const tracks = useMemo(() => timelineOf(edits, sequenceClips, hasAudio), [edits, sequenceClips, hasAudio]);
  const savedClips = tracks.main;
  const timelineKnown = durationMs > 0 || edits.clips !== undefined;
  const savedTrim = useMemo(() => keptOf(edits, durationMs), [edits, durationMs]);
  const [soundDraft, setSoundDraft] = useState<Tracks | null>(null);
  const soundTracks = soundDraft ?? tracks;
  const ownSound = useMemo(() => needsTracks(soundTracks, hasAudio), [soundTracks, hasAudio]);
  const shownTracks: Tracks = useMemo(
    () => (suggestPreview && suggestTracks ? { main: suggestPreview, tracks: suggestTracks } : soundTracks),
    [suggestPreview, suggestTracks, soundTracks],
  );
  const heardNow = useMemo(() => heardClips(shownTracks), [shownTracks]);
  const [trackSelection, setTrackSelection] = useState<ReadonlySet<string>>(() => new Set());
  const [selectedTrackId, setSelectedTrackId] = useState<string | null>(null);
  const clips = clipDraft ?? suggestPreview ?? savedClips;
  const overlay = hasOverlay(shownTracks);
  const joined = overlay || isJoined(clips, own);
  const sequenceMs = sequenceDuration(clips);
  const pictureOf = (list: Clip[], timeline: Tracks = shownTracks) => (hasOverlay(timeline) ? flattenPicture({ ...timeline, main: list }) : list);
  const picture = useMemo(() => (overlay ? flattenPicture({ ...shownTracks, main: clips }) : clips), [overlay, shownTracks, clips]);
  const timelineDuration = joined ? Math.max(sequenceMs, sequenceDuration(picture)) : durationMs;
  const at = positionIn(clips, own, currentMs, overlay);
  const shownAt = picture === clips ? at : positionIn(picture, own, currentMs, overlay);
  const onGap = shownAt ? isGap(shownAt.clip) : false;
  const shownMoment = shownAt ? momentNear(picture, shownAt.index, shownAt.sourceMs) : null;
  const currentSource = shownMoment?.source ?? own;
  const pathOf = (source: string): string | null => (!info ? null : source === own ? info.path : (sourceInfo[source]?.path ?? null));
  const previewSources = useMemo(
    () => [...new Set([...clips.filter((clip) => !isGap(clip)), ...tracks.tracks.flatMap((track) => (track.kind === "video" ? track.clips : []))].map((clip) => clip.source))].sort(),
    [clips, tracks],
  );
  const plannedAudio = useMemo(() => {
    const endMs = sequenceDuration(flattenPicture(tracks));
    return ownSound ? exportAudio(tracks).filter((clip) => clip.atMs < endMs) : null;
  }, [ownSound, tracks]);
  const plannedSources = useMemo(() => [...new Set(plannedAudio?.map((clip) => clip.source))], [plannedAudio]);
  const audioSources = useMemo(
    () => (ownSound ? [...new Set(heardClips(tracks).map((clip) => clip.source))] : []),
    [ownSound, tracks],
  );
  const named = useMemo(() => new Set([...previewSources, ...audioSources]).size > 1, [previewSources, audioSources]);
  const films = useFilmstrips(previewSources);
  const currentMeta = meta[currentSource] as SourceMeta | undefined;
  const isReady = (source: string) => meta[source] !== undefined || missing.has(source);
  const openSources = opened(previewSources, currentSource, isReady);
  const cursorOf = (source: string) => (source === own ? (info?.cursor ?? null) : (sourceInfo[source]?.cursor ?? null));
  const cursor = cursorOf(currentSource);
  const mainLocked = mainTrack(tracks).locked === true;
  const selectedClip = joined && !mainLocked ? (clips.find((clip) => clip.id === selectedClipId) ?? null) : null;
  const missingSource = previewSources.find((source) => missing.has(source)) ?? plannedSources.find((source) => missing.has(source));
  const audioOf = useCallback(
    (source: string) => (source === own ? (info?.audio ?? null) : (sourceInfo[source]?.audio ?? null)),
    [own, info, sourceInfo],
  );
  const separateMicrophone = (source: string) => (source === own ? (info?.separateMicrophone ?? false) : (sourceInfo[source]?.separateMicrophone ?? false));
  const canRemoveNoise = (plannedAudio ? plannedSources : previewSources).some(separateMicrophone);
  const removeNoise = edits.removeNoise ?? info?.removeNoise ?? false;
  const hatchedCuts = suggestOpen && !suggestPreview && !clipDraft && shownCuts ? shownCuts.cuts : [];
  const canExport = !suggestPreview && !missingSource && previewSources.every((source) => meta[source] !== undefined) && plannedSources.every((source) => pathOf(source) !== null);

  const allZooms = useMemo(() => edits.zooms ?? [], [edits.zooms]);
  const shown = useMemo(() => {
    const list: Zoom[] = [];
    const owner = new Map<string, number>();
    picture.forEach((clip, index) => {
      const { offset } = spanOf(picture, own, index, durationMs, overlay);
      const mine = joined ? zoomsWithin(allZooms, clip, own) : allZooms.filter((zoom) => zoomOnSource(zoom, own, own));
      for (const zoom of mine) {
        if (owner.has(zoom.id)) continue;
        owner.set(zoom.id, index);
        list.push({ ...zoom, startMs: zoom.startMs + offset, endMs: zoom.endMs + offset });
      }
    });
    return { list: list.sort((a, b) => a.startMs - b.startMs), owner };
  }, [picture, own, durationMs, joined, overlay, allZooms]);
  const zooms = zoomDraft ?? shown.list;
  const selectedZoom = zooms.find((zoom) => zoom.id === selectedZoomId) ?? null;

  const [transcribed, setTranscribed] = useState<Cue[]>([]);
  const untimedSources = [...new Set(edits.captions?.cues.filter((cue) => !cue.spoken).map((cue) => cue.source ?? own))].sort().join("\n");
  useEffect(() => {
    if (!own || !untimedSources) return;
    let cancelled = false;
    const read = untimedSources.split("\n").map(async (source) => {
      const transcript = await recordingTranscript(source).catch(() => null);
      return transcript ? cuesFromTranscript(transcript, source, own) : [];
    });
    void Promise.all(read).then((found) => !cancelled && setTranscribed(found.flat()));
    return () => {
      cancelled = true;
    };
  }, [own, untimedSources]);
  const captions: Captions = useMemo(() => {
    const saved = edits.captions ?? emptyCaptions();
    return transcribed.length > 0 ? { ...saved, cues: withSpoken(saved.cues, transcribed) } : saved;
  }, [edits.captions, transcribed]);
  const captionStyle: CaptionStyle = styleOf(edits.captions);
  const savedShowings = useMemo(() => cueShowings(captions.cues, clips, own, joined), [captions.cues, clips, own, joined]);
  const showings = captionDraft
    ? savedShowings.map((each) => (each.key === captionDraft.key ? { ...each, startMs: captionDraft.startMs, endMs: captionDraft.endMs } : each))
    : savedShowings;
  const selectedShowing = showings.find((each) => each.key === selectedCueKey) ?? null;
  const typedCueId = selectedShowing?.cue.id;
  const labelledShowings = useMemo(
    () => (cueTextDraft === null || !typedCueId ? showings : showings.map((each) => (each.cue.id === typedCueId ? { ...each, cue: { ...each.cue, text: cueTextDraft } } : each))),
    [showings, cueTextDraft, typedCueId],
  );
  const playheadCue = showingAt(showings, currentMs);
  const typedText = playheadCue?.key === selectedCueKey ? cueTextDraft : null;
  const playheadText = playheadCue ? shownText({ ...playheadCue.cue, text: typedText ?? playheadCue.cue.text }, playheadCue.heard) : "";
  const sequenceSources = [...new Set(clips.filter((clip) => !isGap(clip)).map((clip) => clip.source))];
  const trim = useMemo(
    () => (joined ? { startMs: 0, endMs: timelineDuration } : suggestPreview ? { startMs: clips[0].startMs, endMs: clips[0].endMs } : (trimDraft ?? savedTrim)),
    [joined, timelineDuration, suggestPreview, clips, trimDraft, savedTrim],
  );
  const layout = useMemo(() => (videoSize ? recordingLayout(videoSize, backdrop) : null), [videoSize, backdrop]);
  const backdropImageEl = useBackdropImage(backdrop?.fill === BACKDROP_FILLS.image ? (backdrop.image ?? null) : null);

  const savingRef = useRef<Promise<boolean>>(Promise.resolve(true));
  const save = useCallback(
    (next: RecordingEdits) => {
      if (readOnly) return;
      setSaveStatus("saving");
      let saving: Promise<void>;
      try {
        saving = saveEdits(serializeEdits(next));
      } catch (err) {
        saving = Promise.reject(err);
      }
      savingRef.current = saving.then(
        () => {
          setSaveStatus("saved");
          return true;
        },
        () => {
          setSaveStatus("error");
          return false;
        },
      );
    },
    [readOnly],
  );

  const commitEdits = useCallback(
    (change: (latest: RecordingEdits) => RecordingEdits, applying = false) => {
      const latest = historyRef.current;
      const next = change(latest.present);
      if (suggestPreview && !applying) {
        setNotice(PREVIEW_BLOCKS_EDITS);
        return false;
      }
      if (JSON.stringify(serializeEdits(next)) === JSON.stringify(serializeEdits(latest.present))) return false;
      if (exporting && !applying) {
        setNotice(EXPORT_BLOCKS_EDITS);
        return false;
      }
      showHistory(commit(latest, next));
      setNotice(null);
      if (!readOnly) setMessage(null);
      save(next);
      return true;
    },
    [exporting, readOnly, save, showHistory, suggestPreview],
  );

  const seek = (ms: number, list: Clip[] = clips, timeline?: Tracks) => {
    const video = videoRef.current;
    setCurrentMs(ms);
    const view = timeline ?? shownTracks;
    const pos = positionIn(list === clips && !timeline ? picture : pictureOf(list, view), own, ms, hasOverlay(view));
    if (!pos) return;
    if (isGap(pos.clip)) {
      pendingRef.current = null;
      gapClockRef.current = null;
      if (playing) {
        throughGapRef.current = true;
        video?.pause();
      }
      return;
    }
    const resume = throughGapRef.current && playing;
    throughGapRef.current = false;
    gapClockRef.current = null;
    if (video && loadedRef.current === pos.clip.source && video.dataset.source === pos.clip.source) {
      pendingRef.current = null;
      try {
        seeker.seek(video, pos.sourceMs / 1000);
      } catch {
      }
      if (resume && video.paused) {
        try {
          void video.play()?.catch(() => setPlaying(false));
        } catch {
          setPlaying(false);
        }
      }
    } else {
      pendingRef.current = { source: pos.clip.source, sourceMs: pos.sourceMs, play: pendingRef.current?.play ?? playing };
    }
  };

  useEffect(() => {
    if (!info) return;
    for (const source of new Set([...previewSources, ...audioSources])) {
      if (source === own || requested.current.has(source)) continue;
      requested.current.add(source);
      recordingSource(source)
        .then((found) => setSourceInfo((known) => ({ ...known, [source]: found })))
        .catch(() => setMissing((gone) => new Set(gone).add(source)));
    }
    if (!previewSources.includes(own) && !ownMeta && !requested.current.has(own)) {
      requested.current.add(own);
      probeVideo(info.path)
        .catch(() => recordingProbe(own))
        .then(({ durationMs, width, height }) => setMeta((known) => ({ ...known, [own]: { durationMs, width, height } })))
        .catch(() => setMissing((gone) => new Set(gone).add(own)));
    }
  }, [info, previewSources, audioSources, own, ownMeta]);

  const keepSelectable = (next: Tracks) => {
    const ids = new Set([...next.main, ...next.tracks.flatMap((track) => track.clips)].map((clip) => clip.id));
    const selectable = (id: string) => ids.has(id) && !isLockedClip(next, id);
    setSelectedClipId((id) => id && selectable(id) ? id : null);
    setTrackSelection((chosen) => new Set([...chosen].filter(selectable)));
  };

  const dropDrafts = () => {
    setTrimDraft(null);
    setZoomDraft(null);
    setClipDraft(null);
    setSoundDraft(null);
  };

  const commitTracks = (next: Tracks, applying = false, sound: (source: string) => boolean = hasAudio) => {
    setClipDraft(null);
    if (!timelineKnown) {
      setNotice(STILL_LOADING);
      return false;
    }
    if (
      (mainTrack(tracks).locked && JSON.stringify(tracks.main) !== JSON.stringify(next.main)) ||
      tracks.tracks.some((track) => track.locked && JSON.stringify(track.clips) !== JSON.stringify(next.tracks.find((each) => each.id === track.id)?.clips ?? []))
    ) {
      setNotice(LOCKED_CLIP);
      return false;
    }
    if (!commitEdits((latest) => withTimeline(latest, next, own, durationMs, sound), applying)) return false;
    keepSelectable(next);
    return true;
  };

  const sourceMs = (source: string) => meta[source]?.durationMs ?? 0;
  const allowed = (change: () => Tracks | null): Tracks | null => {
    if (mainTrack(tracks).locked) {
      setClipDraft(null);
      setNotice(`${mainTrack(tracks).name} is locked. Unlock it to change its clips.`);
      return null;
    }
    const result = change();
    if (!result) {
      setClipDraft(null);
      setNotice("That would put linked sound over another clip on its track. Unlink or move it first.");
      return null;
    }
    const lockedChanged = result.tracks.some((track) => {
      const before = tracks.tracks.find((each) => each.id === track.id);
      return (track.locked || before?.locked) && JSON.stringify(track.clips) !== JSON.stringify(before?.clips);
    });
    if (lockedChanged) {
      setClipDraft(null);
      setNotice("That would change linked clips on a locked track. Unlock it or unlink them first.");
      return null;
    }
    return result;
  };

  const commitClips = (next: Clip[], applying = false, sound: (source: string) => boolean = hasAudio, copyId?: string) => {
    const result = allowed(() => reconcile(tracks, next, sound, undefined, sourceMs, copyId));
    return result && commitTracks(result, applying, sound) ? result : null;
  };

  const ownPicture = !joined && !mainLocked && savedClips.length === 1 ? savedClips[0].id : null;
  const chosenIds = useMemo(
    () => new Set([...trackSelection, ...(selectedClipId ? [selectedClipId] : []), ...(ownPicture && trackSelection.size > 0 ? [ownPicture] : [])]),
    [trackSelection, selectedClipId, ownPicture],
  );
  const extraSelected = [...trackSelection].filter((id) => !savedClips.some((clip) => clip.id === id));
  const canDeleteExtra = extraSelected.length === 1 && !selectedClip && !selectedZoom && !selectedShowing;
  const canLink = chosenIds.size >= 2;
  const canUnlink = [...tracks.main, ...tracks.tracks.flatMap((track) => track.clips)].some((clip) => chosenIds.has(clip.id) && clip.link);
  const linkChosen = () => {
    if ([...chosenIds].some((id) => isLockedClip(tracks, id))) {
      setNotice(LOCKED_CLIP);
      return;
    }
    const next = linkClips(tracks, chosenIds);
    if (next) commitTracks(next);
    else setNotice("Link needs two or more clips, at most one of them on Video 1, that can line up without overlapping another clip.");
  };
  const unlinkChosen = () => {
    if ([...chosenIds].some((id) => isLockedClip(tracks, id))) setNotice(LOCKED_CLIP);
    else commitTracks(unlinkClips(tracks, chosenIds));
  };
  const trackEndMs = Math.max(sequenceDuration(savedClips), sequenceDuration(flattenPicture(tracks)));
  const seekSequencePlace = (next: Tracks, ms: number) => {
    const nextOverlay = hasOverlay(next);
    const end = sequenceDuration(pictureOf(next.main, next));
    const offset = nextOverlay || isJoined(next.main, own) ? 0 : next.main[0].startMs;
    seek(Math.min(ms, end) + offset, next.main, next);
  };

  const moveTrackClip = (id: string, atMs: number, toTrack?: string) => {
    const next = moveInTime(tracks, id, atMs, toTrack, trackEndMs);
    if (isRefusal(next)) setNotice(next.refused);
    else if (commitTracks(next)) seekSequencePlace(next, playheadSeqMs);
  };

  const removeExtraClip = () => {
    if (!canDeleteExtra || exporting) return;
    const next = deleteTrackClip(tracks, extraSelected[0]);
    if (isRefusal(next)) setNotice(next.refused);
    else if (commitTracks(next)) {
      seekSequencePlace(next, playheadSeqMs);
    }
  };

  const addTrackOf = (kind: TrackKind) => {
    const added = addTrack(tracks, kind);
    if (commitTracks(added.timeline) && kind === "video") setSelectedTrackId(added.id);
  };
  const removeTrackById = (id: string) => {
    const next = removeTrack(tracks, id);
    if (isRefusal(next)) setNotice(next.refused);
    else if (commitTracks(next) && selectedTrackId === id) setSelectedTrackId(null);
  };
  const leaveSoundTrack = () => setSelectedTrackId((id) => (tracks.tracks.find((track) => track.id === id)?.kind === "audio" ? null : id));
  const selectTrack = (id: string) => {
    if (selectedTrackId === id) {
      setSelectedTrackId(null);
      return;
    }
    setSelectedTrackId(id);
    if (tracks.tracks.find((track) => track.id === id)?.kind !== "audio") return;
    setSelectedClipId(null);
    setTrackSelection(new Set());
    setSelectedZoomId(null);
    setSelectedCueKey(null);
  };
  const selectTrackClip = (id: string, adding: boolean) => {
    if (isLockedClip(tracks, id)) return;
    leaveSoundTrack();
    setTrackSelection((chosen) => (adding ? new Set(chosen).add(id) : new Set([id])));
    if (!adding) setSelectedClipId(null);
    setSelectedZoomId(null);
    setSelectedCueKey(null);
  };

  const targetTrack = (() => {
    const chosen = selectedTrackId ?? (trackSelection.size === 1 ? trackOf(tracks, [...trackSelection][0])?.id : undefined);
    const track = tracks.tracks.find((each) => each.id === chosen);
    return track && track.kind === "video" && !isMain(track) ? track : null;
  })();

  const audioTracks = shownTracks.tracks.filter((track) => track.kind === "audio");
  const isSound = (id: string) => audioTracks.some((track) => track.clips.some((clip) => clip.id === id));
  const chosenSound = [...chosenIds].filter(isSound);
  const soundIds = new Set(chosenSound.length > 0 ? chosenSound : selectedClip ? [...linkedIds(tracks, selectedClip.id)].filter(isSound) : []);
  const soundClip = audioTracks.flatMap((track) => track.clips).find((clip) => soundIds.has(clip.id)) ?? null;
  const soundTrack = audioTracks.find((track) => track.id === selectedTrackId) ?? null;
  const withClipSound = (change: Sound) => setClipSound(tracks, soundIds, change);

  const pause = () => {
    if (pendingRef.current) pendingRef.current.play = false;
    throughGapRef.current = false;
    gapClockRef.current = null;
    videoRef.current?.pause();
    setPlaying(false);
  };

  const endSuggestPreview = (toMs?: number) => {
    if (!suggestPreview) return;
    setSuggestPreview(null);
    setNotice(null);
    seek(toMs ?? Math.min(currentMs, Math.max(sequenceDuration(savedClips), sequenceDuration(pictureOf(savedClips, tracks)))), savedClips, tracks);
    pause();
  };

  const latestRef = useRef({ savedClips, at, commitClips, seek, meta, tracks, targetTrack, commitTracks, hasAudio, playheadMs: 0 });
  useLayoutEffect(() => {
    latestRef.current = { savedClips, at, commitClips, seek, meta, tracks, targetTrack, commitTracks, hasAudio, playheadMs: joined ? currentMs : currentMs - trim.startMs };
  });

  const released = useReleased();
  const closeRecordings = () => setPanel((now) => (now === "recordings" ? null : now));

  const browseRecordings = async () => {
    if (!info) return;
    let picked: string | null;
    try {
      picked = await chooseRecording(info.recordingsFolder);
    } catch (err) {
      setNotice(`Could not choose a recording: ${errorText(err)}`);
      return;
    }
    if (picked) await addRecording(picked);
  };

  const addRecording = async (picked: string) => {
    if (exporting) return;
    setAdding(picked);
    try {
      const found = await recordingPickSource(picked);
      const name = found.source;
      const learned = latestRef.current.meta[name] ?? (await probeVideo(found.path).catch((err: unknown) => recordingProbe(name).catch(() => Promise.reject(err))));
      if (name !== own) setSourceInfo((known) => ({ ...known, [name]: found }));
      setMeta((known) => ({ ...known, [name]: { durationMs: learned.durationMs, width: learned.width, height: learned.height } }));
      requested.current.add(name);
      setMissing((gone) => {
        if (!gone.has(name)) return gone;
        const left = new Set(gone);
        left.delete(name);
        return left;
      });
      await released();
      flushSync(() => {
        settleDrafts();
        dropDrafts();
      });
      const latest = latestRef.current;
      const sound = (source: string) => source === name ? found.hasAudio : latest.hasAudio(source);
      if (latest.targetTrack) {
        const placed = placeRecording(latest.tracks, latest.targetTrack.id, { source: name, startMs: 0, endMs: learned.durationMs }, latest.playheadMs, sound);
        if (isRefusal(placed)) setNotice(placed.refused);
        else if (latest.commitTracks(placed.timeline, false, sound)) {
          latest.seek(latest.playheadMs, latest.savedClips, placed.timeline);
          closeRecordings();
          setTrackSelection(new Set([placed.id]));
          setSelectedClipId(null);
          setSelectedZoomId(null);
        }
        return;
      }
      const after = latest.at?.index ?? latest.savedClips.length - 1;
      const clip: Clip = { id: newClipId(), source: name, startMs: 0, endMs: learned.durationMs };
      const next = insertClip(latest.savedClips, after, clip);
      const committed = latest.commitClips(next, false, sound);
      if (!committed) return;
      closeRecordings();
      setTrackSelection(new Set());
      setSelectedClipId(clip.id);
      setSelectedZoomId(null);
      latest.seek(timelineMs(committed.main, own, after + 1, 0, hasOverlay(committed)), committed.main, committed);
    } catch (err) {
      setNotice(`Could not add ${fileName(picked)}: ${errorText(err)}`);
    } finally {
      setAdding(null);
    }
  };

  const moveSelectedClip = (by: number) => {
    if (!selectedClip) return;
    const from = clips.findIndex((clip) => clip.id === selectedClip.id);
    const next = moveClip(clips, selectedClip.id, from + by);
    if (next === clips) return;
    const committed = commitClips(next);
    if (!committed) return;
    const index = movedIndex(next, selectedClip.id, from + by);
    setSelectedClipId(next[index].id);
    seek(timelineMs(committed.main, own, index, committed.main[index].startMs, overlay), committed.main, committed);
  };

  const removeSelectedClip = () => {
    if (!selectedClip || !canRemove(clips, selectedClip.id)) return;
    const index = clips.findIndex((clip) => clip.id === selectedClip.id);
    const start = clipStarts(clips)[index];
    const rippled = rippleDelete(tracks, selectedClip.id);
    if (isRefusal(rippled)) {
      setNotice(rippled.refused);
      return;
    }
    const next = rippled.main;
    if (!commitTracks(rippled)) return;
    setSelectedClipId(null);
    const pos = toSource(next, Math.min(start, sequenceDuration(next)));
    if (pos) seek(timelineMs(next, own, pos.index, pos.sourceMs, hasOverlay(rippled)), next, rippled);
  };

  const leaveGapForSelected = () => {
    if (!selectedClip || !canRemove(clips, selectedClip.id)) return;
    if (isGap(selectedClip)) {
      removeSelectedClip();
      return;
    }
    const gapId = newClipId();
    const next = leaveGap(clips, selectedClip.id, gapId);
    if (next === clips) return;
    const committed = commitClips(next);
    if (!committed) return;
    seekSequencePlace(committed, playheadSeqMs);
    const gap = next.find((clip) => clip.id === gapId) ?? toSource(next, currentMs)?.clip;
    setSelectedClipId(gap && isGap(gap) ? gap.id : null);
  };

  const duplicateSelectedClip = () => {
    if (!selectedClip || isGap(selectedClip)) return;
    const copyId = newClipId();
    const next = duplicateClip(clips, selectedClip.id, copyId);
    if (next === clips) return;
    const committed = commitClips(next, false, hasAudio, copyId);
    if (!committed) return;
    setSelectedClipId(copyId);
    setSelectedZoomId(null);
    const index = next.findIndex((clip) => clip.id === copyId);
    seek(timelineMs(committed.main, own, index, committed.main[index].startMs, overlay), committed.main, committed);
  };

  const playheadSeqMs = joined || !at ? currentMs : toSequence(clips, at.index, at.sourceMs);
  const splitChosen = selectedClip?.id ?? [...trackSelection][0] ?? undefined;
  const splitTarget = !splitChosen
    ? undefined
    : clipPlaces(tracks).some((place) => place.id === splitChosen && place.atMs < playheadSeqMs && place.endMs > playheadSeqMs)
      ? splitChosen
      : at && !isGap(at.clip)
        ? at.clip.id
        : undefined;
  const canSplitHere = !exporting && durationMs > 0 && canSplitAt(tracks, playheadSeqMs, splitTarget);

  const splitAtPlayhead = () => {
    if (!canSplitHere) return;
    const next = splitAt(tracks, playheadSeqMs, splitTarget);
    if (!commitTracks(next)) return;
    if (at && next.main.length > tracks.main.length) seek(timelineMs(next.main, own, at.index + 1, at.sourceMs, overlay), next.main, next);
  };

  const commitTrim = (next: Trim) => {
    setTrimDraft(null);
    if (!timelineKnown) return;
    const fitted = clampTrim(next, durationMs);
    if (edits.tracks) {
      const shifted = allowed(() => trimLone(tracks, { ...savedClips[0], ...fitted }, hasAudio, sourceMs));
      if (!shifted || !commitTracks(shifted)) return;
      seek(Math.min(Math.max(currentMs, shifted.main[0].startMs), shifted.main[0].endMs), shifted.main, shifted);
    } else if (commitEdits((latest) => ({ ...latest, trim: isWhole(fitted, durationMs) ? null : fitted }))) {
      seek(Math.min(Math.max(currentMs, fitted.startMs), fitted.endMs));
    }
  };

  const stepHistory = (next: History<RecordingEdits>) => {
    if (next === historyRef.current || exporting) return;
    setNotice(null);
    if (!readOnly) setMessage(null);
    dropDrafts();
    setBackdropDraft(undefined);
    showHistory(next);
    save(next.present);
    if (durationMs > 0) {
      const nextClips = clipsOf(next.present, own, durationMs);
      const nextTracks = timelineOf(next.present, nextClips, hasAudio);
      keepSelectable(nextTracks);
      const nextOverlay = hasOverlay(nextTracks);
      const place = keepPlace(nextClips, at, playheadSeqMs, sequenceDuration(pictureOf(nextClips, nextTracks)));
      if (isJoined(nextClips, own) || nextOverlay) {
        seek(place, nextClips, nextTracks);
      } else {
        const kept = keptOf(next.present, durationMs);
        seek(Math.min(Math.max(nextClips[0].startMs + place, kept.startMs), kept.endMs), nextClips, nextTracks);
      }
    }
  };

  const undoEdit = () => (suggestPreview ? endSuggestPreview() : stepHistory(undo(historyRef.current)));
  const redoEdit = () => (suggestPreview ? setNotice(PREVIEW_BLOCKS_EDITS) : stepHistory(redo(historyRef.current)));

  const toggleRemoveNoise = () => {
    if (exporting || !canRemoveNoise) return;
    commitEdits((latest) => ({ ...latest, removeNoise: !removeNoise }));
  };

  const commitBackdrop = (next: Backdrop | null) => {
    setBackdropDraft(undefined);
    commitEdits((latest) => ({ ...latest, backdrop: next }));
  };

  const settleBackdrop = useStable(() => {
    if (backdropDraft !== undefined) commitBackdrop(backdropDraft);
  });

  const commitCaptions = (next: Captions, applying = false) => commitEdits((latest) => ({ ...latest, captions: { ...next, cues: sortCues(next.cues) } }), applying);

  const commitCueText = (showing: CueShowing, text: string) => {
    setCueTextDraft(null);
    if (text === showing.cue.text) return;
    commitCaptions({ ...captions, cues: replaceCue(captions.cues, { ...showing.cue, text }) });
  };

  const settleDrafts = useStable(() => {
    settleBackdrop();
    if (selectedShowing && cueTextDraft !== null) commitCueText(selectedShowing, cueTextDraft);
  });

  const showPanel = useStable((next: Panel | null) => {
    settleBackdrop();
    if (panel === "suggest") endSuggestPreview();
    setCutFocusRequest(null);
    setPanel(next);
  });
  const togglePanel = (next: Panel) => showPanel(panel === next ? null : next);
  const warnedForRef = useRef<RecordingEdits | null>(null);
  const escapePanel = () => (suggestPreview ? endSuggestPreview() : showPanel(null));

  useEffect(() => {
    const stop = beforeClose(async () => {
      flushSync(settleBackdrop);
      if (await savingRef.current) return true;
      const unsaved = historyRef.current.present;
      save(unsaved);
      if ((await savingRef.current) || warnedForRef.current === unsaved) return true;
      warnedForRef.current = unsaved;
      setNotice("Could not save your edits. Close again to discard them.");
      return false;
    });
    const onPageHide = () => {
      settleFocus();
      flushSync(settleBackdrop);
    };
    window.addEventListener("pagehide", onPageHide);
    return () => {
      stop();
      window.removeEventListener("pagehide", onPageHide);
    };
  }, [settleBackdrop, save]);

  const commitZooms = (next: Zoom[]) => {
    setZoomDraft(null);
    const before = new Map(shown.list.map((zoom) => [zoom.id, zoom]));
    const originals = new Map(allZooms.map((zoom) => [zoom.id, zoom]));
    const placed = next.flatMap((zoom): Zoom[] => {
      const index = shown.owner.get(zoom.id) ?? positionIn(picture, own, zoom.startMs, overlay)?.index ?? 0;
      const clip = picture[index];
      if (isGap(clip)) return [];
      const { offset, low, high } = spanOf(picture, own, index, durationMs, overlay);
      const was = before.get(zoom.id);
      const original = originals.get(zoom.id);
      const shownStart = Math.max(low, zoom.startMs);
      const shownEnd = Math.min(high, zoom.endMs);
      if (was && original) {
        const look = { ...original, scale: zoom.scale, focus: zoom.focus };
        const startBy = shownStart - Math.max(low, was.startMs);
        const endBy = shownEnd - Math.min(high, was.endMs);
        if (startBy === endBy) return [{ ...look, startMs: original.startMs + startBy, endMs: original.endMs + endBy }];
        return [{ ...look, startMs: startBy === 0 ? original.startMs : shownStart - offset, endMs: endBy === 0 ? original.endMs : shownEnd - offset }];
      }
      const startMs = shownStart - offset;
      const endMs = shownEnd - offset;
      if (endMs - startMs < Math.min(MIN_ZOOM_MS, high - low)) return [];
      return [tagZoom({ ...zoom, startMs, endMs }, clip.source, own)];
    });
    const kept = allZooms.filter((zoom) => !shown.owner.has(zoom.id));
    return commitEdits((latest) => ({ ...latest, zooms: [...kept, ...placed].sort((a, b) => a.startMs - b.startMs) }));
  };

  const keepsZoomOwner = (zoom: Zoom, index: number) => {
    const { offset } = spanOf(picture, own, index, durationMs, overlay);
    const { source } = picture[index];
    const placed = tagZoom({ ...zoom, startMs: zoom.startMs - offset, endMs: zoom.endMs - offset }, source, own);
    const covered = allZooms.some((other) => other.id !== zoom.id && zoomOnSource(other, source, own) && other.startMs < placed.endMs && other.endMs > placed.startMs);
    return !covered && zoomOwners(picture, [placed], own).get(zoom.id) === index;
  };

  const zoomAt = (ms: number) => {
    const target = positionIn(picture, own, ms, overlay);
    if (!target || isGap(target.clip)) return null;
    const { high, low, offset } = spanOf(picture, own, target.index, durationMs, overlay);
    if (joined && high - low < MIN_ZOOM_MS) return null;
    const mine = joined
      ? zoomsIn(allZooms, target.clip, own).map((zoom) => ({ ...zoom, startMs: zoom.startMs + offset, endMs: zoom.endMs + offset }))
      : zooms;
    const added = addZoom(mine, ms, joined ? high : timelineDuration);
    if (!added || added.zoom.startMs < low) return null;
    if (joined && !keepsZoomOwner(added.zoom, target.index)) return null;
    return added;
  };
  const canAddZoom = timelineDuration > 0 && zoomAt(currentMs) !== null;

  const pointedAt = (zoom: Zoom, ms: number): Zoom => {
    const target = positionIn(picture, own, ms, overlay);
    if (!target) return zoom;
    const { offset } = spanOf(picture, own, target.index, durationMs, overlay);
    const pointer = cursorAt(cursorOf(target.clip.source), zoom.startMs - offset);
    if (!pointer) return zoom;
    const [x, y] = clampCentre(pointer, zoom.scale);
    return { ...zoom, focus: { kind: "area", x, y } };
  };

  const addZoomAt = (ms: number) => {
    const added = zoomAt(ms);
    if (!added) {
      setNotice("There is no room for a zoom there.");
      return;
    }
    if (!commitZooms([...zooms, pointedAt(added.zoom, ms)])) return;
    clearOthers("zoom");
    setSelectedZoomId(added.zoom.id);
    seek(Math.min(Math.max(added.zoom.startMs + 1, trim.startMs), trim.endMs));
  };

  const setZoomFocus = (zoom: Zoom, kind: ZoomFocus["kind"]) => {
    if (zoom.focus.kind === kind) return;
    const index = shown.owner.get(zoom.id) ?? shownAt?.index ?? 0;
    const { offset } = spanOf(picture, own, index, durationMs, overlay);
    const [x, y] = clampCentre(cursorAt(cursorOf(picture[index]?.source ?? own), zoom.startMs - offset) ?? [0.5, 0.5], zoom.scale);
    commitZooms(updateZoom(zooms, zoom.id, { focus: kind === "cursor" ? { kind: "cursor" } : { kind: "area", x, y } }));
  };

  const setZoomScale = (zoom: Zoom, scale: number, keep: boolean) => {
    let next = updateZoom(zooms, zoom.id, { scale });
    if (zoom.focus.kind === "area") {
      const [x, y] = clampCentre([zoom.focus.x, zoom.focus.y], scale);
      next = updateZoom(next, zoom.id, { focus: { kind: "area", x, y } });
    }
    if (keep) commitZooms(next);
    else setZoomDraft(next);
  };

  const deleteZoom = (zoom: Zoom) => {
    setSelectedZoomId(null);
    commitZooms(removeZoom(zooms, zoom.id));
  };

  const setZoomArea = (zoom: Zoom, x: number, y: number, keep: boolean) => {
    const next = updateZoom(zooms, zoom.id, { focus: { kind: "area", x, y } });
    if (keep) commitZooms(next);
    else setZoomDraft(next);
  };

  const handingOn = () => {
    const now = playRef.current;
    const video = videoRef.current;
    if (throughGapRef.current) return true;
    if (!now.joined || !now.at || !video) return false;
    if (pendingRef.current) return pendingRef.current.play;
    return now.at.index < now.clips.length - 1 && (video.ended || video.currentTime * 1000 >= now.at.clip.endMs);
  };

  const startVideo = useCallback((video: HTMLVideoElement) => {
    const failed = () => {
      if (video === videoRef.current) setPlaying(false);
    };
    try {
      void video.play()?.catch(failed);
    } catch {
      failed();
    }
  }, []);

  const play = () => {
    const video = videoRef.current;
    if (joined) {
      const from = currentMs >= timelineDuration - 50 ? 0 : currentMs;
      if (from !== currentMs) seek(0);
      const pos = positionIn(picture, own, from, overlay);
      if (pos && isGap(pos.clip)) {
        throughGapRef.current = true;
        gapClockRef.current = null;
        setPlaying(true);
        return;
      }
      if (pendingRef.current) {
        pendingRef.current.play = true;
        return;
      }
    } else if (video) {
      const now = seeker.timeOf(video) * 1000;
      if (now < trim.startMs || now >= trim.endMs - 50) seek(trim.startMs);
    }
    if (video) startVideo(video);
  };

  const toggle = () => (playing ? pause() : play());

  const playFrom = (list: Clip[], ms: number, timeline?: Tracks) => {
    if (playing) return;
    const pos = timeline ? positionIn(pictureOf(list, timeline), own, ms, hasOverlay(timeline)) : positionIn(list, own, ms);
    if (pos && isGap(pos.clip)) {
      throughGapRef.current = true;
      gapClockRef.current = null;
      setPlaying(true);
    } else if (pendingRef.current) {
      pendingRef.current.play = true;
    } else if (videoRef.current) {
      startVideo(videoRef.current);
    }
  };

  const stopAt = previewStop && previewStop.clips === suggestPreview ? previewStop.endMs : null;
  const stopReturnMs = previewStop?.returnMs;
  const stopRef = useRef<{ atMs: number; end: () => void } | null>(null);

  const endRef = useRef(trim.endMs);
  const playRef = useRef({ clips: picture, joined, own, at: shownAt, ms: currentMs });
  useLayoutEffect(() => {
    endRef.current = trim.endMs;
    playRef.current = { clips: picture, joined, own, at: shownAt, ms: currentMs };
    stopRef.current =
      stopAt === null
        ? null
        : {
            atMs: stopAt,
            end: () => endSuggestPreview(stopReturnMs),
          };
  });
  useEffect(() => {
    if (!playing) return;
    let frame = 0;
    const enter = (video: HTMLVideoElement | null, index: number, start: number): boolean => {
      const now = playRef.current;
      const next = now.clips[index + 1] as Clip | undefined;
      if (!next) {
        throughGapRef.current = false;
        gapClockRef.current = null;
        video?.pause();
        setCurrentMs(sequenceDuration(now.clips));
        setPlaying(false);
        stopRef.current?.end();
        return false;
      }
      playRef.current = { ...now, at: { index: index + 1, clip: next, sourceMs: next.startMs }, ms: start };
      setCurrentMs(start);
      if (isGap(next)) {
        throughGapRef.current = true;
        gapClockRef.current = { at: performance.now(), ms: start };
        video?.pause();
        return true;
      }
      throughGapRef.current = false;
      gapClockRef.current = null;
      if (video && next.source === loadedRef.current) {
        seeker.seek(video, next.startMs / 1000);
        if (video.paused) startVideo(video);
      } else {
        pendingRef.current = { source: next.source, sourceMs: next.startMs, play: true };
      }
      return true;
    };
    let tickedAt = -Infinity;
    const step = (frameAt: number) => {
      const tick = (ms: number) => {
        if (frameAt - tickedAt < TICK_MS) return;
        tickedAt = frameAt;
        setCurrentMs(ms);
      };
      const stop = stopRef.current;
      if (stop && playRef.current.ms >= stop.atMs) {
        stop.end();
        return;
      }
      const video = videoRef.current;
      const gapNow = playRef.current;
      if (gapNow.joined && gapNow.at && isGap(gapNow.at.clip)) {
        if (video && !video.paused) {
          throughGapRef.current = true;
          video.pause();
        }
        const time = performance.now();
        const clock = gapClockRef.current && gapClockRef.current.ms <= gapNow.ms ? gapClockRef.current : { at: time, ms: gapNow.ms };
        gapClockRef.current = clock;
        const ms = clock.ms + (time - clock.at);
        const start = clipStarts(gapNow.clips)[gapNow.at.index];
        const end = start + clipLength(gapNow.at.clip);
        if (ms < end) {
          playRef.current = { ...gapNow, ms };
          tick(ms);
        } else if (!enter(video, gapNow.at.index, end)) {
          return;
        }
        frame = requestAnimationFrame(step);
        return;
      }
      if (!video) {
        frame = requestAnimationFrame(step);
        return;
      }
      const ms = seeker.timeOf(video) * 1000;
      const now = playRef.current;
      if (now.joined && now.at) {
        const { index, clip } = now.at;
        if (pendingRef.current || video.dataset.source !== clip.source) {
          frame = requestAnimationFrame(step);
          return;
        }
        if (ms >= clip.endMs || video.ended) {
          if (index === now.clips.length - 1) {
            video.pause();
            setCurrentMs(sequenceDuration(now.clips));
            stopRef.current?.end();
            return;
          }
          if (!enter(video, index, clipStarts(now.clips)[index + 1])) return;
        } else {
          tick(toSequence(now.clips, index, ms));
        }
        frame = requestAnimationFrame(step);
        return;
      }
      if (ms >= endRef.current) {
        video.pause();
        seeker.seek(video, endRef.current / 1000);
        setCurrentMs(endRef.current);
        stopRef.current?.end();
        return;
      }
      tick(ms);
      frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
    return () => cancelAnimationFrame(frame);
  }, [playing, startVideo, seeker]);

  const onVideoFailure = useCallback((source: string, message: string) => {
    if (videoRef.current?.dataset.source === source || pendingRef.current?.source === source) {
      pendingRef.current = null;
      setPlaying(false);
    }
    recordingProbe(source)
      .then(({ durationMs, width, height, install }) => {
        setMeta((known) => ({ ...known, [source]: { durationMs, width, height } }));
        setUnplayable((known) => new Map(known).set(source, install));
      })
      .catch(() => {
        setMissing((gone) => new Set(gone).add(source));
        setMessage(message);
      });
  }, []);

  const onMediaReady = (video: HTMLVideoElement) => {
    const source = video.dataset.source ?? own;
    const duration = Number.isFinite(video.duration) ? Math.round(video.duration * 1000) : 0;
    const known = meta[source];
    const { videoWidth: width, videoHeight: height } = video;
    if (duration > 0 && width > 0 && height > 0 && (known?.durationMs !== duration || known.width !== width || known.height !== height)) {
      setMeta((previous) => ({ ...previous, [source]: { durationMs: duration, width, height } }));
    }
    if (width > 0 && unplayable.has(source)) setUnplayable((given) => new Map([...given].filter(([each]) => each !== source)));
    if (video !== videoRef.current) return;
    const pending = pendingRef.current;
    if (pending && pending.source !== source) return;
    if (!pending && loadedRef.current === source) return;
    loadedRef.current = source;
    pendingRef.current = null;
    const sourceMs = pending?.sourceMs ?? (joined ? shownAt?.sourceMs ?? 0 : keptOf(edits, duration).startMs);
    try {
      seeker.seek(video, sourceMs / 1000);
    } catch {
      pendingRef.current = { source, sourceMs, play: pending?.play ?? false };
      return;
    }
    if (!pending && !joined) setCurrentMs(sourceMs);
    if (pending?.play) startVideo(video);
  };

  const stepPlayhead = (key: string, large: boolean) => {
    const back = key === "ArrowLeft" || key === "Home";
    const from = Math.min(Math.max(currentMs, trim.startMs), trim.endMs);
    const to =
      key === "Home" ? trim.startMs : key === "End" ? trim.endMs : large ? from + (back ? -1000 : 1000) : frameStep(from, back ? -1 : 1, info?.fps || 30);
    seek(Math.min(Math.max(to, trim.startMs), trim.endMs));
    pause();
  };

  const keysRef = useRef({
    toggle,
    stepPlayhead,
    escapePanel,
    undoEdit,
    redoEdit,
    moveSelectedClip,
    removeSelectedClip,
    leaveGapForSelected,
    duplicateSelectedClip,
    splitAtPlayhead,
    endSuggestPreview,
    removeExtraClip,
    canDeleteExtra: false,
    hasClip: false,
    previewing: false,
    panelOpen: false,
    hasSelection: false,
    clearSelection: () => {},
  });
  const clearSelection = () => {
    setSelectedTrackId(null);
    setSelectedClipId(null);
    setTrackSelection(new Set());
    setSelectedZoomId(null);
    setSelectedCueKey(null);
    setSoundDraft(null);
    setZoomDraft(null);
    const focused = document.activeElement;
    if (onTimelineItem(focused)) focused.blur();
  };
  useEffect(() => {
    keysRef.current = {
      toggle,
      stepPlayhead,
      escapePanel,
      undoEdit,
      redoEdit,
      moveSelectedClip,
      removeSelectedClip,
      leaveGapForSelected,
      duplicateSelectedClip,
      splitAtPlayhead,
      endSuggestPreview,
      removeExtraClip,
      canDeleteExtra: canDeleteExtra && !exporting,
      hasClip: selectedClip !== null && !selectedZoom && !selectedShowing && !exporting,
      previewing: suggestPreview !== null,
      panelOpen: panel !== null,
      hasSelection: chosenIds.size > 0 || selectedTrackId !== null || selectedZoom !== null || selectedShowing !== null,
      clearSelection,
    };
  });
  const reachedByTabRef = useRef(false);
  useEffect(() => {
    const onTab = (event: KeyboardEvent) => {
      if (event.key === "Tab") reachedByTabRef.current = true;
    };
    const onPress = () => {
      reachedByTabRef.current = false;
    };
    window.addEventListener("keydown", onTab, true);
    window.addEventListener("pointerdown", onPress, true);
    return () => {
      window.removeEventListener("keydown", onTab, true);
      window.removeEventListener("pointerdown", onPress, true);
    };
  }, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const mod = event.ctrlKey || event.metaKey;
      const key = shortcutKey(event);
      if (event.key === "Escape" && !event.defaultPrevented && !isEditingText(event.target) && (keysRef.current.previewing || keysRef.current.panelOpen)) {
        event.preventDefault();
        keysRef.current.escapePanel();
        return;
      }
      if (event.key === "Escape" && !event.defaultPrevented && !isEditingText(event.target) && (keysRef.current.hasSelection || onTimelineItem(event.target))) {
        event.preventDefault();
        keysRef.current.clearSelection();
        return;
      }
      if (mod && !event.altKey && (key === "z" || key === "y")) {
        if (isEditingText(event.target)) return;
        event.preventDefault();
        if (key === "y" || event.shiftKey) keysRef.current.redoEdit();
        else keysRef.current.undoEdit();
        return;
      }
      if (event.defaultPrevented) return;
      if (mod && !event.altKey && !event.shiftKey && key === "d" && keysRef.current.hasClip && !isTyping(event.target)) {
        event.preventDefault();
        keysRef.current.duplicateSelectedClip();
        return;
      }
      if (!mod && !event.altKey && !event.shiftKey && key === "s" && !isTyping(event.target)) {
        event.preventDefault();
        keysRef.current.splitAtPlayhead();
        return;
      }
      if (keysRef.current.canDeleteExtra && !mod && !event.altKey && !event.shiftKey && !isTyping(event.target) && (event.key === "Delete" || event.key === "Backspace")) {
        event.preventDefault();
        keysRef.current.removeExtraClip();
        return;
      }
      if (keysRef.current.hasClip && !mod && !isTyping(event.target)) {
        if (event.altKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
          event.preventDefault();
          keysRef.current.moveSelectedClip(event.key === "ArrowLeft" ? -1 : 1);
          return;
        }
        if (!event.altKey && (event.key === "Delete" || event.key === "Backspace")) {
          event.preventDefault();
          if (event.shiftKey) keysRef.current.leaveGapForSelected();
          else keysRef.current.removeSelectedClip();
          return;
        }
      }
      if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key) && !event.defaultPrevented && !mod && !event.altKey && !isTyping(event.target)) {
        event.preventDefault();
        keysRef.current.stepPlayhead(event.key, event.shiftKey);
        return;
      }
      if (event.key !== " " || event.defaultPrevented || takesSpace(event.target, reachedByTabRef.current)) return;
      event.preventDefault();
      keysRef.current.toggle();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (panel !== "backdrop") return;
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !sideRef.current?.contains(event.target)) settleBackdrop();
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [panel, settleBackdrop]);

  useLayoutEffect(() => {
    if (captionFocus === 0) return;
    captionFieldRef.current?.focus();
    captionFieldRef.current?.select();
  }, [captionFocus]);

  const sources = useCallback(
    (): BackdropSources => {
      const video = videoRef.current;
      return {
        capture: video && currentMeta ? { image: video, area: { x: 0, y: 0, width: currentMeta.width, height: currentMeta.height } } : null,
        image: backdropImageEl,
      };
    },
    [currentMeta, backdropImageEl],
  );

  const exportSources = async (fill: Backdrop["fill"]): Promise<BackdropSources> => {
    const video = videoRef.current;
    const drawable = video && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && !unplayable.has(currentSource);
    if (fill !== BACKDROP_FILLS.blur || drawable) return sources();
    return { capture: await frameBehind(currentSource, shownMoment?.ms ?? 0) };
  };

  const blurTick = backdrop?.fill === BACKDROP_FILLS.blur ? frameTick : 0;
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !layout || !backdrop) return;
    canvas.width = layout.width;
    canvas.height = layout.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    try {
      paintUnderlay(ctx, layout, backdrop, sources());
    } catch {
    }
  }, [layout, backdrop, sources, blurTick]);

  const savePreset = async () => {
    const current = edits.backdrop;
    if (!current || !presets.presetsRef.current || presets.presetsRef.current.length >= MAX_BACKDROP_PRESETS) return;
    let saved = current;
    if (current.fill === BACKDROP_FILLS.image && current.image) {
      try {
        saved = { ...current, image: await saveBackdropPresetImage(current.image) };
      } catch (err) {
        setNotice(`Could not save the preset: ${errorText(err)}`);
        return;
      }
    }
    const id = newId();
    presets.change((list) => (list.length >= MAX_BACKDROP_PRESETS ? list : [...list, { id, name: presetName(list), backdrop: saved }]));
    if (saved === current) return;
    settleBackdrop();
    const now = historyRef.current.present.backdrop;
    if (now && now.fill === current.fill && now.image === current.image) commitBackdrop({ ...now, image: saved.image });
  };

  const cueRoom = (key: string) => {
    const showing = savedShowings.find((each) => each.key === key);
    if (!showing) return { low: 0, high: timelineDuration };
    const clip = spanOf(clips, own, showing.index, durationMs, overlay);
    let low = clip.low;
    let high = clip.high;
    for (const other of savedShowings) {
      if (other.key === key || other.index !== showing.index || other.cue.id === showing.cue.id) continue;
      if (other.endMs <= showing.startMs) low = Math.max(low, other.endMs);
      else if (other.startMs >= showing.endMs) high = Math.min(high, other.startMs);
    }
    return { low, high };
  };

  const commitCueSpan = (span: CueSpan) => {
    setCaptionDraft(null);
    const showing = savedShowings.find((each) => each.key === span.key);
    if (!showing) return;
    const startDelta = span.startMs - showing.startMs;
    const endDelta = span.endMs - showing.endMs;
    if (startDelta === 0 && endDelta === 0) return;
    const { offset } = spanOf(clips, own, showing.index, durationMs, overlay);
    const { cue } = showing;
    const next =
      startDelta === endDelta
        ? { ...cue, startMs: cue.startMs + startDelta, endMs: cue.endMs + endDelta }
        : {
            ...cue,
            startMs: startDelta === 0 ? cue.startMs : span.startMs - offset,
            endMs: endDelta === 0 ? cue.endMs : span.endMs - offset,
          };
    if (next.endMs <= next.startMs) return;
    commitCaptions({ ...captions, cues: replaceCue(captions.cues, next) });
  };

  const deleteShowing = (key: string) => {
    const showing = savedShowings.find((each) => each.key === key);
    if (!showing) return;
    setSelectedCueKey(null);
    setCueTextDraft(null);
    commitCaptions({ ...captions, cues: removeCue(captions.cues, showing.cue.id) });
  };

  const addCueAt = (ms: number) => {
    const target = positionIn(clips, own, ms, overlay);
    if (!target || isGap(target.clip) || (overlay && ms >= sequenceMs)) {
      setNotice(overlay ? "Captions go on clips on Video 1." : "Captions go on clips, not gaps.");
      return;
    }
    if (showings.some((each) => ms >= each.startMs && ms < each.endMs)) return;
    const { offset, low, high } = spanOf(clips, own, target.index, durationMs, overlay);
    const near = showings.filter((each) => each.index === target.index);
    const next = Math.min(high, ...near.filter((each) => each.startMs > ms).map((each) => each.startMs));
    const before = Math.max(low, ...near.filter((each) => each.startMs <= ms).map((each) => each.endMs));
    const startMs = Math.max(before, Math.min(ms, next - MIN_CUE_MS));
    const endMs = Math.min(next, startMs + DEFAULT_CUE_MS);
    if (endMs - startMs < MIN_CUE_MS) {
      setNotice("There is no room for a caption there.");
      return;
    }
    const cue: Cue = tagCue({ id: newCueId(), startMs: startMs - offset, endMs: endMs - offset, text: "" }, target.clip.source, own);
    if (!commitCaptions({ ...captions, cues: [...captions.cues, cue] })) return;
    const clip = clips[target.index];
    clearOthers("cue");
    setSelectedCueKey(joined ? `${cue.id}@${clip.id}` : cue.id);
    seek(Math.min(Math.max(startMs, trim.startMs), trim.endMs));
    pause();
    setCueTextDraft("");
    setCaptionFocus((count) => count + 1);
  };

  const toggleBurnIn = () => commitCaptions({ ...captions, burnIn: !captions.burnIn });

  const setCaptionStyle = (change: Partial<CaptionStyle>) => commitCaptions(withStyle(captions, change));

  const savedSubtitles = useMemo(() => subtitleCues(captions.cues, savedClips, own), [captions.cues, savedClips, own]);

  const saveSubtitlesNow = async () => {
    if (!info || savedSubtitles.length === 0) return;
    setCaptionsMessage(null);
    try {
      const path = await chooseSubtitlesFile(info.fileName);
      if (!path) return;
      await saveSubtitles(path, savedSubtitles);
      setCaptionsMessage(`Saved ${fileName(path)}`);
    } catch (err) {
      setCaptionsMessage(`Could not save subtitles: ${errorText(err)}`);
    }
  };

  const replaceCues = useStable((cues: Cue[], done: string[], all: boolean, before: Cue[]) => {
    const changed = cueTextDraft !== null || JSON.stringify(captions.cues) !== JSON.stringify(before);
    if (changed && captions.cues.length > 0) return false;
    const kept = all ? [] : captions.cues.filter((cue) => !done.some((source) => cueOnSource(cue, source, own)));
    commitCaptions({ ...captions, cues: [...kept, ...cues] }, true);
    return true;
  });
  const transcribeCancelledRef = useRef(false);

  const transcribe = async (confirmed: boolean) => {
    if (transcribing || readOnly) return;
    if (captions.cues.length > 0 && !confirmed) {
      setConfirmReplace(true);
      return;
    }
    setConfirmReplace(false);
    setCaptionsMessage(null);
    transcribeCancelledRef.current = false;
    setTranscribing({ source: "", stage: "transcribe", done: 0, total: 0 });
    let unlisten: (() => void) | null = null;
    const before = captions.cues;
    const cues: Cue[] = [];
    const done: string[] = [];
    try {
      unlisten = await onTranscribeProgress(setTranscribing).catch(() => null);
      const stopIfCancelled = () => {
        if (transcribeCancelledRef.current) throw new Error(TRANSCRIBE_CANCELLED);
      };
      for (const source of sequenceSources) {
        stopIfCancelled();
        let transcript = await recordingTranscript(source);
        if (!transcript) {
          stopIfCancelled();
          transcript = await recordingTranscribe(source);
        }
        cues.push(...cuesFromTranscript(transcript, source, own, newCueId, meta[source]?.durationMs || undefined));
        done.push(source);
      }
      if (cues.length === 0) {
        setCaptionsMessage("No sound to transcribe. Double-click the caption row to add captions by hand.");
        return;
      }
      if (!replaceCues(cues, done, true, before)) {
        setConfirmReplace(true);
        showPanel("captions");
        return;
      }
      setCaptionsMessage(`Made ${cues.length} caption${cues.length === 1 ? "" : "s"}.`);
    } catch (err) {
      const kept = cues.length > 0 && !replaceCues(cues, done, false, before);
      const reason = errorText(err);
      setCaptionsMessage(`${reason === TRANSCRIBE_CANCELLED ? reason : `Could not transcribe: ${reason}`}${kept ? ". The captions you changed meanwhile were kept." : ""}`);
    } finally {
      unlisten?.();
      setTranscribing(null);
      setCancellingTranscribe(false);
    }
  };

  const stopTranscribe = async () => {
    transcribeCancelledRef.current = true;
    setCancellingTranscribe(true);
    try {
      await cancelTranscribe();
    } catch (err) {
      setCaptionsMessage(`Could not cancel: ${errorText(err)}`);
      setCancellingTranscribe(false);
    }
  };

  const captionOverlays = async (shape: { x: number; y: number; videoWidth: number; videoHeight: number }): Promise<ExportOverlayImage[]> => {
    if (!captions.burnIn) return [];
    const overlays: ExportOverlayImage[] = [];
    for (const { cue, heard, startMs, endMs } of cueShowings(captions.cues, savedClips, own, true)) {
      const painted = await cuePng(shownText(cue, heard), captionStyle, shape.videoWidth, shape.videoHeight);
      if (!painted) continue;
      overlays.push({ startMs, endMs, x: shape.x + painted.box.x, y: shape.y + painted.box.y, width: painted.box.width, height: painted.box.height, png: painted.png });
    }
    return overlays;
  };

  const stopExport = async () => {
    setCancelling(true);
    setCancelError(null);
    try {
      await cancelExport();
    } catch (err) {
      setCancelError(`Could not cancel export: ${errorText(err)}`);
      setCancelling(false);
    }
  };

  const showProgress = (next: ExportProgress, format: ExportFormat, nowMs: number) => {
    if (next.done > 0) setExportStart((start) => start ?? { atMs: nowMs, share: exportShare(next, format) });
    setExportNowMs(nowMs);
    setProgress(next);
  };

  const exportNow = async ({ format, maxSide }: ExportChoice) => {
    if (!videoSize || !layout || exporting || !canExport) return;
    pause();
    setMessage(null);
    setCancelError(null);
    setExportFormat(format);
    setExportStart(null);
    setProgress({ stage: "frames", done: 0, total: 0 });
    let unlisten: (() => void) | null = null;
    try {
      unlisten = await onExportProgress((next) => showProgress(next, format, performance.now())).catch(() => null);
      const shape = recordingLayout(videoSize, edits.backdrop, maxSide);
      const layers = edits.backdrop ? await exportLayers(shape, edits.backdrop, await exportSources(edits.backdrop.fill)) : null;
      const picture = flattenPicture(tracks);
      const owners = zoomOwners(picture, allZooms, own);
      const exportClips = picture.map((clip, index): ExportEntry => {
        if (isGap(clip)) return { gapMs: clipLength(clip) };
        const size = meta[clip.source];
        const box = clip.source === own ? { x: 0, y: 0, width: shape.videoWidth, height: shape.videoHeight } : fitInside(size.width, size.height, shape.videoWidth, shape.videoHeight);
        return {
          source: clip.source,
          startMs: clip.startMs,
          endMs: clip.endMs,
          sourceWidth: size.width,
          sourceHeight: size.height,
          ...box,
          zooms: (joined ? zoomsWithin(allZooms, clip, own).filter((zoom) => owners.get(zoom.id) === index) : allZooms.filter((zoom) => zoomOnSource(zoom, own, own))).map((zoom) => {
            const sent = { ...zoom };
            delete sent.source;
            return sent;
          }),
        };
      });
      const overlays = await captionOverlays(shape);
      const saved = await exportRecording(
        {
          clips: exportClips,
          width: shape.width,
          height: shape.height,
          x: shape.x,
          y: shape.y,
          videoWidth: shape.videoWidth,
          videoHeight: shape.videoHeight,
          backdropBytes: 0,
          removeNoise,
          ...(format === "gif" ? { format } : {}),
          ...(plannedAudio ? { audio: plannedAudio } : {}),
        },
        layers,
        overlays,
      );
      setMessage(`Exported ${fileName(saved)}`);
    } catch (err) {
      const reason = errorText(err);
      setMessage(reason === "Export cancelled" ? reason : `Export failed: ${reason}`);
    } finally {
      setCancelling(false);
      unlisten?.();
      setProgress(null);
    }
  };

  const clearOthers = (keep: "clip" | "zoom" | "cue") => {
    leaveSoundTrack();
    if (keep !== "clip") {
      setSelectedClipId(null);
      setTrackSelection(new Set());
    }
    if (keep !== "zoom") setSelectedZoomId(null);
    if (keep !== "cue") setSelectedCueKey(null);
  };
  const trackView = timelineView?.track ?? null;
  const editCaption = useCallback(() => setCaptionFocus((count) => count + 1), []);
  const rows = {
    playheadAt: useStable(() => (joined ? currentMs : currentMs - trim.startMs)),
    select: useStable(selectTrackClip),
    selectTrack: useStable(selectTrack),
    move: useStable(moveTrackClip),
    rename: useStable((id: string, name: string) => void commitTracks(renameTrack(tracks, id, name))),
    lock: useStable((id: string, locked: boolean) => void commitTracks(lockTrack(tracks, id, locked))),
    sound: useStable((id: string, change: Sound) => void commitTracks(setTrackSound(tracks, id, change))),
    remove: useStable(removeTrackById),
    selectClip: useStable((id: string, adding?: boolean) => {
      if (isLockedClip(tracks, id)) return;
      if (adding) {
        setTrackSelection((chosen) => new Set(chosen).add(id));
        return;
      }
      clearOthers("clip");
      setSelectedClipId(id);
      setTrackSelection(new Set());
    }),
    trimClips: useStable((next: Clip[]) => {
      const committed = commitClips(next);
      const pos = committed && at ? committed.main.findIndex((clip) => clip.id === at.clip.id) : -1;
      if (committed && pos >= 0 && at) seek(timelineMs(committed.main, own, pos, at.sourceMs, overlay), committed.main, committed);
    }),
    moveMainClip: useStable((id: string, to: number) => {
      const next = moveClip(clips, id, to);
      if (next === clips) return;
      const committed = commitClips(next);
      if (!committed) return;
      const index = movedIndex(next, id, to);
      setSelectedClipId(next[index].id);
      seek(timelineMs(committed.main, own, index, committed.main[index].startMs, overlay), committed.main, committed);
    }),
    seekKept: useStable((ms: number) => seek(Math.min(Math.max(ms, trim.startMs), trim.endMs))),
    zoomRoom: useStable((id: string) => spanOf(picture, own, shown.owner.get(id) ?? 0, durationMs, overlay)),
    canPlaceZoom: useStable((zoom: Zoom) => keepsZoomOwner(zoom, shown.owner.get(zoom.id) ?? 0)),
    selectZoom: useStable((id: string | null) => {
      if (id) clearOthers("zoom");
      setSelectedZoomId(id);
    }),
    commitZooms: useStable((next: Zoom[]) => void commitZooms(next)),
    addZoom: useStable(addZoomAt),
    selectCue: useStable((key: string | null) => {
      if (key !== selectedCueKey) setCueTextDraft(null);
      if (key) clearOthers("cue");
      setSelectedCueKey(key);
    }),
    cueRoom: useStable(cueRoom),
    commitCue: useStable(commitCueSpan),
    deleteCue: useStable(deleteShowing),
    addCue: useStable(addCueAt),
  };

  if (loadError) {
    return (
      <main className="editor recording-editor">
      <Tips />
        <p className="recording-error" role="alert">
          Could not open the recording: {loadError}
        </p>
      </main>
    );
  }

  const share = (part: number, whole: number) => `${(part / whole) * 100}%`;
  const clipMs = joined ? timelineDuration : trim.endMs - trim.startMs;
  const fit =
    layout && currentMeta && currentSource !== own ? fitInside(currentMeta.width, currentMeta.height, layout.videoWidth, layout.videoHeight) : null;
  const fitStyle = fit && layout ? { left: share(fit.x, layout.videoWidth), top: share(fit.y, layout.videoHeight), width: share(fit.width, layout.videoWidth), height: share(fit.height, layout.videoHeight) } : { inset: 0 };
  const exportedShare = progress ? exportShare(progress, exportFormat) : 0;
  const percent = Math.floor(exportedShare * 100);
  const exportText = progress ? `${stageText(progress.stage)} ${percent}%` : "";
  const exportLeft = timeLeftText(timeLeftMs(exportStart, exportNowMs, exportedShare));
  const status = exporting ? exportText : (message ?? saveText(saveStatus));
  const zoomPointer = selectedZoom && cursorOf(picture[shown.owner.get(selectedZoom.id) ?? shownAt?.index ?? 0]?.source ?? own);
  const picking = selectedZoom?.focus.kind === "area" && !playing && !exporting && (!overlay || (shownAt && shown.owner.get(selectedZoom.id) === shownAt.index));
  const zoomLimit = maxZoom(timelineDuration, timelineWidth);
  const shownZoom = zoomFor(timelineScale, timelineDuration, timelineWidth);
  const currentOffset = shownAt ? spanOf(picture, own, shownAt.index, durationMs, overlay).offset : 0;
  const currentZooms = zooms
    .filter((zoom) => !joined || (shown.owner.get(zoom.id) ?? positionIn(picture, own, zoom.startMs, overlay)?.index) === shownAt?.index)
    .map((zoom) => ({ ...zoom, startMs: zoom.startMs - currentOffset, endMs: zoom.endMs - currentOffset }));
  const view = picking ? FULL_VIEW : viewAt(currentZooms, shownAt?.sourceMs ?? currentMs, cursor);
  const frameStyle = layout
    ? {
        left: share(layout.x, layout.width),
        top: share(layout.y, layout.height),
        width: share(layout.videoWidth, layout.width),
        height: share(layout.videoHeight, layout.height),
        borderRadius: `${share(layout.radius, layout.videoWidth)} / ${share(layout.radius, layout.videoHeight)}`,
      }
    : undefined;

  const canOpenPanels = info !== null && !exporting;
  const singleClip = !joined && durationMs > 0 ? films[own] : undefined;
  const cutMarks =
    hatchedCuts.length > 0 ? (
      <CutMarks
        clips={clips}
        durationMs={timelineDuration}
        offsetMs={joined ? 0 : trim.startMs}
        cuts={hatchedCuts}
        focusedId={shownCuts?.focusId ?? null}
        onFocus={(id) => setCutFocusRequest({ id })}
      />
    ) : null;

  return (
    <main className="editor recording-editor">
      <Tips />
      <header className="editor-topbar">
        <div className="bar-group">
          <button type="button" className="icon-button" onClick={undoEdit} disabled={(!canUndo(history) && !suggestPreview) || exporting} aria-label="Undo" title={tip("Undo", "Mod+Z")}>
            <UndoIcon />
          </button>
          <button type="button" className="icon-button" onClick={redoEdit} disabled={!canRedo(history) || suggestPreview !== null || exporting} aria-label="Redo" title={tip("Redo", "Mod+Shift+Z")}>
            <RedoIcon />
          </button>
        </div>
        <div className="bar-group">
          <button
            type="button"
            className="text-button"
            aria-expanded={panel === "recordings"}
            onClick={() => togglePanel("recordings")}
            disabled={!canOpenPanels || readOnly}
            title={targetTrack ? `Add a recording to ${targetTrack.name}` : "Add a recording"}
          >
            <AddClipIcon />
            <span className="bar-label">Recording</span>
          </button>
          <TrackMenu disabled={readOnly || exporting || durationMs <= 0} onAdd={addTrackOf} />
          <button
            type="button"
            className="text-button"
            onClick={splitAtPlayhead}
            disabled={!canSplitHere}
            title={canSplitHere ? tip("Split", "S") : "Too near a clip’s edge to split"}
          >
            <SplitIcon />
            <span className="bar-label">Split</span>
          </button>
          <button
            type="button"
            className="text-button"
            onClick={() => addZoomAt(currentMs)}
            disabled={!canAddZoom || exporting}
            title={canAddZoom ? "Add a zoom" : onGap ? "No clip here to zoom" : "No room for a zoom here"}
          >
            <ZoomInIcon />
            <span className="bar-label">Zoom</span>
          </button>
        </div>
        <div className="bar-group">
          <button
            type="button"
            className="text-button"
            aria-expanded={suggestOpen}
            onClick={() => togglePanel("suggest")}
            disabled={!canOpenPanels || readOnly || durationMs <= 0}
            title="Find pauses to cut"
          >
            <CutsIcon />
            <span className="bar-label">Suggest edits</span>
          </button>
          <button
            type="button"
            className="text-button"
            aria-expanded={panel === "captions"}
            data-on={captions.cues.length > 0 ? "true" : undefined}
            disabled={!canOpenPanels}
            title="Captions"
            onClick={() => {
              if (panel !== "captions") {
                transcribeModel()
                  .then(setModel)
                  .catch(() => setModel(null));
              }
              togglePanel("captions");
            }}
          >
            <CaptionsIcon />
            <span className="bar-label">Captions</span>
          </button>
          <button
            type="button"
            className="text-button"
            aria-expanded={panel === "backdrop"}
            data-on={backdrop ? "true" : undefined}
            disabled={exporting}
            title="Backdrop"
            onClick={() => {
              if (panel !== "backdrop") presets.refresh();
              togglePanel("backdrop");
            }}
          >
            <BackdropIcon />
            <span className="bar-label">Backdrop</span>
          </button>
          <button
            type="button"
            className="icon-button"
            aria-label="Remove background noise"
            aria-pressed={canRemoveNoise && removeNoise}
            disabled={!canRemoveNoise || exporting}
            title={!canRemoveNoise ? "No separate microphone sound to clean" : removeNoise ? "Noise is removed on export" : "Remove noise on export"}
            onClick={toggleRemoveNoise}
          >
            <NoiseIcon size={18} />
          </button>
        </div>
        <div className="bar-group end">
          <ExportButton
            choices={videoSize ? exportChoices(videoSize, edits.backdrop) : []}
            durationMs={clipMs}
            exporting={exporting}
            disabled={!videoSize || exporting || !canExport}
            title={missingSource ? `${missingSource} is missing` : "Export beside the original"}
            onExport={(choice) => void exportNow(choice)}
          />
        </div>
      </header>
      <div className="recording-workspace">
        <div className="recording-stage-area">
          {unplayable.has(currentSource) ? (
            <UnplayableNotice install={unplayable.get(currentSource) ?? null} />
          ) : (
            !currentMeta && !missing.has(currentSource) && <LoadingNotice />
          )}
          <div
            className="recording-stage"
            data-testid="recording-stage"
            data-framed={backdrop ? "true" : undefined}
            style={layout ? ({ aspectRatio: `${layout.width} / ${layout.height}`, "--stage-ratio": layout.width / layout.height } as CSSProperties) : undefined}
          >
            {backdrop && <canvas ref={canvasRef} className="recording-backdrop" aria-hidden="true" />}
            <div className="recording-frame" style={frameStyle} data-joined={joined ? "true" : undefined}>
              <div className="recording-fit" style={fitStyle} data-gap={onGap ? "true" : undefined} data-testid="recording-fit">
              {openSources.map((source) => {
                const path = pathOf(source);
                if (!path) return null;
                const active = source === currentSource;
                return (
                  <RecordingVideo
                    key={path}
                    path={path}
                    source={source}
                    active={active}
                    activeRef={videoRef}
                    silent={ownSound}
                    restAtMs={active ? null : nextStart(picture, shownAt?.index ?? -1, source)}
                    onReady={onMediaReady}
                    onFailure={onVideoFailure}
                    style={{ transform: viewTransform(view) }}
                    onPlay={active ? () => setPlaying(true) : undefined}
                    onPause={active ? () => { if (!handingOn()) setPlaying(false); } : undefined}
                    onEnded={active ? () => { if (!handingOn()) setPlaying(false); } : undefined}
                    onSeeked={active ? (event) => {
                      seeker.settled(event.currentTarget);
                      setFrameTick((tick) => tick + 1);
                    } : undefined}
                    onTimeUpdate={active ? (event) => {
                      if (playing || pendingRef.current || onGap) return;
                      const ms = seeker.timeOf(event.currentTarget) * 1000;
                      setCurrentMs(joined && shownAt ? toSequence(picture, shownAt.index, ms) : ms);
                    } : undefined}
                    onClick={active ? toggle : undefined}
                  />
                );
              })}
              {ownSound && previewSources.every(isReady) && <TrackAudio clips={heardNow} pathOf={pathOf} currentMs={joined ? currentMs : currentMs - trim.startMs} playing={playing} />}
              {picking && selectedZoom?.focus.kind === "area" && (
                <ZoomAreaPicker
                  scale={selectedZoom.scale}
                  x={selectedZoom.focus.x}
                  y={selectedZoom.focus.y}
                  onPreview={(x, y) => setZoomArea(selectedZoom, x, y, false)}
                  onCommit={(x, y) => setZoomArea(selectedZoom, x, y, true)}
                />
              )}
              </div>
              {layout && !onGap && playheadText.trim() && (
                <CaptionPreview text={playheadText} style={captionStyle} width={layout.videoWidth} height={layout.videoHeight} />
              )}
            </div>
          </div>
          {notice !== null && (
            <p className="recording-notice" role="alert" key={notice}>
              {notice}
            </p>
          )}
        </div>
        {panel && info && !exporting && (
          <div className="recording-side-slot" ref={sideRef}>
            <SidePanel title={PANEL_TITLES[panel]} onEscape={escapePanel} onClose={() => showPanel(null)}>
              {panel === "recordings" && (
                <RecordingPicker own={own} busy={adding} onPick={(path) => void addRecording(path)} onBrowse={() => void browseRecordings()} />
              )}
              {panel === "backdrop" && (
                  <BackdropPanel
                    backdrop={backdrop}
                    still={false}
                    docked
                    start={presets.lastBackdrop}
                    onPreview={setBackdropDraft}
                    onCommit={commitBackdrop}
                    onPickImage={chooseBackdropImage}
                    presets={presets.presets}
                    onSavePreset={() => void savePreset()}
                    onPresetsChange={presets.change}
                  />
              )}
              {panel === "captions" && (
                <section className="captions-panel" role="dialog" aria-label="Captions">
                  {transcribing ? (
                    <>
                      <p role="status">
                        {transcribing.stage === "download" ? "Downloading the speech model…" : "Transcribing…"}
                        {transcribing.total > 0 ? ` ${Math.round((transcribing.done / transcribing.total) * 100)}%` : ""}
                      </p>
                      <div
                        className="recording-progress"
                        role="progressbar"
                        aria-label="Transcribe progress"
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={transcribing.total > 0 ? Math.round((transcribing.done / transcribing.total) * 100) : 0}
                      >
                        <div style={{ width: `${transcribing.total > 0 ? (transcribing.done / transcribing.total) * 100 : 0}%` }} />
                      </div>
                      <button type="button" className="text-button" disabled={cancellingTranscribe} onClick={() => void stopTranscribe()}>
                        {cancellingTranscribe ? "Cancelling…" : "Cancel"}
                      </button>
                    </>
                  ) : confirmReplace ? (
                    <>
                      <p>Replace the {captions.cues.length} caption{captions.cues.length === 1 ? "" : "s"} with new ones? Your corrections are lost.</p>
                      <div className="captions-actions">
                        <button type="button" className="primary" onClick={() => void transcribe(true)}>
                          Replace captions
                        </button>
                        <button type="button" className="text-button" onClick={() => setConfirmReplace(false)}>
                          Keep them
                        </button>
                      </div>
                    </>
                  ) : (
                    <>
                      <p>
                        Transcribes each recording in the sequence on this computer; nothing leaves it.
                        {model?.downloaded ? "" : ` First Grab-it downloads the speech model once${model ? `, ${Math.round(model.bytes / 1_000_000)} MB` : ""}.`}
                      </p>
                      <button type="button" className="primary" disabled={readOnly || sequenceSources.length === 0} onClick={() => void transcribe(false)}>
                        Transcribe
                      </button>
                    </>
                  )}
                  {captionsMessage && <p role="status">{captionsMessage}</p>}
                  <label>
                    <input type="checkbox" checked={captions.burnIn} disabled={readOnly || exporting} onChange={toggleBurnIn} /> Burn in captions
                  </label>
                  {CAPTION_STYLE_CONTROLS.map(({ label, key, options }) => (
                    <div className="captions-style" key={key}>
                      <span id={`caption-${key}`}>{label}</span>
                      <div className="bar-group segmented" role="group" aria-labelledby={`caption-${key}`}>
                        {options.map((option) => (
                          <button
                            key={option.value}
                            type="button"
                            aria-pressed={captionStyle[key] === option.value}
                            disabled={readOnly || exporting}
                            onClick={() => setCaptionStyle({ [key]: option.value } as Partial<CaptionStyle>)}
                          >
                            {option.label}
                          </button>
                        ))}
                      </div>
                    </div>
                  ))}
                  <button
                    type="button"
                    className="text-button"
                    disabled={savedSubtitles.length === 0 || exporting}
                    title={savedSubtitles.length === 0 ? "No captions to save" : "Save as SRT or WebVTT"}
                    onClick={() => void saveSubtitlesNow()}
                  >
                    Save subtitles…
                  </button>
                </section>
              )}
              {panel === "suggest" && (
                <SuggestEditsPanel
                  clips={savedClips}
                  own={own}
                  previewing={suggestPreview !== null}
                  tracks={tracks.tracks}
                  onPreview={(next, fromMs, endMs, returnMs, cutTracks) => {
                    if (!next) {
                      endSuggestPreview();
                      return;
                    }
                    const previewTracks: Tracks = cutTracks ? { main: next, tracks: cutTracks } : tracks;
                    const previewJoined = isJoined(next, own) || hasOverlay(previewTracks);
                    const onTimeline = (ms: number) => (previewJoined ? ms : next[0].startMs + ms);
                    setClipDraft(null);
                    setSuggestPreview(next);
                    setSuggestTracks(cutTracks ?? null);
                    const lastMs = previewJoined ? Math.max(sequenceDuration(next), sequenceDuration(pictureOf(next, previewTracks))) : next[0].endMs;
                    const savedTimeline = (ms: number) => (isJoined(savedClips, own) || hasOverlay(tracks) ? ms : savedClips[0].startMs + ms);
                    setPreviewStop(
                      endMs === undefined ? null : { clips: next, endMs: Math.min(onTimeline(endMs), lastMs), returnMs: returnMs === undefined ? undefined : savedTimeline(returnMs) },
                    );
                    const from = onTimeline(fromMs ?? 0);
                    seek(from, next, previewTracks);
                    if (endMs !== undefined) playFrom(next, from, previewTracks);
                  }}
                  onShowCuts={setShownCuts}
                  focusRequest={cutFocusRequest}
                  onApply={(next, cutTracks) => {
                    const result = cutTracks ? { main: next, tracks: cutTracks } : null;
                    const committed = result ? (commitTracks(result, true) ? result : null) : commitClips(next, true);
                    if (!committed) return;
                    setSuggestPreview(null);
                    seekSequencePlace(committed, playheadSeqMs);
                    if (suggestPreview) pause();
                    setCutFocusRequest(null);
                    setPanel(null);
                  }}
                />
              )}
            </SidePanel>
          </div>
        )}
      </div>
      <div className="recording-transport">
        <div className="transport-play">
          <button type="button" className="icon-button" onClick={toggle} disabled={!videoSize || unplayable.has(currentSource)} aria-label={playing ? "Pause" : "Play"} title={tip(playing ? "Pause" : "Play", "Space")}>
            {playing ? <PauseIcon /> : <PlayIcon />}
          </button>
          <span className="recording-time" aria-label="Time">
            <span>{formatClock(Math.min(Math.max(currentMs - trim.startMs, 0), clipMs))}</span> / {formatClock(clipMs)}
          </span>
        </div>
        <div className="transport-selection">
          {selectedShowing ? (
            <div className="bar-group caption-controls" role="group" aria-label="Caption">
              <input
                ref={captionFieldRef}
                type="text"
                className="caption-text-field"
                aria-label="Caption text"
                placeholder="Type the caption"
                value={cueTextDraft ?? selectedShowing.cue.text}
                disabled={exporting || readOnly}
                onChange={(event) => setCueTextDraft(event.target.value)}
                onBlur={(event) => commitCueText(selectedShowing, event.target.value)}
                onKeyDown={(event) => {
                  if (isComposing(event.nativeEvent)) return;
                  if (event.key === "Enter") event.currentTarget.blur();
                  if (event.key === "Escape") setCueTextDraft(null);
                }}
              />
              <button type="button" className="icon-button" aria-label="Delete caption" title={tip("Delete caption", "Delete")} onClick={() => deleteShowing(selectedShowing.key)} disabled={exporting}>
                <TrashIcon />
              </button>
            </div>
          ) : selectedZoom ? (
            <div className="bar-group zoom-controls" role="group" aria-label={zoomLabel(selectedZoom)}>
              <div className="bar-group segmented" role="group" aria-label="Zoom on">
                <button type="button" aria-pressed={selectedZoom.focus.kind === "area"} onClick={() => setZoomFocus(selectedZoom, "area")} disabled={exporting}>
                  Area
                </button>
                <button
                  type="button"
                  aria-pressed={selectedZoom.focus.kind === "cursor"}
                  onClick={() => setZoomFocus(selectedZoom, "cursor")}
                  disabled={exporting || (!zoomPointer && selectedZoom.focus.kind !== "cursor")}
                  title={zoomPointer ? undefined : "This recording has no pointer track"}
                >
                  Follow cursor
                </button>
              </div>
              <label className="zoom-scale">
                <span className="bar-label">Scale</span>
                <input
                  type="range"
                  aria-label="Zoom scale"
                  min={MIN_ZOOM_SCALE}
                  max={MAX_ZOOM_SCALE}
                  step={ZOOM_SCALE_STEP}
                  value={selectedZoom.scale}
                  disabled={exporting}
                  onChange={(event) => setZoomScale(selectedZoom, Number(event.target.value), false)}
                  onPointerUp={() => setZoomScale(selectedZoom, selectedZoom.scale, true)}
                  onKeyUp={() => setZoomScale(selectedZoom, selectedZoom.scale, true)}
                  onBlur={() => zoomDraft && commitZooms(zoomDraft)}
                />
                <output>{selectedZoom.scale}×</output>
              </label>
              <button type="button" className="icon-button" aria-label="Delete zoom" title={tip("Delete zoom", "Delete")} onClick={() => deleteZoom(selectedZoom)} disabled={exporting}>
                <TrashIcon />
              </button>
            </div>
          ) : (
            <>
              {selectedClip && (
                <div className="bar-group" role="group" aria-label={isGap(selectedClip) ? "Gap" : `Clip ${selectedClip.source}`}>
                  {!isGap(selectedClip) && (
                    <button type="button" className="text-button" onClick={duplicateSelectedClip} disabled={exporting} title={tip("Duplicate", "Mod+D")}>
                      <CopyIcon />
                      <span className="bar-label">Duplicate</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="text-button"
                    onClick={removeSelectedClip}
                    disabled={exporting || !canRemove(clips, selectedClip.id)}
                    title={canRemove(clips, selectedClip.id) ? tip(isGap(selectedClip) ? "Close the gap" : "Delete and close up", "Delete") : "The last clip cannot be deleted"}
                  >
                    <TrashIcon />
                    <span className="bar-label">Delete</span>
                  </button>
                  {!isGap(selectedClip) && (
                    <button
                      type="button"
                      className="text-button"
                      onClick={leaveGapForSelected}
                      disabled={exporting || !canRemove(clips, selectedClip.id)}
                      title={canRemove(clips, selectedClip.id) ? tip("Delete and leave a gap", "Shift+Delete") : "The last clip cannot be deleted"}
                    >
                      <GapIcon />
                      <span className="bar-label">Leave gap</span>
                    </button>
                  )}
                </div>
              )}
              {(soundClip || soundTrack) && (
                <VolumeControl
                  key={soundClip?.id ?? soundTrack?.id}
                  label={soundClip ? "Clip" : (soundTrack?.name ?? "")}
                  sound={soundClip ?? soundTrack ?? {}}
                  disabled={!timelineKnown || exporting || readOnly || suggestPreview !== null || [...soundIds].some((id) => isLockedClip(tracks, id))}
                  onPreview={(change) => setSoundDraft(change && (soundClip ? withClipSound(change) : soundTrack && setTrackSound(tracks, soundTrack.id, change)))}
                  onCommit={(change) => {
                    if (soundClip) commitTracks(withClipSound(change));
                    else if (soundTrack) commitTracks(setTrackSound(tracks, soundTrack.id, change));
                  }}
                />
              )}
              {(canLink || canUnlink) && (
                <div className="bar-group" role="group" aria-label="Links">
                  <button type="button" className="text-button" onClick={linkChosen} disabled={!canLink || exporting} title="Edit these clips together">
                    <LinkIcon />
                    <span className="bar-label">Link</span>
                  </button>
                  <button type="button" className="text-button" onClick={unlinkChosen} disabled={!canUnlink || exporting} title="Edit these clips on their own">
                    <UnlinkIcon />
                    <span className="bar-label">Unlink</span>
                  </button>
                </div>
              )}
              {canDeleteExtra && (
                <button type="button" className="icon-button" aria-label="Delete track clip" title={tip("Delete", "Delete")} onClick={removeExtraClip} disabled={exporting}>
                  <TrashIcon />
                </button>
              )}
            </>
          )}
        </div>
        <div className="timeline-zoom" role="group" aria-label="Timeline zoom">
          <button
            type="button"
            className="icon-button"
            onClick={() => setTimelineScale(stepScale(timelineScale, -1, timelineDuration, timelineWidth))}
            disabled={shownZoom <= 1}
            aria-label="Zoom out"
            title={tip("Zoom out", "Mod+Scroll")}
          >
            <ZoomOutIcon />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={() => setTimelineScale(stepScale(timelineScale, 1, timelineDuration, timelineWidth))}
            disabled={shownZoom >= zoomLimit}
            aria-label="Zoom in"
            title={tip("Zoom in", "Mod+Scroll")}
          >
            <ZoomInIcon />
          </button>
          <button type="button" className="icon-button" onClick={() => setTimelineScale(null)} disabled={shownZoom <= 1} aria-label="Fit" title="Fit the timeline">
            <FitIcon />
          </button>
        </div>
      </div>
      <Timeline
        durationMs={timelineDuration}
        kept={trim}
        currentMs={currentMs}
        onSeek={rows.seekKept}
        scale={timelineScale}
        onScaleChange={setTimelineScale}
        follow={playing}
        onViewChange={setTimelineView}
      >
        <TrackRows
          timeline={shownTracks}
          durationMs={timelineDuration}
          offsetMs={joined ? 0 : trim.startMs}
          endMs={trackEndMs}
          playheadAt={rows.playheadAt}
          selected={chosenIds}
          selectedTrackId={selectedTrackId ?? targetTrack?.id ?? null}
          disabled={!timelineKnown}
          named={named}
          films={films}
          meta={meta}
          missing={missing}
          view={trackView}
          onSelect={rows.select}
          onMove={rows.move}
          onRename={rows.rename}
          onLock={rows.lock}
          onSound={rows.sound}
          onRemove={rows.remove}
          onSelectTrack={rows.selectTrack}
          main={
            joined ? (
              <ClipTrack
                clips={clips}
                durationMs={timelineDuration}
                locked={mainLocked}
                meta={meta}
                films={films}
                view={trackView}
                named={named}
                missing={missing}
                selected={chosenIds}
                onSelect={rows.selectClip}
                onTrimPreview={setClipDraft}
                onTrimCommit={rows.trimClips}
                onMove={rows.moveMainClip}
              >
                {cutMarks}
              </ClipTrack>
            ) : (
              <TrimStrip
                durationMs={timelineDuration}
                trim={trim}
                trimmable={!mainLocked}
                view={trackView}
                label={durationMs > 0 ? rangeLabel(trim.startMs, trim.endMs) : ""}
                onSeek={rows.seekKept}
                onTrimPreview={(next) => {
                  setTrimDraft(next);
                  seek(next.startMs !== trim.startMs ? next.startMs : next.endMs);
                }}
                onTrimCommit={commitTrim}
                marks={cutMarks}
              >
                {singleClip && videoSize && trackView && (
                  <ClipFilm strip={singleClip} aspect={videoSize.width / videoSize.height} height={MAIN_LANE_PX} atMs={0} startMs={0} endMs={durationMs} sourceMs={durationMs} view={trackView} />
                )}
              </TrimStrip>
            )
          }
        >
          <ZoomTrack
            durationMs={timelineDuration}
            originMs={trim.startMs}
            zooms={zooms}
            view={trackView}
            selectedId={selectedZoom?.id ?? null}
            room={joined ? rows.zoomRoom : undefined}
            canPlace={joined ? rows.canPlaceZoom : undefined}
            onSelect={rows.selectZoom}
            onPreview={setZoomDraft}
            onCommit={rows.commitZooms}
            onAdd={rows.addZoom}
            onSeek={rows.seekKept}
          />
          <CaptionTrack
            durationMs={timelineDuration}
            originMs={trim.startMs}
            showings={labelledShowings}
            view={trackView}
            selectedKey={selectedShowing?.key ?? null}
            onSelect={rows.selectCue}
            room={rows.cueRoom}
            onPreview={setCaptionDraft}
            onCommit={rows.commitCue}
            onDelete={rows.deleteCue}
            onAdd={rows.addCue}
            onEdit={editCaption}
            onSeek={rows.seekKept}
          />
        </TrackRows>
        <WaveformLanes
          clips={clips}
          joined={joined}
          durationMs={timelineDuration}
          trim={trim}
          audioOf={audioOf}
          nameOf={sourceNameOf}
          hintOf={sourceHintOf}
          view={trackView}
          sound={ownSound ? heardNow : null}
          soundOffsetMs={joined ? 0 : trim.startMs}
          soundEndMs={sequenceDuration(picture)}
        />
      </Timeline>
      <footer className="editor-status" data-exporting={exporting ? "true" : undefined}>
        <span>{info?.fileName ?? "Loading…"}</span>
        {!exporting && (
          <>
            {durationMs > 0 && (joined ? <span>{clips.length} {clips.length === 1 ? "clip" : "clips"}, {formatTime(clipMs)}</span> : <span>Clip {formatTime(clipMs)}</span>)}
            {info && <SoundSources audio={info.audio} />}
            {layout && (
              <span>
                Output {layout.width}×{layout.height}
              </span>
            )}
          </>
        )}
        <span className="status-message" role="status">
          {status}
        </span>
        {exporting && (
          <section className="recording-export-panel" aria-label="Video export">
            <div className="recording-progress" role="progressbar" aria-label="Export progress" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
              <div style={{ width: `${percent}%` }} />
            </div>
            {cancelError ? <span role="alert">{cancelError}</span> : exportLeft && !cancelling && <span className="export-left">{exportLeft}</span>}
            <button type="button" disabled={!progress.total || cancelling} onClick={() => void stopExport()}>
              {cancelling ? "Cancelling…" : "Cancel"}
            </button>
          </section>
        )}
      </footer>
    </main>
  );
}
