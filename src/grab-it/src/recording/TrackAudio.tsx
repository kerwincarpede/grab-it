import { useEffect, useRef } from "react";
import { useRecordingSrc } from "./recordingFiles";
import type { PlacedClip } from "./tracks";

const SEEK_S = 0.15;
const IN_STEP_S = 0.02;
const MAX_NUDGE = 0.1;

interface TrackAudioProps {
  clips: PlacedClip[];
  pathOf: (source: string) => string | null;
  currentMs: number;
  playing: boolean;
}

export default function TrackAudio({ clips, pathOf, currentMs, playing }: TrackAudioProps) {
  return (
    <div hidden>
      {clips.map((clip) => {
        const path = pathOf(clip.source);
        return path ? <ClipAudio key={clip.id} clip={clip} path={path} currentMs={currentMs} playing={playing} /> : null;
      })}
    </div>
  );
}

function ClipAudio({ clip, path, currentMs, playing }: { clip: PlacedClip; path: string; currentMs: number; playing: boolean }) {
  const ref = useRef<HTMLAudioElement>(null);
  const { src } = useRecordingSrc(path);

  useEffect(() => {
    const audio = ref.current;
    if (!audio) return;
    const before = currentMs < clip.atMs;
    const inside = !before && currentMs < clip.atMs + (clip.endMs - clip.startMs);
    try {
      if (!inside || !playing) {
        if (!audio.paused) audio.pause();
        audio.playbackRate = 1;
      }
      const target = before ? clip.startMs / 1000 : (clip.startMs + currentMs - clip.atMs) / 1000;
      if (!inside && !before) return;
      const drift = audio.currentTime - target;
      if (!playing || !inside || Math.abs(drift) > SEEK_S) {
        if (Math.abs(drift) > IN_STEP_S / 2) audio.currentTime = target;
      } else {
        audio.playbackRate = Math.abs(drift) > IN_STEP_S ? 1 - Math.max(-MAX_NUDGE, Math.min(MAX_NUDGE, drift)) : 1;
      }
      if (inside && playing && audio.paused) void audio.play()?.catch(() => undefined);
    } catch {
    }
  }, [clip, currentMs, playing, src]);

  if (!src) return null;
  return <audio ref={ref} src={src} preload="auto" data-clip={clip.id} />;
}
