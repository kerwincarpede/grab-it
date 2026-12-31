import type Konva from "konva";
import type { CaptureImage } from "./cut";

const CRISP_FROM = 2;

export function captureScene(image: CaptureImage) {
  return (ctx: Konva.Context, node: Konva.Shape) => {
    const shown = node.getAbsoluteScale().x * ctx.canvas.getPixelRatio();
    if (Math.abs(shown) >= CRISP_FROM) ctx.setAttr("imageSmoothingEnabled", false);
    ctx.drawImage(image, 0, 0);
  };
}
