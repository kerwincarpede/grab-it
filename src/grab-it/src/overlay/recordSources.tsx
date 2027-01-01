import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { RegionIcon, ScreenIcon, WindowIcon } from "../app/icons";
import {
  DEFAULT_RECORDING,
  getSettings,
  knownCameras,
  listCameras,
  listMicrophones,
  onSettingsChanged,
  rememberListing,
  setRecording,
  systemSoundAvailable,
  type Camera,
  type Microphone,
  type RecordingSettings,
  type RecordingSource,
} from "../settings/api";

export const SOURCES: { source: RecordingSource; label: string; icon: ReactNode; use: string; first: string }[] = [
  {
    source: "region",
    label: "Region",
    icon: <RegionIcon size={16} />,
    use: "Drag an area to record, or click a window.",
    first: "Drag an area or click a window first.",
  },
  {
    source: "window",
    label: "Window",
    icon: <WindowIcon size={16} />,
    use: "Click a window to record it.",
    first: "Click a window first.",
  },
  {
    source: "screen",
    label: "Screen",
    icon: <ScreenIcon size={16} />,
    use: "Records the whole display.",
    first: "Click this display first.",
  },
];

export interface RecordingOptions {
  recording: RecordingSettings | null;
  microphones: Microphone[];
  microphoneNote: string | null;
  cameras: Camera[];
  refreshingCameras: boolean;
  refreshCameras: () => void;
  system: boolean;
  error: string | null;
  save: (next: RecordingSettings) => void;
}

export function useRecordingOptions(enabled: boolean, preload = false): RecordingOptions {
  const [recording, setLocal] = useState<RecordingSettings | null>(null);
  const [microphones, setMicrophones] = useState<Microphone[]>([]);
  const [microphoneNote, setMicrophoneNote] = useState<string | null>(null);
  const [cameras, setCameras] = useState<Camera[]>([]);
  const [refreshingCameras, setRefreshingCameras] = useState(false);
  const [system, setSystem] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const turn = useRef(0);
  const load = useCallback(async () => {
    const mine = ++turn.current;
    try {
      const settings = await getSettings();
      if (mine === turn.current) setLocal({ ...DEFAULT_RECORDING, ...settings.recording });
    } catch (err) {
      if (mine === turn.current) setError(String(err));
    }
  }, []);

  const wanted = enabled || preload;
  useEffect(() => {
    if (!wanted) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    onSettingsChanged(() => void load())
      .then((stop) => (cancelled ? stop() : (unlisten = stop)))
      .catch(() => {
      })
      .finally(() => {
        if (!cancelled) void load();
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [wanted, load]);

  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    listMicrophones()
      .then((listed) => {
        if (cancelled) return;
        setMicrophones(listed.microphones);
        setMicrophoneNote(listed.note ?? null);
      })
      .catch(() => {
      });
    knownCameras()
      .then((known) => {
        if (!cancelled) setCameras(known);
      })
      .catch(() => {
      });
    systemSoundAvailable()
      .then((available) => {
        if (!cancelled) setSystem(available);
      })
      .catch(() => {
      });
    return () => {
      cancelled = true;
    };
  }, [enabled]);

  function save(next: RecordingSettings) {
    const before = recording;
    turn.current++;
    setLocal(next);
    setError(null);
    setRecording(next).catch((err: unknown) => {
      setLocal(before);
      setError(String(err));
      void load();
    });
  }

  function refreshCameras() {
    setRefreshingCameras(true);
    listCameras(true)
      .then(async (listing) => {
        if (!listing.named) return;
        setCameras(listing.cameras);
        await rememberListing(listing);
      })
      .catch(() => {
      })
      .finally(() => setRefreshingCameras(false));
  }

  return { recording, microphones, microphoneNote, cameras, refreshingCameras, refreshCameras, system, error, save };
}
