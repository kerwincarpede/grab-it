import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { assetImage } from "./api";
import type { Shape } from "./model";

export function loadImageBytes(bytes: ArrayBuffer): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(new Blob([bytes]));
    const img = new Image();
    img.onload = () => {
      URL.revokeObjectURL(url);
      resolve(img);
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error("not an image"));
    };
    img.src = url;
  });
}

export async function loadAssetImage(name: string): Promise<HTMLImageElement> {
  return loadImageBytes(await assetImage(name));
}

export function useAssetImages(shapes: Shape[]) {
  const srcs = useMemo(
    () => [...new Set(shapes.flatMap((shape) => (shape.type === "image" ? [shape.src] : [])))],
    [shapes],
  );
  return useImageResources(srcs, loadAssetImage);
}

export function useImageResources(srcs: string[], load: (src: string) => Promise<HTMLImageElement | null>) {
  const [images, setImages] = useState<ReadonlyMap<string, HTMLImageElement>>(new Map());
  const [failed, setFailed] = useState<ReadonlySet<string>>(new Set());
  const requested = useRef(new Set<string>());
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    for (const src of srcs) {
      if (requested.current.has(src)) continue;
      requested.current.add(src);
      let reading: Promise<HTMLImageElement | null>;
      try {
        reading = load(src);
      } catch (err) {
        reading = Promise.reject(err);
      }
      reading
        .then((img) => {
          if (!mounted.current) return;
          if (!img) {
            setFailed((current) => new Set(current).add(src));
            return;
          }
          setImages((current) => new Map(current).set(src, img));
        })
        .catch(() => {
          if (mounted.current) setFailed((current) => new Set(current).add(src));
        });
    }
  }, [srcs, load]);
  const pending = srcs.some((src) => !images.has(src) && !failed.has(src));
  const pendingRef = useRef(pending);
  const waiters = useRef<(() => void)[]>([]);
  useEffect(() => {
    pendingRef.current = pending;
    if (pending) return;
    const waiting = waiters.current;
    waiters.current = [];
    for (const resolve of waiting) resolve();
  }, [pending]);
  const ready = useCallback(
    (): Promise<void> => (pendingRef.current ? new Promise((resolve) => waiters.current.push(resolve)) : Promise.resolve()),
    [],
  );
  const seed = useCallback((src: string, img: HTMLImageElement) => {
    requested.current.add(src);
    setImages((current) => new Map(current).set(src, img));
  }, []);
  return { images, seed, ready };
}
