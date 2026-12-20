import { useEffect, useRef } from "react";
import { benchSwitch } from "./bench";
import { floatingPosition, imagePixelAt, toHex, type Point, type Size } from "./geometry";
import "./loupe.css";

/** Image pixels across the loupe; odd, so one pixel sits exactly in the centre. */
const GRID = 15;
/** CSS pixels each image pixel is drawn at. */
const ZOOM = 8;
const LENS = GRID * ZOOM;
/** The lens plus the readout under it; must match loupe.css. */
const PANEL: Size = { width: LENS, height: LENS + 46 };
/** Gap between the cursor and the loupe. */
const OFFSET = 20;
const CENTRE = (GRID - 1) / 2;
const UNKNOWN_COLOUR = "—";

/** A 2D context, or null where canvas is unavailable (jsdom, a lost context). */
function context2d(canvas: HTMLCanvasElement): CanvasRenderingContext2D | null {
  try {
    return canvas.getContext("2d", { willReadFrequently: true });
  } catch {
    return null;
  }
}

/**
 * Draws the pixels around `centre` one-to-one onto the tiny canvas (CSS scales
 * it up with crisp pixels) and returns the centre pixel's colour.
 */
function drawLens(
  context: CanvasRenderingContext2D,
  image: HTMLImageElement | HTMLCanvasElement,
  centre: Point,
) {
  context.imageSmoothingEnabled = false;
  // Past the image's edge there is nothing to draw, so show it as black.
  context.fillStyle = "#000";
  context.fillRect(0, 0, GRID, GRID);
  context.drawImage(image, centre.x - CENTRE, centre.y - CENTRE, GRID, GRID, 0, 0, GRID, GRID);
  try {
    const [red, green, blue] = context.getImageData(CENTRE, CENTRE, 1, 1).data;
    return toHex(red, green, blue);
  } catch {
    // A tainted canvas cannot be read; the magnified view still works.
    return null;
  }
}

interface LoupeProps {
  /** The frozen monitor, or the editor's capture (a canvas once cut), once loaded. */
  image: HTMLImageElement | HTMLCanvasElement | null;
  /** The cursor, in CSS pixels. */
  pointer: Point;
  /** Image pixels per CSS pixel. */
  scale: number;
  viewport: Size;
  /**
   * The image pixel to show, when the caller maps the cursor itself (the
   * editor's capture is zoomed, turned and panned). Without it, the pixel
   * under `pointer` at `scale`.
   */
  pixel?: Point;
  /**
   * Told each colour drawn, `#RRGGBB` or null when it cannot be read, so
   * Capture & record's toolbar can show it too in Colour.
   */
  onColour?: (hex: string | null) => void;
}

/**
 * A magnifier that trails the cursor: the frozen image at pixel level, the
 * colour of the pixel under the cursor and the cursor's position in image
 * pixels.
 */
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
    // The bench's `nolensdraw` switch shows the loupe without drawing it.
    if (!canvas.current || !image || benchSwitch("nolensdraw")) return;
    if (!contextRef.current || contextRef.current.canvas !== canvas.current) {
      contextRef.current = context2d(canvas.current);
    }
    const context = contextRef.current;
    if (!context) return;
    const hex = drawLens(context, image, { x: pixel.x, y: pixel.y });
    // Written straight to the DOM: the colour is only known after drawing, and
    // putting it in state would render the overlay twice per pointer move.
    if (colour.current) colour.current.textContent = hex ?? UNKNOWN_COLOUR;
    if (swatch.current) swatch.current.style.backgroundColor = hex ?? "transparent";
    onColour?.(hex);
  }, [image, pixel.x, pixel.y, onColour]);

  return (
    <div
      className="overlay-loupe"
      data-testid="overlay-loupe"
      // A transform, not left/top, so following the cursor never causes layout.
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
