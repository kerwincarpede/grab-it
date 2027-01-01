import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { mockWindows } from "@tauri-apps/api/mocks";
import { mockCommands, type CommandCall } from "../test/mockCommands";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import RecordBar from "./RecordBar";
import { RECORD_BAR_EVENT, countdownLeft, formatClock, isSolid, recordedMs, untilNextSecond, type BarExtra, type BarStatus } from "./api";

const user = userEvent.setup({ delay: null });

const RECORDING: BarStatus = {
  phase: "recording",
  countdownEndsAt: null,
  startedAt: Date.now() - 65_000,
  pausedMs: 0,
  pausedAt: null,
  maxSeconds: null,
  format: "mp4",
  microphone: false,
  microphoneLost: false,
  system: null,
  systemLost: false,
  webcam: false,
};

interface Backend {
  calls: CommandCall[];
}

function mockBackend(status: BarStatus | null, options: { up?: boolean; room?: (extra: BarExtra) => boolean; level?: number; hotkeys?: Record<string, string> } = {}): Backend {
  const calls = mockCommands(
    {
      record_bar_status: () => status,
      record_bar_fit: (args) => {
        const extra = (args as { extra: BarExtra | null }).extra;
        return { up: options.up ?? false, shown: extra !== null && (options.room?.(extra) ?? true) };
      },
      record_bar_level: () => options.level ?? 0,
      effective_hotkeys: () => options.hotkeys ?? {},
    },
    { shouldMockEvents: true, otherwise: () => null },
  );
  return { calls };
}

const called = (backend: Backend, cmd: string) => backend.calls.filter((call) => call.cmd === cmd);
const lastFit = (backend: Backend) => {
  const fits = called(backend, "record_bar_fit");
  return fits[fits.length - 1]?.payload;
};

describe("the clock", () => {
  it("counts only the time it recorded, not paused", () => {
    const status = { ...RECORDING, startedAt: 1_000, pausedMs: 4_000, pausedAt: null };
    expect(recordedMs(status, 20_000)).toBe(15_000);
    expect(recordedMs({ ...status, pausedAt: 10_000 }, 20_000)).toBe(5_000);
    expect(recordedMs({ ...status, startedAt: null }, 20_000)).toBe(0);
  });

  it("reads as two-digit minutes and seconds, and hours once it runs that long", () => {
    expect(formatClock(0)).toBe("00:00");
    expect(formatClock(16_200)).toBe("00:16");
    expect(formatClock(65_400)).toBe("01:05");
    expect(formatClock(3_725_000)).toBe("1:02:05");
  });

  it("counts down in whole seconds, never showing 0", () => {
    const status = { ...RECORDING, phase: "countdown" as const, countdownEndsAt: 10_000 };
    expect(countdownLeft(status, 7_100)).toBe(3);
    expect(countdownLeft(status, 9_990)).toBe(1);
    expect(countdownLeft(status, 12_000)).toBe(1);
  });
});

describe("untilNextSecond", () => {
  it("waits for the clock's next second, and for nothing while it stands still", () => {
    const status = { ...RECORDING, startedAt: 1_000, pausedMs: 300 };
    expect(untilNextSecond(status, 3_500)).toBe(810);
    expect(untilNextSecond({ ...status, pausedAt: 3_000 }, 3_500)).toBeNull();
    expect(untilNextSecond({ ...status, startedAt: null }, 3_500)).toBeNull();
    expect(untilNextSecond({ ...status, phase: "saving" }, 3_500)).toBeNull();
    const countdown = { ...status, phase: "countdown" as const, countdownEndsAt: 10_000 };
    expect(untilNextSecond(countdown, 7_400)).toBe(610);
    expect(untilNextSecond(countdown, 7_000)).toBe(1_010);
    expect(untilNextSecond(countdown, 10_000)).toBeNull();
  });
});

describe("RecordBar", () => {
  it("shows the time, the microphone, Pause and a red Stop while it records, in a window fitted to them", async () => {
    const backend = mockBackend(RECORDING);
    render(<RecordBar />);
    expect(await screen.findByRole("timer")).toHaveTextContent(/^01:0\d$/);
    expect(screen.getByRole("button", { name: "Mute the microphone" })).toBeInTheDocument();
    expect(screen.getByTestId("recordbar-meter")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Pause" })).toHaveTextContent("Pause");
    expect(screen.getByRole("button", { name: "More" })).toHaveAttribute("aria-expanded", "false");
    const stop = screen.getByRole("button", { name: "Stop" });
    expect(stop).toHaveClass("recordbar-stop", "bar-main");
    expect(stop).toHaveTextContent("Stop");
    expect(stop).toHaveAttribute("data-tone", "record");
    expect(screen.getByText("Recording")).toHaveAttribute("data-shown", "true");
    expect(screen.getByText("Paused")).toHaveAttribute("data-shown", "false");
    await waitFor(() => expect(lastFit(backend)).toMatchObject({ extra: null }));
  });

  it("turns the dot amber while paused and slides Pause to Resume", async () => {
    const backend = mockBackend({ ...RECORDING, pausedAt: Date.now() });
    render(<RecordBar />);
    const resume = await screen.findByRole("button", { name: "Resume" });
    expect(resume).toHaveTextContent("Resume");
    expect(screen.queryByRole("button", { name: "Pause" })).not.toBeInTheDocument();
    expect(screen.getByText("Resume")).toHaveAttribute("data-shown", "true");
    expect(screen.getByText("Pause")).toHaveAttribute("data-shown", "false");
    expect(screen.getByText("Paused")).toHaveAttribute("data-shown", "true");
    expect(screen.getByText("Recording")).toHaveAttribute("data-shown", "false");
    const bar = screen.getByTestId("recordbar");
    expect(bar.querySelector(".recordbar-dot")).toHaveAttribute("data-paused", "true");
    expect(bar.querySelector(".recordbar-pill")).toHaveAttribute("data-paused", "true");
    expect(screen.getByRole("button", { name: "Stop" })).toBeInTheDocument();

    await user.click(resume);
    await waitFor(() => expect(called(backend, "record_pause")[0].payload).toEqual({ paused: false }));
  });

  it("shows a GIF's limit beside its time", async () => {
    mockBackend({ ...RECORDING, format: "gif", maxSeconds: 60, microphone: null });
    render(<RecordBar />);
    expect(await screen.findByRole("timer")).toHaveTextContent(/^01:0\d \/ 01:00$/);
    expect(screen.queryByRole("button", { name: /microphone/ })).not.toBeInTheDocument();
  });

  it("stops, pauses and mutes through the backend", async () => {
    const backend = mockBackend(RECORDING);
    render(<RecordBar />);
    await user.click(await screen.findByRole("button", { name: "Mute the microphone" }));
    await user.click(screen.getByRole("button", { name: "Pause" }));
    await user.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(called(backend, "record_stop")).toHaveLength(1));
    expect(called(backend, "record_mute")[0].payload).toEqual({ input: "microphone", muted: true });
    expect(called(backend, "record_pause")[0].payload).toEqual({ paused: true });
  });

  it("logs an action that failed, and stays as it was", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const calls = mockCommands({ record_bar_status: () => RECORDING, record_bar_fit: () => ({ up: false, shown: true }), record_bar_level: () => 0, record_stop: () => Promise.reject("ffmpeg is gone") }, { shouldMockEvents: true, otherwise: () => null });
    render(<RecordBar />);
    const stop = await screen.findByRole("button", { name: "Stop" });
    await user.click(stop);
    await waitFor(() => expect(logged).toHaveBeenCalledWith("Grab-it: ffmpeg is gone"));
    await user.click(stop);
    expect(calls.filter(({ cmd }) => cmd === "record_stop")).toHaveLength(2);
  });

  it("is dragged by its body but not its buttons, once an open menu is closed", async () => {
    const backend = mockBackend(RECORDING);
    mockWindows("recordbar");
    const drags = () => called(backend, "plugin:window|start_dragging").length;
    render(<RecordBar />);
    const time = await screen.findByRole("timer");
    const more = screen.getByRole("button", { name: "More" });
    fireEvent.mouseDown(more, { button: 0 });
    fireEvent.mouseDown(time, { button: 2 });
    expect(drags()).toBe(0);
    await user.click(more);
    fireEvent.mouseDown(time, { button: 0 });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(drags()).toBe(0);
    fireEvent.mouseDown(time, { button: 0 });
    expect(drags()).toBe(1);
  });

  it("shows when the microphone was disconnected, with nothing left to mute", async () => {
    mockBackend(RECORDING, { level: 0.5 });
    render(<RecordBar />);
    await screen.findByRole("button", { name: "Mute the microphone" });
    await act(() => emit(RECORD_BAR_EVENT, { ...RECORDING, microphoneLost: true }));
    expect(await screen.findByRole("button", { name: "Microphone disconnected" })).toBeDisabled();
    expect(screen.getByTestId("recordbar-meter")).toHaveAttribute("data-off", "true");
    await user.click(screen.getByRole("button", { name: "More" }));
    expect(screen.queryByRole("menuitemcheckbox", { name: "Microphone" })).not.toBeInTheDocument();
  });

  it("shows when the system sound was cut off, beside a microphone that goes on", async () => {
    mockBackend({ ...RECORDING, system: false });
    render(<RecordBar />);
    await screen.findByRole("button", { name: "Mute the microphone" });
    expect(screen.queryByRole("button", { name: /system sound/i })).not.toBeInTheDocument();
    await act(() => emit(RECORD_BAR_EVENT, { ...RECORDING, system: false, systemLost: true }));
    expect(await screen.findByRole("button", { name: "System sound disconnected" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Mute the microphone" })).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "More" }));
    expect(screen.queryByRole("menuitemcheckbox", { name: "System sound" })).not.toBeInTheDocument();
  });

  it("follows what the backend says, such as a pause", async () => {
    mockBackend(RECORDING);
    render(<RecordBar />);
    await screen.findByRole("button", { name: "Pause" });
    await act(() => emit(RECORD_BAR_EVENT, { ...RECORDING, pausedAt: Date.now(), microphone: true }));
    expect(await screen.findByRole("button", { name: "Resume" })).toBeInTheDocument();
    expect(screen.getByRole("timer")).toHaveAccessibleName("Paused");
    expect(screen.getByText("Paused")).toHaveAttribute("data-shown", "true");
    expect(screen.getByRole("button", { name: "Turn the microphone on" })).toHaveAttribute("aria-pressed", "true");
  });

  it("offers the system sound on the pill when there is no microphone", async () => {
    const backend = mockBackend({ ...RECORDING, microphone: null, system: false });
    render(<RecordBar />);
    await user.click(await screen.findByRole("button", { name: "Mute the system sound" }));
    await waitFor(() => expect(called(backend, "record_mute")[0].payload).toEqual({ input: "system", muted: true }));
  });

  it("opens a menu of the rest and fits the window to it", async () => {
    const backend = mockBackend({ ...RECORDING, system: false, startedAt: Date.now() - 2_000 });
    render(<RecordBar />);
    await user.click(await screen.findByRole("button", { name: "More" }));
    expect(screen.getByRole("menu", { name: "Recording options" })).toBeInTheDocument();
    expect(screen.getByRole("menuitemcheckbox", { name: "Microphone" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("menuitemcheckbox", { name: "System sound" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("menuitemcheckbox", { name: "Webcam" })).toHaveAttribute("aria-checked", "false");
    await waitFor(() => expect(lastFit(backend)).toMatchObject({ extra: { height: expect.any(Number) } }));

    for (const name of ["Webcam", "Microphone", "System sound"]) await user.click(screen.getByRole("menuitemcheckbox", { name }));
    await waitFor(() => expect(called(backend, "record_webcam")[0].payload).toEqual({ shown: true }));
    expect(called(backend, "record_mute").map(({ payload }) => payload)).toEqual([
      { input: "microphone", muted: true },
      { input: "system", muted: true },
    ]);
    fireEvent.keyDown(window, { key: "Enter" });
    expect(called(backend, "record_stop")).toHaveLength(0);

    await user.click(screen.getByRole("menuitem", { name: "Restart" }));
    await waitFor(() => expect(called(backend, "record_restart")).toHaveLength(1));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("discards and moves itself back from the menu", async () => {
    const backend = mockBackend({ ...RECORDING, startedAt: Date.now() - 2_000 });
    render(<RecordBar />);
    await user.click(await screen.findByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Discard" }));
    await user.click(screen.getByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Move back to the top" }));
    await waitFor(() => expect(called(backend, "record_bar_reset")).toHaveLength(1));
    expect(called(backend, "record_discard")).toHaveLength(1);
  });

  it("asks once more before it throws away more than a few seconds", async () => {
    const backend = mockBackend(RECORDING);
    render(<RecordBar />);
    await user.click(await screen.findByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Restart" }));
    expect(screen.getByRole("menuitem", { name: /^Restart, lose 01:0\d\?$/ })).toBeInTheDocument();
    await user.click(screen.getByRole("menuitem", { name: "Discard" }));
    expect(called(backend, "record_restart")).toHaveLength(0);
    expect(called(backend, "record_discard")).toHaveLength(0);
    await user.click(screen.getByRole("menuitem", { name: /^Discard 01:0\d\?$/ }));
    await waitFor(() => expect(called(backend, "record_discard")).toHaveLength(1));
  });

  it("explains a button after a moment, with its shortcut only while that works", async () => {
    const backend = mockBackend(RECORDING, { hotkeys: { recordStop: "Alt+Shift+S" } });
    render(<RecordBar />);
    await user.hover(await screen.findByRole("button", { name: "Stop" }));
    expect(await screen.findByRole("tooltip")).toHaveTextContent("Stop and saveAlt+Shift+S");
    await waitFor(() => expect(lastFit(backend)).toMatchObject({ extra: { height: expect.any(Number) } }));

    await user.hover(screen.getByRole("button", { name: "Pause" }));
    await waitFor(() => expect(screen.getByRole("tooltip")).toHaveTextContent(/^Pause recording$/));
    await user.unhover(screen.getByRole("button", { name: "Pause" }));
    fireEvent.mouseLeave(screen.getByTestId("recordbar"));
    await waitFor(() => expect(screen.queryByRole("tooltip")).not.toBeInTheDocument());
    await waitFor(() => expect(lastFit(backend)).toMatchObject({ extra: null }));
  });

  describe("where time matters", () => {
    beforeEach(() => {
      vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
      vi.spyOn(window.screen, "availHeight", "get").mockReturnValue(1080);
    });
    afterEach(() => {
      vi.useRealTimers();
      vi.restoreAllMocks();
      Reflect.deleteProperty(document, "elementFromPoint");
    });

    const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    const bar = () => screen.getByTestId("recordbar");
    const openMenu = () => {
      const more = screen.getByRole("button", { name: "More" });
      fireEvent.mouseMove(more);
      fireEvent.click(more, { detail: 1 });
    };

    it("keeps a tip that opens upward while the pointer rests on its button", async () => {
      vi.spyOn(window, "screenY", "get").mockReturnValue(1005);
      mockBackend(RECORDING, { up: true });
      render(<RecordBar status={RECORDING} />);
      const stop = screen.getByRole("button", { name: "Stop" });
      fireEvent.mouseOver(stop, { clientY: 35, screenY: 1040 });
      await wait(450);
      expect(screen.getByRole("tooltip")).toHaveTextContent("Stop and save");
      expect(bar()).toHaveAttribute("data-up", "true");

      vi.spyOn(window, "screenY", "get").mockReturnValue(971);
      const at = vi.fn(() => stop);
      Object.defineProperty(document, "elementFromPoint", { configurable: true, value: at });
      fireEvent.mouseOver(bar(), { clientY: 35, screenY: 1040 });
      await wait(1_000);
      expect(at).toHaveBeenCalledWith(0, 69);
      expect(screen.getByRole("tooltip")).toBeInTheDocument();

      fireEvent.mouseLeave(bar());
      fireEvent.mouseOver(stop, { clientY: 69, screenY: 1040 });
      await wait(1_000);
      expect(screen.getByRole("tooltip")).toBeInTheDocument();
      fireEvent.mouseLeave(bar());
      await wait(300);
      expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    });

    it("opens its tips downward in the upper half of the screen", async () => {
      mockBackend(RECORDING);
      render(<RecordBar status={RECORDING} />);
      fireEvent.mouseOver(screen.getByRole("button", { name: "Stop" }));
      await wait(450);
      expect(screen.getByRole("tooltip")).toBeInTheDocument();
      expect(bar()).toHaveAttribute("data-up", "false");
    });

    it("closes the menu once the pointer has been away for a moment", async () => {
      mockBackend(RECORDING);
      render(<RecordBar status={RECORDING} />);
      openMenu();
      await wait(5_000);
      expect(screen.getByRole("menu")).toBeInTheDocument();
      fireEvent.mouseLeave(bar());
      await wait(1_300);
      fireEvent.mouseMove(screen.getByRole("menu"));
      await wait(3_000);
      expect(screen.getByRole("menu")).toBeInTheDocument();
      fireEvent.mouseLeave(bar());
      await wait(1_400);
      expect(screen.getByRole("menu")).toBeInTheDocument();
      await wait(200);
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    });

    it("keeps the menu while Restart waits for its second click, then stops asking", async () => {
      const backend = mockBackend(RECORDING);
      render(<RecordBar status={RECORDING} />);
      openMenu();
      fireEvent.click(screen.getByRole("menuitem", { name: "Restart" }), { detail: 1 });
      fireEvent.mouseLeave(bar());
      await wait(4_800);
      expect(screen.getByRole("menuitem", { name: /^Restart, lose/ })).toBeInTheDocument();
      await wait(400);
      expect(screen.getByRole("menuitem", { name: "Restart" })).toBeInTheDocument();
      await wait(1_500);
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
      expect(called(backend, "record_restart")).toHaveLength(0);
    });

    it("keeps the menu while it is used from the keyboard", async () => {
      mockBackend(RECORDING);
      render(<RecordBar status={RECORDING} />);
      fireEvent.click(screen.getByRole("button", { name: "More" }), { detail: 0 });
      await wait(5_000);
      expect(screen.getByRole("menu")).toBeInTheDocument();
      fireEvent.mouseMove(bar());
      fireEvent.mouseLeave(bar());
      await wait(1_000);
      fireEvent.keyDown(screen.getByRole("menuitem", { name: "Discard" }), { key: "Tab" });
      await wait(5_000);
      expect(screen.getByRole("menu")).toBeInTheDocument();
      fireEvent.blur(window);
      await wait(1_600);
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    });
  });

  it("shows no tip where it would be recorded", async () => {
    const backend = mockBackend(RECORDING, { room: () => false });
    render(<RecordBar />);
    await user.hover(await screen.findByRole("button", { name: "Stop" }));
    const row = (await screen.findByRole("tooltip")).parentElement;
    await waitFor(() => expect(lastFit(backend)).toMatchObject({ extra: { overArea: false } }));
    expect(row).toHaveAttribute("data-shown", "false");
  });

  it("lays the menu out in two columns before it covers the recorded area", async () => {
    const backend = mockBackend(RECORDING, { room: (extra) => extra.overArea });
    render(<RecordBar />);
    const more = await screen.findByRole("button", { name: "More" });
    await user.click(more);
    const menu = screen.getByRole("menu");
    await waitFor(() => expect(menu.parentElement).toHaveAttribute("data-shown", "true"));
    expect(menu).toHaveAttribute("data-wide", "true");
    expect(lastFit(backend)).toMatchObject({ extra: { overArea: true } });
    await user.click(more);
    await waitFor(() => expect(lastFit(backend)).toMatchObject({ extra: null }));
    const before = called(backend, "record_bar_fit").length;
    await user.click(more);
    await waitFor(() => expect(called(backend, "record_bar_fit").length).toBeGreaterThan(before));
    expect(called(backend, "record_bar_fit")[before].payload).toMatchObject({ extra: { overArea: false } });
  });

  it("is measured again when its fonts have loaded", async () => {
    const backend = mockBackend({ ...RECORDING, startedAt: null, phase: "countdown" });
    let loaded = () => {};
    const ready = new Promise<void>((resolve) => (loaded = resolve));
    Object.defineProperty(document, "fonts", { configurable: true, value: { ready } });
    const width = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(347);
    try {
      render(<RecordBar />);
      await waitFor(() => expect(lastFit(backend)).toMatchObject({ width: 367 }));
      width.mockReturnValue(333);
      loaded();
      await waitFor(() => expect(lastFit(backend)).toMatchObject({ width: 353 }));
    } finally {
      width.mockRestore();
      Reflect.deleteProperty(document, "fonts");
    }
  });

  it("fills its window where nothing can be seen through", async () => {
    window.location.hash = "#/recordbar?solid=1";
    try {
      const backend = mockBackend(RECORDING);
      const { unmount } = render(<RecordBar />);
      expect(await screen.findByTestId("recordbar")).toHaveAttribute("data-solid", "true");
      expect(document.documentElement).toHaveClass("recordbar-solid");
      await waitFor(() => expect(lastFit(backend)).toMatchObject({ width: 0, height: 0 }));
      unmount();
      expect(document.documentElement).not.toHaveClass("recordbar-solid");
    } finally {
      window.location.hash = "";
    }
    expect(isSolid("#/recordbar")).toBe(false);
  });

  it("puts the menu above the pill when the backend opens it upwards", async () => {
    mockBackend(RECORDING, { up: true });
    render(<RecordBar />);
    await user.click(await screen.findByRole("button", { name: "More" }));
    await waitFor(() => expect(screen.getByTestId("recordbar")).toHaveAttribute("data-up", "true"));
    const bar = screen.getByTestId("recordbar");
    expect(bar.firstElementChild).toContainElement(screen.getByRole("menu"));
  });

  it("already looks like a recording in the moment between the countdown and the first frame", async () => {
    mockBackend({ ...RECORDING, phase: "countdown", startedAt: null, countdownEndsAt: null });
    render(<RecordBar />);
    expect(await screen.findByRole("timer", { name: "Recording" })).toHaveTextContent("00:00");
    expect(screen.queryByText("Recording in")).not.toBeInTheDocument();
  });

  it("counts down with a ring, Start now and a way to cancel", async () => {
    const backend = mockBackend({ ...RECORDING, phase: "countdown", startedAt: null, countdownEndsAt: Date.now() + 2_500 });
    render(<RecordBar />);
    expect(await screen.findByRole("timer", { name: "Seconds left" })).toHaveTextContent("3");
    expect(screen.getByText("Recording in")).toBeInTheDocument();
    expect(screen.getByTestId("recordbar").querySelector(".bar-ring")).toHaveAttribute("data-tone", "record");
    expect(screen.queryByRole("button", { name: "Pause" })).not.toBeInTheDocument();
    const startNow = screen.getByRole("button", { name: /Start now/ });
    expect(startNow).toHaveAttribute("data-tone", "record");
    await user.click(startNow);
    await waitFor(() => expect(called(backend, "record_start_now")).toHaveLength(1));
    expect(called(backend, "record_stop")).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Cancel recording" }));
    await waitFor(() => expect(called(backend, "record_stop")).toHaveLength(1));
    expect(called(backend, "record_start_now")).toHaveLength(1);
  });

  it("starts now with Enter and cancels with Esc during the countdown", async () => {
    const backend = mockBackend({ ...RECORDING, phase: "countdown", startedAt: null, countdownEndsAt: Date.now() + 5_000 });
    render(<RecordBar />);
    await screen.findByRole("button", { name: /Start now/ });
    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() => expect(called(backend, "record_start_now")).toHaveLength(1));
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(called(backend, "record_stop")).toHaveLength(1));
  });

  it("pauses and resumes with Space and stops with Enter, but never on Esc or on a focused button", async () => {
    const recording = { ...RECORDING, microphone: null };
    const backend = mockBackend(recording);
    render(<RecordBar />);
    const pause = await screen.findByRole("button", { name: "Pause" });
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.keyDown(pause, { key: "Enter" });
    fireEvent.keyDown(pause, { key: " " });
    expect(called(backend, "record_stop")).toHaveLength(0);
    expect(called(backend, "record_pause")).toHaveLength(0);

    fireEvent.keyDown(window, { key: " " });
    await act(() => emit(RECORD_BAR_EVENT, { ...recording, pausedAt: Date.now() }));
    fireEvent.keyDown(window, { key: " " });
    await waitFor(() => expect(called(backend, "record_pause").map(({ payload }) => payload)).toEqual([{ paused: true }, { paused: false }]));
    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() => expect(called(backend, "record_stop")).toHaveLength(1));
  });

  it("empties the ring as the seconds go", () => {
    vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] });
    try {
      vi.setSystemTime(1_000_000);
      mockBackend(null);
      const status: BarStatus = { ...RECORDING, phase: "countdown", startedAt: null, countdownEndsAt: 1_003_000 };
      render(<RecordBar status={status} />);
      const ring = () => Number(screen.getByTestId("recordbar").querySelector(".bar-ring-fg")?.getAttribute("stroke-dashoffset"));
      const full = ring();
      for (let second = 0; second < 2; second += 1) act(() => void vi.advanceTimersByTime(1_010));
      expect(screen.getByRole("timer", { name: "Seconds left" })).toHaveTextContent("1");
      expect(ring()).toBeGreaterThan(full);
    } finally {
      vi.useRealTimers();
    }
  });

  it("says it is saving once stopped", async () => {
    mockBackend({ ...RECORDING, phase: "saving" });
    render(<RecordBar />);
    expect(await screen.findByRole("status")).toHaveTextContent("Saving…");
    expect(screen.queryByRole("button", { name: "Stop" })).not.toBeInTheDocument();
  });

  it("shows nothing when nothing is recording", async () => {
    const backend = mockBackend(null);
    render(<RecordBar />);
    await waitFor(() => expect(called(backend, "record_bar_status")).toHaveLength(1));
    expect(screen.queryByTestId("recordbar")).not.toBeInTheDocument();
  });

  it("lights the meter as loud as the microphone is", async () => {
    mockBackend(RECORDING, { level: 0.25 });
    render(<RecordBar />);
    const meter = await screen.findByTestId("recordbar-meter");
    await waitFor(() => expect(meter.querySelectorAll('[data-on="true"]')).toHaveLength(3));
  });
});
