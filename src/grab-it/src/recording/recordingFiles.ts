import { useEffect, useState } from "react";
import { fetchRecording, pickRecording, playsFromBlob, videoSrc } from "./api";

type OnShare = (share: number) => void;

interface Held {
  url: Promise<string>;
  users: number;
  share: number | null;
  listeners: Set<OnShare>;
}

export interface HeldRecording {
  url: Promise<string>;
  release: () => void;
}

const held = new Map<string, Held>();

function load(path: string): Held {
  const entry: Held = { url: Promise.resolve(""), users: 0, share: null, listeners: new Set() };
  const report = (share: number) => {
    entry.share = share;
    entry.listeners.forEach((listener) => listener(share));
  };
  entry.url = pickRecording(path)
    .catch(() => fetchRecording(videoSrc(path), report))
    .then((blob) => URL.createObjectURL(blob));
  return entry;
}

export function holdRecording(path: string, onShare?: OnShare): HeldRecording {
  const entry = held.get(path) ?? load(path);
  held.set(path, entry);
  entry.users += 1;
  if (onShare) {
    entry.listeners.add(onShare);
    if (entry.share !== null) onShare(entry.share);
  }
  let released = false;
  return {
    url: entry.url,
    release: () => {
      if (released) return;
      released = true;
      if (onShare) entry.listeners.delete(onShare);
      entry.users -= 1;
      queueMicrotask(() => {
        if (entry.users > 0 || held.get(path) !== entry) return;
        held.delete(path);
        entry.url.then((url) => URL.revokeObjectURL(url)).catch(() => undefined);
      });
    },
  };
}

export interface RecordingSrc {
  src: string | null;
  share: number | null;
  error: string | null;
}

const WAITING: RecordingSrc = { src: null, share: null, error: null };

export function useRecordingSrc(path: string): RecordingSrc {
  const fromBlob = playsFromBlob();
  const [state, setState] = useState<RecordingSrc>(WAITING);
  useEffect(() => {
    if (!fromBlob) return;
    let closed = false;
    const update = (change: Partial<RecordingSrc>) => {
      if (!closed) setState((known) => ({ ...known, ...change }));
    };
    const recording = holdRecording(path, (share) => update({ share }));
    recording.url
      .then((src) => update({ src, error: null }))
      .catch((err: unknown) => update({ error: err instanceof Error ? err.message : String(err) }));
    return () => {
      closed = true;
      recording.release();
    };
  }, [fromBlob, path]);
  return fromBlob ? state : { ...WAITING, src: videoSrc(path) };
}
