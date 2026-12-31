import { describe, expect, it } from "vitest";
import { soundStep, type SoundNow } from "./soundStep";

const step = (now: Partial<SoundNow>) => soundStep({ driftS: 0, rate: 1, jumped: false, sinceSeekMs: Infinity, sinceRateMs: Infinity, ...now });

describe("soundStep", () => {
  it("leaves sound that is in step alone", () => {
    expect(step({ driftS: 0.02 })).toBe(1);
    expect(step({ driftS: -0.02 })).toBe(1);
  });

  it("nudges sound that drifts by one fixed step until it is in step again", () => {
    expect(step({ driftS: 0.05 })).toBe(0.97);
    expect(step({ driftS: -0.05 })).toBe(1.03);
    expect(step({ driftS: -0.02, rate: 1.03 })).toBe(1.03);
    expect(step({ driftS: -0.005, rate: 1.03 })).toBe(1);
  });

  it("changes the rate at most four times a second", () => {
    expect(step({ driftS: 0.05, sinceRateMs: 100 })).toBe(1);
    expect(step({ driftS: 0, rate: 1.03, sinceRateMs: 100 })).toBe(1.03);
  });

  it("seeks sound that is far off", () => {
    expect(step({ driftS: 0.2 })).toBe("seek");
    expect(step({ driftS: -0.2 })).toBe("seek");
  });

  it("gives a seek a second to take hold, unless the playhead jumped", () => {
    expect(step({ driftS: -0.2, sinceSeekMs: 300 })).toBe(1.03);
    expect(step({ driftS: -0.2, sinceSeekMs: 300, jumped: true })).toBe("seek");
  });
});
