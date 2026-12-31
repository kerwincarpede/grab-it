export type FrameShape = "region" | "window" | "screen";

export interface FrameOptions {
  shape: FrameShape;
  margin: number;
  protected: boolean;
  solid: boolean;
}

const SHAPES: readonly FrameShape[] = ["region", "window", "screen"];

export function frameOptions(hash: string): FrameOptions {
  const query = new URLSearchParams(hash.split("?")[1] ?? "");
  const shape = SHAPES.find((each) => each === query.get("shape")) ?? "region";
  const margin = Number.parseFloat(query.get("margin") ?? "");
  return {
    shape,
    margin: Number.isFinite(margin) && margin >= 0 ? margin : 0,
    protected: query.get("protected") === "1",
    solid: query.get("solid") === "1",
  };
}
