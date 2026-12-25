import { useEffect, useRef } from "react";
import { benchSwitch } from "./bench";
import { floatingPosition, imagePixelAt, toHex, type Point, type Size } from "./geometry";
import "./loupe.css";

const GRID = 15;
const ZOOM = 8;
const LENS = GRID * ZOOM;
const PANEL: Size = { width: LENS, height: LENS + 46 };
const OFFSET = 20;
const CENTRE = (GRID - 1) / 2;
const UNKNOWN_COLOUR = "—";

function context2d(canvas: HTMLCanvasElement): CanvasRenderingContext2D | null {
  try {
    return canvas.getContext("2d", { willReadFrequently: true });
  } catch {
    return null;
  }
}

function drawLens(
  context: CanvasRenderingContext2D,
  image: HTMLImageElement | HTMLCanvasElement,
  centre: Point,
) {
  context.imageSmoothingEnabled = false;
  context.fillStyle = "#000";
  context.fillRect(0, 0, GRID, GRID);
  context.drawImage(image, centre.x - CENTRE, centre.y - CENTRE, GRID, GRID, 0, 0, GRID, GRID);
  try {
    const [red, green, blue] = context.getImageData(CENTRE, CENTRE, 1, 1).data;
    return toHex(red, green, blue);
  } catch {
    return null;
  }
}

interface LoupeProps {
  image: HTMLImageElement | HTMLCanvasElement | null;
  pointer: Point;
  scale: number;
  viewport: Size;
  pixel?: Point;
  onColour?: (hex: string | null) => void;
}

function Loupe({ image, pointer, scale, viewport, pixel: shownPixel, onColour }: LoupeProps) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const contextRef = useRef<CanvasRenderingContext2D | null>(null);
  const swatch = useRef<HTMLSpanElement>(null);
  const colour = useRef<HTMLSpanElement>(null);

  const size = image
    ? image instanceof HTMLCanvasElement
      ? { width: image.width, height: image.height }
      : { width: image.naturalWidth, height: image.naturalHeight }
    : { width: viewport.width * scale, height: viewport.height * scale };
  const pixel = shownPixel ?? imagePixelAt(pointer, scale, size);
  const position = floatingPosition(pointer, PANEL, viewport, OFFSET);

  useEffect(() => {
    if (!canvas.current || !image || benchSwitch("nolensdraw")) return;
    if (!contextRef.current || contextRef.current.canvas !== canvas.current) {
      contextRef.current = context2d(canvas.current);
    }
    const context = contextRef.current;
    if (!context) return;
    const hex = drawLens(context, image, { x: pixel.x, y: pixel.y });
    if (colour.current) colour.current.textContent = hex ?? UNKNOWN_COLOUR;
    if (swatch.current) swatch.current.style.backgroundColor = hex ?? "transparent";
    onColour?.(hex);
  }, [image, pixel.x, pixel.y, onColour]);

  return (
    <div
      className="overlay-loupe"
      data-testid="overlay-loupe"
      style={{ transform: `translate3d(${position.x}px, ${position.y}px, 0)` }}
    >
      <div className="overlay-loupe-lens">
        <canvas ref={canvas} className="overlay-loupe-canvas" width={GRID} height={GRID} />
        <span className="overlay-loupe-pixel" />
      </div>
      <div className="overlay-loupe-readout">
        <span className="overlay-loupe-colour">
          <span ref={swatch} className="overlay-loupe-swatch" />
          <span ref={colour} data-testid="overlay-colour">
            {UNKNOWN_COLOUR}
          </span>
        </span>
        <span data-testid="overlay-position">
          {pixel.x}, {pixel.y}
        </span>
      </div>
    </div>
  );
}

export default Loupe;
