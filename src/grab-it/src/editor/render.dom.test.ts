import { describe, expect, it } from "vitest";
import { DEFAULT_BACKDROP, emptyAnnotations, type Annotations } from "./model";
import { renderPlan } from "./render";

const size = { width: 400, height: 200 };

describe("renderPlan", () => {
  it("draws an unturned capture whole at its own scale", () => {
    const plan = renderPlan(emptyAnnotations(), size, 2);
    expect(plan.stage).toEqual(size);
    expect(plan.oriented).toBe(false);
    expect(plan.captureScale).toBe(2);
    expect(plan.crop).toEqual({ x: 0, y: 0, ...size });
    expect(plan.measureBorders).toBe(false);
    expect(plan.blurredFill).toBe(false);
    expect(plan.backdropImage).toBeNull();
  });

  it("turns the stage and the crop with the capture", () => {
    const doc: Annotations = { ...emptyAnnotations(), rotation: 90, crop: { x: 0, y: 0, width: 100, height: 50 } };
    const plan = renderPlan(doc, size, 1);
    expect(plan.stage).toEqual({ width: 200, height: 400 });
    expect(plan.oriented).toBe(true);
    expect(plan.crop).toEqual({ x: 0, y: 0, width: 100, height: 50 });
    expect(plan.shownBlurArea.width).toBe(50);
    expect(plan.shownBlurArea.height).toBe(100);
  });

  it("grows the stage to hold added images, and keeps the blur to the capture", () => {
    const shapes: Annotations["shapes"] = [{ id: "logo", type: "image", src: "logo.png", x: -40, y: 150, width: 100, height: 100 }];
    const backdrop: Annotations["backdrop"] = { ...DEFAULT_BACKDROP, balance: true };
    const plan = renderPlan({ ...emptyAnnotations(), shapes, backdrop }, size, 1);
    expect(plan.canvas).toEqual({ x: -40, y: 0, width: 440, height: 250 });
    expect(plan.stage).toEqual({ width: 440, height: 250 });
    expect(plan.view).toEqual({ scale: 1, x: 40, y: 0 });
    expect(plan.crop).toEqual(plan.canvas);
    expect(plan.blurArea).toEqual({ x: 0, y: 0, ...size });
    expect(plan.measureBorders).toBe(false);

    const turned = renderPlan({ ...emptyAnnotations(), shapes, rotation: 90 }, size, 1);
    expect(turned.stage).toEqual({ width: 250, height: 440 });
    expect(turned.view).toEqual({ scale: 1, x: 50, y: 40 });

    const cropped = renderPlan({ ...emptyAnnotations(), shapes, backdrop, crop: { x: 0, y: 0, width: 50, height: 50 } }, size, 1);
    expect(cropped.crop).toEqual({ x: 0, y: 0, width: 50, height: 50 });
    expect(cropped.measureBorders).toBe(true);
  });

  it("falls back to the window's density when the capture does not say", () => {
    expect(renderPlan(emptyAnnotations(), size, null).captureScale).toBe(window.devicePixelRatio || 1);
    expect(renderPlan(emptyAnnotations(), size, Number.NaN).captureScale).toBe(window.devicePixelRatio || 1);
  });

  it("says what the backdrop needs", () => {
    const blurred = renderPlan({ ...emptyAnnotations(), backdrop: { ...DEFAULT_BACKDROP, fill: "blur", balance: true } }, size, 1);
    expect(blurred.blurredFill).toBe(true);
    expect(blurred.measureBorders).toBe(true);
    const pictured = renderPlan({ ...emptyAnnotations(), backdrop: { ...DEFAULT_BACKDROP, fill: "image", image: "/pics/sea.jpg" } }, size, 1);
    expect(pictured.backdropImage).toBe("/pics/sea.jpg");
  });
});
