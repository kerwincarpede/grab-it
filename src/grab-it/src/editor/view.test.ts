import { describe, expect, it } from "vitest";
import { clampZoom, fitView, handleGap, hitBandAt, MAX_ZOOM, MIN_ZOOM, panBy, wheelGesture, wheelZoom, zoomAt, ZOOM_STEP, type WheelInput } from "./view";

const wheel = (overrides: Partial<WheelInput> = {}): WheelInput => ({ deltaX: 0, deltaY: 0, deltaMode: 0, ctrlKey: false, metaKey: false, ...overrides });
const size = { width: 1000, height: 600 };

describe("fitting and zooming", () => {
  it("fits the picture with a margin, and never past its own size", () => {
    const view = fitView({ x: 0, y: 0, width: 1936, height: 500 }, size, 1);
    expect(view.scale).toBeCloseTo(0.5);
    expect(view.x).toBe(16);
    expect(fitView({ x: 0, y: 0, width: 100, height: 100 }, size, 2).scale).toBe(0.5);
  });

  it("fits a part of the picture by where it starts", () => {
    expect(fitView({ x: 200, y: 100, width: 100, height: 100 }, size, 1)).toEqual({ scale: 1, x: 250, y: 150 });
  });

  it("keeps the point under the pointer in place and holds to the limits", () => {
    const view = { scale: 0.5, x: 40, y: 20 };
    const next = zoomAt(view, { x: 240, y: 120 }, 2, 1);
    expect(next.scale).toBe(1);
    expect((240 - next.x) / next.scale).toBeCloseTo((240 - view.x) / view.scale);
    expect(zoomAt(view, { x: 0, y: 0 }, 1e6, 1).scale).toBe(MAX_ZOOM);
    expect(clampZoom(0, 2)).toBe(MIN_ZOOM / 2);
  });

  it("pans, leaving some of the picture in view", () => {
    const bounds = { x: 0, y: 0, width: 400, height: 400 };
    const view = { scale: 1, x: 100, y: 100 };
    expect(panBy(view, 30, -10, bounds, size)).toEqual({ scale: 1, x: 70, y: 110 });
    expect(panBy(view, 5000, 5000, bounds, size)).toEqual({ scale: 1, x: -336, y: -336 });
    expect(panBy(view, -5000, -5000, bounds, size)).toEqual({ scale: 1, x: 936, y: 536 });
  });
});

describe("telling a wheel from a trackpad", () => {
  const kind = (event: Partial<WheelInput>, mac = false) => wheelGesture(null, wheel(event), mac, 0).kind;

  it("reads whole notches as a mouse wheel", () => {
    expect(kind({ deltaY: 100, wheelDeltaY: -120 })).toBe("notch");
    expect(kind({ deltaY: 3, deltaMode: 1 })).toBe("notch");
    expect(kind({ deltaY: 53 })).toBe("notch");
    expect(kind({ deltaY: 4.000244140625, wheelDeltaY: -12 }, true)).toBe("notch");
  });

  it("reads small or sideways steps as fingers", () => {
    expect(kind({ deltaY: 4, wheelDeltaY: -12 })).toBe("touch");
    expect(kind({ deltaX: 2, deltaY: 100, wheelDeltaY: -120 })).toBe("touch");
  });

  it("keeps one gesture of one kind until it pauses", () => {
    const first = wheelGesture(null, wheel({ deltaY: 4, wheelDeltaY: -12 }), false, 1000);
    const during = wheelGesture(first, wheel({ deltaY: 40, wheelDeltaY: -120 }), false, 1100);
    expect(during).toEqual({ kind: "touch", at: 1100 });
    expect(wheelGesture(during, wheel({ deltaY: 40, wheelDeltaY: -120 }), false, 1400).kind).toBe("notch");
  });
});

describe("what a wheel does", () => {
  it("zooms a step for each notch", () => {
    expect(wheelZoom("notch", wheel({ deltaY: -100, wheelDeltaY: 120 }))).toBeCloseTo(ZOOM_STEP);
    expect(wheelZoom("notch", wheel({ deltaY: 100, wheelDeltaY: -240 }))).toBeCloseTo(ZOOM_STEP ** -2);
    expect(wheelZoom("notch", wheel({ deltaY: 100 }))).toBeCloseTo(1 / ZOOM_STEP);
  });

  it("pans with two fingers and zooms gently with a pinch", () => {
    expect(wheelZoom("touch", wheel({ deltaY: 12 }))).toBeNull();
    expect(wheelZoom("touch", wheel({ deltaX: 8 }))).toBeNull();
    const pinch = wheelZoom("touch", wheel({ deltaY: -4, ctrlKey: true }))!;
    expect(pinch).toBeGreaterThan(1);
    expect(pinch).toBeLessThan(ZOOM_STEP);
    expect(wheelZoom("touch", wheel({ deltaY: 4, metaKey: true }))! * pinch).toBeCloseTo(1);
  });
});

describe("how close a click has to be", () => {
  it("is at least 12 screen pixels at every zoom", () => {
    for (const scale of [0.05, 0.2, 0.62, 1, 1.7, 3, 16]) {
      const onScreen = hitBandAt(scale) * scale;
      expect(onScreen).toBeGreaterThanOrEqual(12 - 1e-9);
      expect(onScreen).toBeLessThan(17);
    }
  });
});

describe("where the handles sit", () => {
  it("is on a large shape's corners, and clear of a small one so its body can be dragged", () => {
    expect(handleGap({ width: 200, height: 100 }, 0.5)).toBe(0);
    expect(handleGap({ width: 200, height: -100 }, 0.25)).toBe(9.5);
    expect(handleGap({ width: 24, height: 24 }, 0.7)).toBeCloseTo(13.6);
    expect(handleGap({ width: 39, height: 80 }, 1)).toBe(8);
  });
});
