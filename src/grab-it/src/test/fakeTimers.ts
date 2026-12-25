import { act } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";

export function fakeTimersInEachTest() {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    Object.assign(globalThis, { jest: { advanceTimersByTime: (ms: number) => vi.advanceTimersByTime(ms) } });
  });
  afterEach(() => {
    vi.useRealTimers();
    Reflect.deleteProperty(globalThis, "jest");
  });
}

export async function pass(ms: number) {
  await act(() => vi.advanceTimersByTimeAsync(ms));
}
