import { useEffect, useMemo, useRef, type RefObject } from "react";
import type Konva from "konva";
import { Shape as KonvaShape } from "react-konva";
import type { Rect } from "./model";
import { outsideScene } from "./outsideScene";

type LayerRef = RefObject<Konva.Layer | null>;

function shownNodes(ids: string[], content: LayerRef, draft: LayerRef, shown?: (id: string) => boolean): Konva.Node[] {
  const kept = new Set(shown ? ids.filter(shown) : ids);
  const picked = kept.size > 0 ? (content.current?.find((node: Konva.Node) => kept.has(node.id())) ?? []) : [];
  return [...picked, ...(draft.current?.getChildren() ?? [])];
}

interface OutsideProps {
  ids: string[];
  area: Rect;
  radius: number;
  content: LayerRef;
  draft: LayerRef;
  shown?: (id: string) => boolean;
}

export default function Outside({ ids, area, radius, content, draft, shown }: OutsideProps) {
  const ref = useRef<Konva.Shape>(null);
  const key = ids.join(" ");
  const scene = useMemo(
    () => outsideScene(area, radius, () => shownNodes(key.split(" "), content, draft, shown)),
    [area, radius, key, content, draft, shown],
  );
  useEffect(() => {
    const layers = [content.current, draft.current];
    const redraw = () => ref.current?.getLayer()?.batchDraw();
    for (const layer of layers) layer?.on("draw.outside", redraw);
    return () => {
      for (const layer of layers) layer?.off("draw.outside");
    };
  }, [content, draft]);
  return <KonvaShape ref={ref} name="outside" listening={false} sceneFunc={scene} />;
}
