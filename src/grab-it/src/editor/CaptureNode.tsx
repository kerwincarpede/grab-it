import { memo, useMemo } from "react";
import { Image as KonvaImage } from "react-konva";
import { captureScene } from "./captureScene";
import type { CaptureImage } from "./cut";

function CaptureNode({ image, listening }: { image: CaptureImage; listening: boolean }) {
  const scene = useMemo(() => captureScene(image), [image]);
  return <KonvaImage name="capture" image={image} listening={listening} sceneFunc={scene} />;
}

export default memo(CaptureNode);
