import { memo } from "react";
import type Konva from "konva";
import { Ellipse, Rect } from "react-konva";
import type { InsideShape } from "./selection";
import { normalizeRect, type NodeTransform } from "./tools";

interface ShapeInsideProps {
  shape: InsideShape;
  onSelect: (id: string, add: boolean) => void;
  onMove: (id: string, transform: NodeTransform) => void;
  onChange: (id: string, transform: NodeTransform) => void;
}

const placedAt = (node: Konva.Node): NodeTransform => ({ x: node.x(), y: node.y(), scaleX: 1, scaleY: 1 });

function ShapeInside({ shape, onSelect, onMove, onChange }: ShapeInsideProps) {
  const { x, y, width, height } = normalizeRect(shape);
  const common = {
    name: "annotation shape-inside",
    x,
    y,
    fill: "transparent",
    draggable: true,
    onMouseDown: (event: Konva.KonvaEventObject<MouseEvent>) => onSelect(shape.id, event.evt.shiftKey),
    onTap: () => onSelect(shape.id, false),
    onDragMove: (event: Konva.KonvaEventObject<DragEvent>) => onMove(shape.id, placedAt(event.target)),
    onDragEnd: (event: Konva.KonvaEventObject<DragEvent>) => {
      event.cancelBubble = true;
      onChange(shape.id, placedAt(event.target));
    },
  };
  if (shape.type === "ellipse") {
    return <Ellipse {...common} radiusX={width / 2} radiusY={height / 2} offsetX={-width / 2} offsetY={-height / 2} />;
  }
  return <Rect {...common} width={width} height={height} />;
}

export default memo(ShapeInside);
