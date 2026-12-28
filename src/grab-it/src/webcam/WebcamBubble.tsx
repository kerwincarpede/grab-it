import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./webcam.css";
import { CameraIcon, CameraOffIcon } from "../app/icons";
import { listCameras, rememberListing } from "../settings/api";
import {
  CAMERA_DISCONNECTED,
  blurPixels,
  cameraProblem,
  openCamera,
  reopenCamera,
  webcamOptions,
  type WebcamOptions,
} from "./api";
import { startSegmenting } from "./background";
import { BLOB_SECONDS, shapeOutline } from "./shapes";

interface WebcamBubbleProps {
  options?: WebcamOptions;
}

const SETTLE_MS = 150;
const SHOW_ANYWAY_MS = 1000;

function prefersReducedMotion(): boolean {
  return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function WebcamBubble({ options = webcamOptions(window.location.hash) }: WebcamBubbleProps) {
  const video = useRef<HTMLVideoElement>(null);
  const person = useRef<HTMLCanvasElement>(null);
  const backing = useRef<HTMLVideoElement>(null);
  const [live, setLive] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [settled, setSettled] = useState(false);
  const [masked, setMasked] = useState(false);
  const [failed, setFailed] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const lostCamera = useRef<string | null>(null);
  const [still] = useState(prefersReducedMotion);
  const { shape, mirror, camera } = options;
  const outline = shapeOutline(shape);
  const background = failed ? "none" : options.background;
  const segmenting = background !== "none";
  const shown = settled && (!segmenting || masked);

  useLayoutEffect(() => {
    document.documentElement.classList.add("webcam-clear");
    return () => document.documentElement.classList.remove("webcam-clear");
  }, []);

  useEffect(() => {
    let cancelled = false;
    let stream: MediaStream | null = null;
    const opening = attempt === 0 ? openCamera(camera) : reopenCamera(lostCamera.current);
    opening
      .then((opened) => {
        if (cancelled) {
          for (const track of opened.getTracks()) track.stop();
          return;
        }
        stream = opened;
        for (const track of opened.getTracks()) {
          track.addEventListener("ended", () => {
            if (cancelled) return;
            lostCamera.current = track.getSettings().deviceId ?? camera;
            setLive(false);
            setPlaying(false);
            setSettled(false);
            setMasked(false);
            setProblem(CAMERA_DISCONNECTED);
          });
        }
        for (const element of [video.current, backing.current]) {
          if (!element) continue;
          element.srcObject = opened;
          const playing = element.play() as Promise<void> | undefined;
          void playing?.catch(() => undefined);
        }
        setProblem(null);
        setLive(true);
      })
      .catch((err: unknown) => {
        if (!cancelled && attempt === 0) setProblem(cameraProblem(err));
      });
    return () => {
      cancelled = true;
      for (const track of stream?.getTracks() ?? []) track.stop();
    };
  }, [camera, attempt]);

  useEffect(() => {
    if (problem !== CAMERA_DISCONNECTED) return;
    const { mediaDevices } = navigator;
    const tryAgain = () => setAttempt((tried) => tried + 1);
    mediaDevices.addEventListener("devicechange", tryAgain);
    return () => mediaDevices.removeEventListener("devicechange", tryAgain);
  }, [problem]);

  useEffect(() => {
    if (!live) return;
    listCameras()
      .then(rememberListing)
      .catch(() => undefined);
  }, [live]);

  useEffect(() => {
    if (!live) return;
    const timer = window.setTimeout(() => setSettled(true), playing ? SETTLE_MS : SHOW_ANYWAY_MS);
    return () => window.clearTimeout(timer);
  }, [live, playing]);

  useEffect(() => {
    const element = video.current;
    const canvas = person.current;
    if (!live || !segmenting || !element || !canvas) return;
    return startSegmenting(element, canvas, {
      onDrawn: () => setMasked(true),
      onFailed: () => setFailed(true),
    });
  }, [live, segmenting]);

  function onMouseDown(event: MouseEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    try {
      void getCurrentWindow()
        .startDragging()
        .catch(() => undefined);
    } catch {
    }
  }

  return (
    <main
      className={`webcam webcam-${shape}${mirror ? " webcam-mirrored" : ""}`}
      data-testid="webcam"
      data-live={live ? "true" : "false"}
      data-shown={shown ? "true" : "false"}
      data-background={background}
      aria-label="Webcam"
      onMouseDown={onMouseDown}
      onContextMenu={(event) => event.preventDefault()}
    >
      <svg className="webcam-defs" width="0" height="0" aria-hidden="true" focusable="false">
        <defs>
          <path id="webcam-shape" d={outline.path} vectorEffect="non-scaling-stroke">
            {outline.morph && !still && (
              <animate
                attributeName="d"
                values={outline.morph}
                dur={`${BLOB_SECONDS}s`}
                repeatCount="indefinite"
                calcMode="spline"
                keyTimes="0;0.33;0.67;1"
                keySplines="0.45 0 0.55 1;0.45 0 0.55 1;0.45 0 0.55 1"
              />
            )}
          </path>
          <clipPath id="webcam-clip" clipPathUnits="objectBoundingBox">
            <use href="#webcam-shape" />
          </clipPath>
          <clipPath id="webcam-clip-flipped" clipPathUnits="objectBoundingBox">
            <use href="#webcam-shape" transform="matrix(-1 0 0 1 1 0)" />
          </clipPath>
          <clipPath id="webcam-inside">
            <use href="#webcam-shape" />
          </clipPath>
        </defs>
      </svg>
      <div className="webcam-frame">
        {!shown && !problem && (
          <div className="webcam-waiting" aria-hidden="true">
            <span className="webcam-pulse" />
            <CameraIcon size={28} />
          </div>
        )}
        {options.background === "blur" && (
          <div className="webcam-backing" hidden={background !== "blur"} aria-hidden="true">
            <video
              ref={backing}
              className="webcam-backing-video"
              style={{ filter: `blur(${blurPixels(options.blur)}px)` }}
              autoPlay
              muted
              playsInline
            />
          </div>
        )}
        <video
          ref={video}
          className="webcam-video"
          style={background === "blur" ? { filter: `blur(${blurPixels(options.blur)}px)` } : undefined}
          autoPlay
          muted
          playsInline
          onPlaying={() => setPlaying(true)}
        />
        {background === "color" && <div className="webcam-backdrop" style={{ background: options.color }} />}
        {segmenting && <canvas ref={person} className="webcam-person" />}
        <div className="webcam-sheen" />
        {problem && (
          <p className="webcam-problem" role="status">
            <CameraOffIcon size={26} />
            {problem}
          </p>
        )}
      </div>
      <svg className="webcam-outline" viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true" focusable="false">
        <g clipPath="url(#webcam-inside)">
          <use href="#webcam-shape" className="webcam-edge-inner" />
        </g>
        <use href="#webcam-shape" className="webcam-edge-outer" />
      </svg>
    </main>
  );
}

export default WebcamBubble;
