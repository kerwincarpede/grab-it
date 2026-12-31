import { useEffect, useRef, useState } from "react";
import { onFfmpegStatus } from "../settings/api";
import { recordingFilmstrip } from "./api";
import type { Filmstrip } from "./film";

export function useFilmstrips(sources: readonly string[]): Record<string, Filmstrip> {
  const [strips, setStrips] = useState<Record<string, Filmstrip>>({});
  const [attempt, setAttempt] = useState(0);
  const asked = useRef(new Set<string>());
  const failed = useRef(new Set<string>());
  const urls = useRef<string[]>([]);
  const closed = useRef(false);
  const wanted = sources.join("\n");

  useEffect(() => {
    closed.current = false;
    const made = urls.current;
    return () => {
      closed.current = true;
      for (const url of made.splice(0)) URL.revokeObjectURL(url);
    };
  }, []);

  useEffect(() => {
    for (const source of wanted ? wanted.split("\n") : []) {
      if (asked.current.has(source)) continue;
      asked.current.add(source);
      Promise.resolve()
        .then(() => recordingFilmstrip(source))
        .then(({ count, image }) => {
          if (closed.current || count <= 0) return;
          const url = URL.createObjectURL(image);
          urls.current.push(url);
          setStrips((known) => ({ ...known, [source]: { url, count } }));
        })
        .catch(() => failed.current.add(source));
    }
  }, [wanted, attempt]);

  useEffect(() => {
    let stopped = false;
    let unlisten: (() => void) | null = null;
    Promise.resolve()
      .then(() =>
        onFfmpegStatus((status) => {
          if (status.state !== "ready" || failed.current.size === 0) return;
          for (const source of failed.current) asked.current.delete(source);
          failed.current.clear();
          setAttempt((count) => count + 1);
        }),
      )
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch(() => undefined);
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, []);

  return strips;
}
