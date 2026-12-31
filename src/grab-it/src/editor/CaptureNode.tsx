import { Image as KonvaImage } from "react-konva";
import { captureScene } from "./captureScene";
import type { CaptureImage } from "./cut";

export default function CaptureNode({ image, listening }: { image: CaptureImage; listening: boolean }) {
  return <KonvaImage name="capture" image={image} listening={listening} sceneFunc={captureScene(image)} />;
}
