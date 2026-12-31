import { useEffect, useEffectEvent, useLayoutEffect, useRef, type RefObject, type VideoHTMLAttributes } from "react";
import { onLinux, videoSrc } from "./api";

interface RecordingVideoProps extends VideoHTMLAttributes<HTMLVideoElement> {
  source: string;
  path: string;
  active: boolean;
  activeRef: RefObject<HTMLVideoElement | null>;
  onReady: (video: HTMLVideoElement) => void;
  onFailure: (source: string, message: string) => void;
  silent?: boolean;
  restAtMs?: number | null;
}

export const CANNOT_PLAY = "The recording cannot be played.";
export const SIZE_WAIT_MS = 1500;

export default function RecordingVideo({ source, path, active, activeRef, onReady, onFailure, silent = false, restAtMs = null, ...events }: RecordingVideoProps) {
  const ref = useRef<HTMLVideoElement>(null);
  const src = videoSrc(path);
  const sizeWait = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(sizeWait.current), [src]);

  const sized = (video: HTMLVideoElement) => {
    window.clearTimeout(sizeWait.current);
    onReady(video);
  };
  const activate = useEffectEvent(onReady);
  useLayoutEffect(() => {
    const video = ref.current;
    if (!active || !video) return;
    activeRef.current = video;
    if (video.readyState >= HTMLMediaElement.HAVE_METADATA) activate(video);
    return () => {
      if (activeRef.current === video) activeRef.current = null;
      if (!video.paused) video.pause();
    };
  }, [active, activeRef, src]);

  useEffect(() => {
    if (!active && restAtMs !== null && ref.current) ref.current.currentTime = restAtMs / 1000;
  }, [active, restAtMs, src]);

  return (
    <video
      {...events}
      ref={ref}
      className="recording-video"
      data-source={source}
      hidden={!active}
      muted={!active || silent}
      src={src}
      crossOrigin={onLinux() ? undefined : "anonymous"}
      preload="auto"
      playsInline
      onLoadedMetadata={(event) => onReady(event.currentTarget)}
      onLoadedData={(event) => onReady(event.currentTarget)}
      onResize={(event) => event.currentTarget.videoWidth > 0 && sized(event.currentTarget)}
      onCanPlay={(event) => {
        const video = event.currentTarget;
        if (video.videoWidth > 0) {
          sized(video);
          return;
        }
        window.clearTimeout(sizeWait.current);
        sizeWait.current = window.setTimeout(() => {
          if (video.videoWidth === 0) onFailure(source, CANNOT_PLAY);
        }, SIZE_WAIT_MS);
      }}
      onError={() => onFailure(source, CANNOT_PLAY)}
    />
  );
}
