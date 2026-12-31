import type Konva from "konva";
import { roundedRectPath } from "./flatten";
import type { Rect } from "./model";

export const FADED = 0.45;
const FAR = 100_000;

export function outsideScene(area: Rect, radius: number, find: () => Konva.Node[]) {
  return (ctx: Konva.Context, self: Konva.Shape) => {
    const canvas = self.getLayer()?.getCanvas();
    const stage = self.getStage();
    if (!canvas || !stage) return;
    ctx.save();
    ctx.beginPath();
    ctx.rect(area.x - FAR, area.y - FAR, area.width + FAR * 2, area.height + FAR * 2);
    roundedRectPath(ctx, area, radius);
    ctx.clip("evenodd");
    ctx.setAttr("globalAlpha", FADED);
    for (const node of find()) node.drawScene(canvas, stage);
    ctx.restore();
  };
}
