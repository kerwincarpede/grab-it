import { useEffect, useRef, useState } from "react";
import { videoSrc } from "./api";
import { soundStep } from "./soundStep";
import type { HeardClip } from "./tracks";

const PLACED_S = 0.01;
const JUMP_MS = 500;
const READY_AHEAD_MS = 5000;

interface TrackAudioProps {
  clips: HeardClip[];
  pathOf: (source: string) => string | null;
  currentMs: number;
  playing: boolean;
}

const near = (clip: HeardClip, ms: number) => ms >= clip.atMs - READY_AHEAD_MS && ms < clip.atMs + clip.endMs - clip.startMs;

export default function TrackAudio({ clips, pathOf, currentMs, playing }: TrackAudioProps) {
  const [opened, setOpened] = useState<ReadonlySet<string>>(() => new Set());
  const next = clips.filter((clip) => !opened.has(clip.id) && near(clip, currentMs));
  if (next.length > 0) setOpened(new Set([...opened, ...next.map((clip) => clip.id)]));
  return (
    <div hidden>
      {clips.map((clip) => {
        const path = opened.has(clip.id) ? pathOf(clip.source) : null;
        return path ? <ClipAudio key={clip.id} clip={clip} path={path} currentMs={currentMs} playing={playing} /> : null;
      })}
    </div>
  );
}

function ClipAudio({ clip, path, currentMs, playing }: { clip: HeardClip; path: string; currentMs: number; playing: boolean }) {
  const ref = useRef<HTMLAudioElement>(null);
  const src = videoSrc(path);

  const last = useRef({ ms: 0, offsetMs: 0, playing: false, seekedAt: -Infinity, ratedAt: -Infinity });

  useEffect(() => {
    const audio = ref.current;
    if (!audio) return;
    const now = performance.now();
    const before = currentMs < clip.atMs;
    const inside = !before && currentMs < clip.atMs + (clip.endMs - clip.startMs);
    const { current: was } = last;
    const passed = currentMs - was.ms;
    const offsetMs = clip.startMs - clip.atMs;
    const jumped = !was.playing || was.offsetMs !== offsetMs || passed < 0 || passed > JUMP_MS;
    Object.assign(was, { ms: currentMs, offsetMs, playing });
    const rateTo = (rate: number) => {
      if (audio.playbackRate === rate) return;
      audio.playbackRate = rate;
      was.ratedAt = now;
    };
    try {
      if (!inside || !playing) {
        if (!audio.paused) audio.pause();
        rateTo(1);
      }
      if (!inside && !before) return;
      const target = before ? clip.startMs / 1000 : (clip.startMs + currentMs - clip.atMs) / 1000;
      const driftS = audio.currentTime - target;
      if (!playing || !inside) {
        if (Math.abs(driftS) > PLACED_S) audio.currentTime = target;
        return;
      }
      const step = soundStep({ driftS, rate: audio.playbackRate, jumped, sinceSeekMs: now - was.seekedAt, sinceRateMs: now - was.ratedAt });
      if (step === "seek") {
        audio.currentTime = target;
        was.seekedAt = now;
      } else rateTo(step);
      if (audio.paused) void audio.play()?.catch(() => undefined);
    } catch {
    }
  }, [clip, currentMs, playing, src]);

  const { gain } = clip;
  useEffect(() => {
    if (ref.current) ref.current.volume = gain;
  }, [gain, src]);

  return <audio ref={ref} src={src} preload="auto" data-clip={clip.id} />;
}
