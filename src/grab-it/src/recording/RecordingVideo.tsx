import { useEffect, useEffectEvent, useLayoutEffect, useRef, type RefObject, type VideoHTMLAttributes } from "react";
import { playsFromBlob } from "./api";
import { useRecordingSrc } from "./recordingFiles";

interface RecordingVideoProps extends VideoHTMLAttributes<HTMLVideoElement> {
  source: string;
  path: string;
  active: boolean;
  activeRef: RefObject<HTMLVideoElement | null>;
  onReady: (video: HTMLVideoElement) => void;
  onFailure: (source: string, message: string) => void;
  onLoading: (source: string, share: number) => void;
  silent?: boolean;
}

export const CANNOT_PLAY = "The recording cannot be played.";

export default function RecordingVideo({ source, path, active, activeRef, onReady, onFailure, onLoading, silent = false, ...events }: RecordingVideoProps) {
  const ref = useRef<HTMLVideoElement>(null);
  const { src, share, error } = useRecordingSrc(path);

  useEffect(() => {
    if (error) onFailure(source, `The recording cannot be played: ${error}`);
  }, [error, source, onFailure]);

  useEffect(() => {
    if (share !== null) onLoading(source, share);
  }, [share, source, onLoading]);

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

  if (!src) return null;
  return (
    <video
      {...events}
      ref={ref}
      className="recording-video"
      data-source={source}
      hidden={!active}
      muted={!active || silent}
      src={src}
      crossOrigin={playsFromBlob() ? undefined : "anonymous"}
      preload="auto"
      playsInline
      onLoadedMetadata={(event) => onReady(event.currentTarget)}
      onLoadedData={(event) => onReady(event.currentTarget)}
      onCanPlay={(event) => {
        if (event.currentTarget.videoWidth === 0) onFailure(source, CANNOT_PLAY);
        else onReady(event.currentTarget);
      }}
      onError={() => onFailure(source, CANNOT_PLAY)}
    />
  );
}
