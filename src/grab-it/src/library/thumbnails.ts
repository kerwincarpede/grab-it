import { useEffect, useState, type RefObject } from "react";
import { saveShotThumbnail, shotThumbnail, type Shot } from "./api";
import { drawShot } from "./finished";

export type ThumbShot = Pick<Shot, "id" | "path" | "width" | "height" | "bytes" | "editedAt" | "thumbStale">;

export function thumbKey(shot: Omit<ThumbShot, "thumbStale">): string {
  return `${shot.id}:${shot.path}:${shot.width}x${shot.height}:${shot.bytes ?? ""}:${shot.editedAt ?? ""}`;
}

export async function loadThumbnail(shot: Pick<Shot, "id" | "thumbStale">): Promise<ArrayBuffer | Uint8Array> {
  if (!shot.thumbStale) return shotThumbnail(shot.id);
  let drawn: { png: Uint8Array; editedAt: number | null };
  try {
    drawn = await drawShot(shot.id);
  } catch {
    return shotThumbnail(shot.id);
  }
  if (drawn.editedAt === null) return drawn.png;
  try {
    await saveShotThumbnail(shot.id, drawn.png, drawn.editedAt);
    return await shotThumbnail(shot.id);
  } catch {
    return drawn.png;
  }
}

const MAX_IN_FLIGHT = 6;
const MAX_UNUSED = 600;

interface Entry {
  url: string | null;
  failed: boolean;
  users: number;
  promise: Promise<void> | null;
  listeners: Set<() => void>;
}

const cache = new Map<string, Entry>();
interface Job {
  key: string;
  shot: Pick<Shot, "id" | "thumbStale">;
  cancelled: boolean;
}
const queue: Job[] = [];
let inFlight = 0;

function entryFor(key: string): Entry {
  let entry = cache.get(key);
  if (!entry) {
    entry = { url: null, failed: false, users: 0, promise: null, listeners: new Set() };
    cache.set(key, entry);
  } else {
    cache.delete(key);
    cache.set(key, entry);
  }
  return entry;
}

function evict() {
  let unused = 0;
  for (const entry of cache.values()) if (entry.users === 0) unused += 1;
  for (const [key, entry] of cache) {
    if (unused <= MAX_UNUSED) break;
    if (entry.users > 0 || entry.promise) continue;
    if (entry.url) URL.revokeObjectURL(entry.url);
    cache.delete(key);
    unused -= 1;
  }
}

function pump() {
  while (inFlight < MAX_IN_FLIGHT && queue.length > 0) {
    const job = queue.pop() as Job;
    if (job.cancelled) continue;
    const entry = cache.get(job.key);
    if (!entry) continue;
    inFlight += 1;
    entry.promise = loadThumbnail(job.shot)
      .then((bytes) => {
        if (typeof URL.createObjectURL !== "function") return;
        entry.url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: "image/png" }));
      })
      .catch(() => {
        entry.failed = true;
      })
      .finally(() => {
        entry.promise = null;
        inFlight -= 1;
        entry.listeners.forEach((listener) => listener());
        pump();
        evict();
      });
  }
}

export function resetThumbnails() {
  for (const entry of cache.values()) if (entry.url) URL.revokeObjectURL(entry.url);
  cache.clear();
  queue.length = 0;
  inFlight = 0;
}

export function useThumbnail(shot: ThumbShot, wanted: boolean): { url: string | null; failed: boolean } {
  const [, rerender] = useState(0);
  const key = thumbKey(shot);
  const { id, thumbStale } = shot;
  const entry = entryFor(key);

  useEffect(() => {
    const current = entryFor(key);
    current.users += 1;
    const listener = () => rerender((count) => count + 1);
    current.listeners.add(listener);
    return () => {
      current.users -= 1;
      current.listeners.delete(listener);
    };
  }, [key]);

  useEffect(() => {
    const current = entryFor(key);
    if (!wanted || current.url || current.failed || current.promise) return;
    const job: Job = { key, shot: { id, thumbStale }, cancelled: false };
    queue.push(job);
    pump();
    return () => {
      job.cancelled = true;
    };
  }, [id, key, thumbStale, wanted]);

  return { url: entry.url, failed: entry.failed };
}

type Callback = (visible: boolean) => void;
const observers = new Map<string, { observer: IntersectionObserver; callbacks: Map<Element, Callback> }>();

function observe(element: Element, rootMargin: string, callback: Callback): () => void {
  let shared = observers.get(rootMargin);
  if (!shared) {
    const callbacks = new Map<Element, Callback>();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const item of entries) callbacks.get(item.target)?.(item.isIntersecting);
      },
      { rootMargin },
    );
    shared = { observer, callbacks };
    observers.set(rootMargin, shared);
  }
  const { observer, callbacks } = shared;
  callbacks.set(element, callback);
  observer.observe(element);
  return () => {
    callbacks.delete(element);
    observer.unobserve(element);
  };
}

export function useInView(ref: RefObject<Element | null>, rootMargin = "600px"): boolean {
  const supported = typeof IntersectionObserver === "function";
  const [visible, setVisible] = useState(!supported);
  useEffect(() => {
    const element = ref.current;
    if (!supported || !element) return;
    return observe(element, rootMargin, setVisible);
  }, [ref, rootMargin, supported]);
  return visible;
}
