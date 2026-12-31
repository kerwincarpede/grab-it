import { memo } from "react";
import { Shape as KonvaShape } from "react-konva";
import { SPOTLIGHT_DIM, type Rect as Box } from "./model";

function SpotlightDim({ dim }: { dim: Box[] }) {
  if (dim.length === 0) return null;
  return (
    <KonvaShape
      name="spotlight-dim"
      listening={false}
      fill={`rgba(0, 0, 0, ${SPOTLIGHT_DIM})`}
      sceneFunc={(ctx, node) => {
        ctx.beginPath();
        for (const rect of dim) ctx.rect(rect.x, rect.y, rect.width, rect.height);
        ctx.fillShape(node);
      }}
    />
  );
}

export default memo(SpotlightDim);
