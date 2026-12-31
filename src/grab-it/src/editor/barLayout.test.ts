import { describe, expect, it } from "vitest";
import { barLayout, EXTRAS_FROM, FOLDS, LABELS_FROM, nextFold } from "./barLayout";
import { PANEL_MARGIN, placePanel } from "./panelPlace";

describe("the top bar", () => {
  it("gives up the extras, then the labels, as the window narrows", () => {
    expect(barLayout(EXTRAS_FROM)).toEqual({ extras: true, labels: true, exportLabel: true });
    expect(barLayout(LABELS_FROM)).toEqual({ extras: false, labels: true, exportLabel: true });
    expect(barLayout(LABELS_FROM - 1)).toEqual({ extras: false, labels: false, exportLabel: true });
    expect(barLayout(640)).toEqual({ extras: false, labels: false, exportLabel: false });
  });

  it("folds the colours first, then the tool's options, only when they do not fit", () => {
    expect(nextFold(FOLDS.none, 400, 400)).toBe(FOLDS.none);
    expect(nextFold(FOLDS.none, 401, 400)).toBe(FOLDS.colours);
    expect(nextFold(FOLDS.colours, 401, 400)).toBe(FOLDS.options);
    expect(nextFold(FOLDS.options, 401, 400)).toBe(FOLDS.options);
  });
});

describe("placing a panel", () => {
  const view = { width: 1000, height: 700 };
  it("opens under its button when there is room", () => {
    expect(placePanel({ left: 300, top: 58, width: 280 }, 300, view)).toEqual({ shift: 0, maxHeight: 634 });
    expect(placePanel({ left: 300, top: 58, width: 280 }, 420, view).shift).toBe(120);
  });

  it("stays inside the window at both edges", () => {
    expect(900 + placePanel({ left: 900, top: 58, width: 280 }, 900, view).shift).toBe(1000 - PANEL_MARGIN - 280);
    expect(placePanel({ left: 0, top: 58, width: 280 }, 0, view).shift).toBe(PANEL_MARGIN);
    expect(placePanel({ left: 100, top: 58, width: 1200 }, 100, view).shift).toBe(PANEL_MARGIN - 100);
  });

  it("keeps a usable height in a very short window", () => {
    expect(placePanel({ left: 0, top: 58, width: 100 }, 0, { width: 400, height: 90 }).maxHeight).toBe(96);
  });
});
