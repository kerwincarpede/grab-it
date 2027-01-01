import { render, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import App from "./App";
import { routeFromHash } from "./routes";
import { mockCommands, type CommandResult } from "./test/mockCommands";
import { testSettings } from "./test/settingsFixture";

const BAR_STATUS: CommandResult<"record_bar_status"> = {
  phase: "recording",
  countdownEndsAt: null,
  startedAt: 0,
  pausedMs: 0,
  pausedAt: null,
  maxSeconds: null,
  format: "mp4",
  microphone: null,
  microphoneLost: false,
  system: null,
  systemLost: false,
  webcam: false,
};

describe("App", () => {
  it.each([
    ["app", "nav.sidebar"],
    ["hub", "main.hub"],
    ["settings", "main.settings"],
    ["overlay", "[data-testid=overlay]"],
    ["library", "main.library"],
    ["quick", "[data-testid=quick]"],
    ["pin", "[data-testid=pin]"],
    ["welcome", "main.welcome"],
    ["webcam", "[data-testid=webcam]"],
    ["recordbar", "[data-testid=recordbar]"],
    ["recordframe", "[data-testid=recordframe]"],
    ["stepsbar", "main.stepsbar"],
    ["scrollbar", "[data-testid=scrollbar]"],
    ["timerbar", "main.timerbar"],
    ["home", "main.home"],
  ] as const)("shows the %s window for its route", async (route, window) => {
    mockCommands(
      {
        get_settings: () => testSettings(),
        library_filter_options: () => ({ apps: [], tags: [], categories: [] }),
        library_list: () => ({ shots: [], offset: 0, total: 0 }),
        ocr_status: () => ({ state: "idle" }),
        ai_status: () => ({ state: "idle", done: 0, total: 0, error: null, provider: "endpoint", current: null }),
        record_bar_status: () => BAR_STATUS,
        steps_bar_taken: () => ({ taken: 0, failed: 0 }),
      },
      { shouldMockEvents: true, otherwise: () => null },
    );
    const { container } = render(<App route={route} />);
    await waitFor(() => expect(container.querySelector(window)).toBeInTheDocument());
  });
});

describe("routeFromHash", () => {
  it.each([
    ["#/app/settings", "app"],
    ["#/hub", "hub"],
    ["#/stepsbar", "stepsbar"],
    ["#/scrollbar", "scrollbar"],
    ["#/timerbar?ends=1700000010000", "timerbar"],
    ["#/settings", "settings"],
    ["#/overlay", "overlay"],
    ["#/editor", "editor"],
    ["#/recording", "recording"],
    ["#/library", "library"],
    ["#/quick", "quick"],
    ["#/pin", "pin"],
    ["#/webcam?shape=arch&mirror=0&camera=abc", "webcam"],
    ["#/recordbar", "recordbar"],
    ["#/recordframe?shape=window&margin=6&protected=1", "recordframe"],
    ["#/welcome", "welcome"],
    ["#/guide", "guide"],
    ["#settings", "settings"],
    ["#/settings?tab=general", "settings"],
    ["", "home"],
    ["#/unknown", "home"],
  ] as const)("maps %j to %s", (hash, route) => {
    expect(routeFromHash(hash)).toBe(route);
  });
});
