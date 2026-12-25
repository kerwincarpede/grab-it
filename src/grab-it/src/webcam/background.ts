import { MASK_SIZE, segmentFrame } from "./api";

type FrameVideo = HTMLVideoElement & {
  requestVideoFrameCallback?: (callback: () => void) => number;
  cancelVideoFrameCallback?: (handle: number) => void;
};

export interface SegmentingOptions {
  onDrawn: () => void;
  onFailed: (err: unknown) => void;
  segment?: (frame: Uint8ClampedArray) => Promise<Uint8Array>;
}

export function startSegmenting(
  video: HTMLVideoElement,
  person: HTMLCanvasElement,
  { onDrawn, onFailed, segment = segmentFrame }: SegmentingOptions,
): () => void {
  const small = canvas(MASK_SIZE, MASK_SIZE);
  const sent = canvas(0, 0);
  const maskCanvas = canvas(MASK_SIZE, MASK_SIZE);
  const smallContext = small.getContext("2d", { willReadFrequently: true });
  const sentContext = sent.getContext("2d");
  const maskContext = maskCanvas.getContext("2d");
  const personContext = person.getContext("2d");
  if (!smallContext || !sentContext || !maskContext || !personContext) {
    onFailed(new Error("This window cannot draw the webcam background."));
    return () => undefined;
  }
  const maskPixels = maskContext.createImageData(MASK_SIZE, MASK_SIZE);
  const frameVideo = video as FrameVideo;
  const byFrame = typeof frameVideo.requestVideoFrameCallback === "function";
  let stopped = false;
  let busy = false;
  let handle = 0;

  function fail(err: unknown) {
    if (stopped) return;
    stopped = true;
    onFailed(err);
  }

  function draw(mask: Uint8Array, width: number, height: number) {
    const alpha = maskPixels.data;
    for (let i = 0; i < mask.length; i += 1) alpha[i * 4 + 3] = mask[i];
    maskContext!.putImageData(maskPixels, 0, 0);
    if (person.width !== width || person.height !== height) {
      person.width = width;
      person.height = height;
    }
    const context = personContext!;
    context.clearRect(0, 0, width, height);
    context.globalCompositeOperation = "source-over";
    context.drawImage(sent, 0, 0, width, height);
    context.globalCompositeOperation = "destination-in";
    context.drawImage(maskCanvas, 0, 0, width, height);
    context.globalCompositeOperation = "source-over";
  }

  function send() {
    const { videoWidth: width, videoHeight: height } = video;
    if (busy || width === 0 || height === 0) return;
    busy = true;
    let frame: Uint8ClampedArray;
    try {
      if (sent.width !== width || sent.height !== height) {
        sent.width = width;
        sent.height = height;
      }
      sentContext!.drawImage(video, 0, 0, width, height);
      smallContext!.drawImage(sent, 0, 0, MASK_SIZE, MASK_SIZE);
      frame = smallContext!.getImageData(0, 0, MASK_SIZE, MASK_SIZE).data;
    } catch (err) {
      fail(err);
      return;
    }
    segment(frame)
      .then((mask) => {
        if (stopped) return;
        if (mask.length !== MASK_SIZE * MASK_SIZE) throw new Error(`A mask of ${mask.length} bytes`);
        draw(mask, width, height);
        onDrawn();
      })
      .catch(fail)
      .finally(() => {
        busy = false;
      });
  }

  function tick() {
    if (stopped) return;
    send();
    next();
  }

  function next() {
    if (stopped) return;
    handle = byFrame ? frameVideo.requestVideoFrameCallback!(tick) : window.requestAnimationFrame(tick);
  }

  next();
  return () => {
    stopped = true;
    if (byFrame) frameVideo.cancelVideoFrameCallback?.(handle);
    else window.cancelAnimationFrame(handle);
  };
}

function canvas(width: number, height: number): HTMLCanvasElement {
  const element = document.createElement("canvas");
  element.width = width;
  element.height = height;
  return element;
}
