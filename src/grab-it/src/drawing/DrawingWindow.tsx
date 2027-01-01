import { useEffect } from "react";
import { drawShot } from "../library/finished";
import { drawingDone, drawingFailed, drawnShot } from "./api";

async function draw(): Promise<void> {
  const { png } = await drawShot(drawnShot(window.location.hash), true);
  await drawingDone(png);
}

export default function DrawingWindow() {
  useEffect(() => {
    draw().catch((err: unknown) => drawingFailed(err instanceof Error ? err.message : String(err)));
  }, []);
  return null;
}
