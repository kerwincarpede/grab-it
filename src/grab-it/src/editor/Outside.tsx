import { useEffect, useMemo, useRef, type RefObject } from "react";
import type Konva from "konva";
import { Shape as KonvaShape } from "react-konva";
import type { Rect } from "./model";
import { outsideScene } from "./outsideScene";

type LayerRef = RefObject<Konva.Layer | null>;

function shownNodes(ids: string[], content: LayerRef, draft: LayerRef): Konva.Node[] {
  const picked = ids.map((id) => content.current?.findOne(`#${id}`));
  return [...picked, ...(draft.current?.getChildren() ?? [])].filter((node) => node !== undefined);
}

interface OutsideProps {
  ids: string[];
  area: Rect;
  radius: number;
  content: LayerRef;
  draft: LayerRef;
}

export default function Outside({ ids, area, radius, content, draft }: OutsideProps) {
  const ref = useRef<Konva.Shape>(null);
  const key = ids.join(" ");
  const scene = useMemo(
    () => outsideScene(area, radius, () => shownNodes(key.split(" "), content, draft)),
    [area, radius, key, content, draft],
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
