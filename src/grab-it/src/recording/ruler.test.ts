import { describe, expect, it } from "vitest";
import { frameStep, rangeLabel, rulerStep, rulerTicks } from "./ruler";

const labels = (ticks: ReturnType<typeof rulerTicks>) => ticks.flatMap((tick) => (tick.label === null ? [] : [tick.label]));

describe("the time ruler", () => {
  it.each([
    [1000 / 32_000, 5000, 1000],
    [1000 / 600_000, 60_000, 12_000],
    [0.4, 200, 40],
    [1000 / 14_400_000, 1_800_000, 360_000],
  ])("spaces its labels to be read at %f px a millisecond", (pxPerMs, majorMs, minorMs) => {
    expect(rulerStep(pxPerMs)).toEqual({ majorMs, minorMs });
  });

  it("counts from where the kept part starts, and marks nothing outside it", () => {
    const ticks = rulerTicks({ startMs: 0, endMs: 32_000, width: 1000 }, { startMs: 3300, endMs: 15_000 });
    expect(labels(ticks)).toEqual(["0:00", "0:05", "0:10"]);
    expect(ticks[0].ms).toBe(3300);
    expect(ticks.every((tick) => tick.ms <= 15_000)).toBe(true);
  });

  it("draws only what is in view, with tenths once it is zoomed in far enough", () => {
    const ticks = rulerTicks({ startMs: 60_000, endMs: 62_000, width: 800 }, { startMs: 0, endMs: 600_000 });
    expect(labels(ticks)).toContain("1:00.2");
    expect(ticks.length).toBeLessThan(130);
    expect(ticks[0].ms).toBeGreaterThanOrEqual(59_800);
  });

  it("leaves out a label that would run past the end of the timeline", () => {
    const view = { startMs: 0, endMs: 32_000, width: 1544 };
    expect(labels(rulerTicks(view, { startMs: 0, endMs: 32_000 }))).toContain("0:32");
    const ticks = rulerTicks(view, { startMs: 0, endMs: 32_000 }, 32_000);
    expect(labels(ticks).pop()).toBe("0:30");
    expect(ticks[ticks.length - 1].ms).toBe(32_000);
  });

  it("is empty until the timeline has a size", () => {
    expect(rulerTicks({ startMs: 0, endMs: 0, width: 0 }, { startMs: 0, endMs: 0 })).toEqual([]);
  });
});

describe("stepping by frames", () => {
  it.each([30, 60, 25, 24])("goes forward and back over the same frames at %i fps", (fps) => {
    let ms = 0;
    const there: number[] = [];
    for (let frame = 0; frame < 200; frame++) {
      ms = frameStep(ms, 1, fps);
      there.push(ms);
      expect(Math.floor((ms * fps) / 1000)).toBe(frame + 1);
    }
    for (let frame = 199; frame > 0; frame--) {
      ms = frameStep(ms, -1, fps);
      expect(ms).toBe(there[frame - 1]);
    }
    expect(frameStep(0, -1, fps)).toBe(0);
  });
});

describe("a clip's time range", () => {
  it("shows whole seconds, and tenths for a short clip", () => {
    expect(rangeLabel(4000, 13_400)).toBe("0:04–0:13");
    expect(rangeLabel(4200, 5100)).toBe("0:04.2–0:05.1");
  });
});
