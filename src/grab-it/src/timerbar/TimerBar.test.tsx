import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { mockCommands } from "../test/mockCommands";
import { afterEach, describe, expect, it, vi } from "vitest";
import TimerBar from "./TimerBar";
import { endsFromHash, secondsLeft } from "./api";

const user = userEvent.setup({ delay: null });

function backend(fail = false) {
  return mockCommands(
    {
      timer_bar_cancel: () => {
        if (fail) throw new Error("no countdown");
      },
      timer_bar_start_now: () => {
        if (fail) throw new Error("no countdown");
      },
    },
    { otherwise: () => null },
  );
}

function openAt(ends: number) {
  window.location.hash = `#/timerbar?ends=${ends}`;
}

afterEach(() => {
  vi.useRealTimers();
  window.location.hash = "";
});

describe("secondsLeft", () => {
  it("rounds the seconds left up", () => {
    expect(secondsLeft(10_000, 0)).toBe(10);
    expect(secondsLeft(10_000, 1)).toBe(10);
    expect(secondsLeft(10_000, 1_000)).toBe(9);
    expect(secondsLeft(10_000, 9_001)).toBe(1);
  });

  it("never shows less than 1", () => {
    expect(secondsLeft(10_000, 10_000)).toBe(1);
    expect(secondsLeft(10_000, 12_000)).toBe(1);
    expect(secondsLeft(null, 0)).toBe(1);
  });

  it("reads the end time from the hash", () => {
    expect(endsFromHash("#/timerbar?ends=1700000010000")).toBe(1_700_000_010_000);
    expect(endsFromHash("#/timerbar")).toBeNull();
    expect(endsFromHash("#/timerbar?ends=soon")).toBeNull();
  });
});

describe("TimerBar", () => {
  it("counts down the seconds left", () => {
    vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
    vi.setSystemTime(1_000_000);
    backend();
    openAt(1_000_000 + 3_000);
    render(<TimerBar />);
    expect(screen.getByRole("timer", { name: "Seconds left" })).toHaveTextContent("3");
    expect(screen.getByText("Capturing in")).toBeInTheDocument();
    expect(document.querySelector(".bar-ring")).toHaveAttribute("data-tone", "capture");
    act(() => {
      vi.advanceTimersByTime(1_000);
    });
    expect(screen.getByRole("timer", { name: "Seconds left" })).toHaveTextContent("2");
    act(() => {
      vi.advanceTimersByTime(2_500);
    });
    expect(screen.getByRole("timer", { name: "Seconds left" })).toHaveTextContent("1");
  });

  it("cancels the capture once", async () => {
    const calls = backend();
    openAt(Date.now() + 10_000);
    render(<TimerBar />);
    const cancel = screen.getByRole("button", { name: "Cancel" });
    await user.click(cancel);
    expect(cancel).toBeDisabled();
    await user.click(cancel);
    expect(calls.filter((call) => call.cmd === "timer_bar_cancel")).toHaveLength(1);
  });

  it("captures at once from Start now, the blue main button", async () => {
    const calls = backend();
    openAt(Date.now() + 10_000);
    render(<TimerBar />);
    const startNow = screen.getByRole("button", { name: /Start now/ });
    expect(startNow).toHaveClass("bar-main");
    expect(startNow).not.toHaveAttribute("data-tone");
    await user.click(startNow);
    expect(startNow).toBeDisabled();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(calls.filter((call) => call.cmd === "timer_bar_start_now")).toHaveLength(1);
    expect(calls.filter((call) => call.cmd === "timer_bar_cancel")).toHaveLength(0);
  });

  it.each([
    { key: "Enter", does: "starts now", cmd: "timer_bar_start_now" },
    { key: "Escape", does: "cancels", cmd: "timer_bar_cancel" },
  ])("$does once with $key, unless a button has the focus", async ({ key, cmd }) => {
    const calls = backend();
    openAt(Date.now() + 10_000);
    render(<TimerBar />);
    fireEvent.keyDown(screen.getByRole("button", { name: "Cancel" }), { key });
    fireEvent.keyDown(window, { key: "a" });
    expect(calls).toHaveLength(0);
    fireEvent.keyDown(window, { key });
    fireEvent.keyDown(window, { key });
    await waitFor(() => expect(calls.map((call) => call.cmd)).toEqual([cmd]));
  });

  it("promises its keys only while it has the keyboard", () => {
    backend();
    openAt(Date.now() + 10_000);
    render(<TimerBar />);
    const startNow = screen.getByRole("button", { name: /Start now/ });
    fireEvent.focus(window);
    expect(startNow).toHaveAttribute("aria-keyshortcuts", "Enter");
    expect(startNow).toHaveTextContent("↵");
    fireEvent.blur(window);
    expect(startNow).not.toHaveAttribute("aria-keyshortcuts");
    expect(startNow).not.toHaveTextContent("↵");
  });

  it.each(["Start now", "Cancel"])("can press %s again when it failed", async (name) => {
    backend(true);
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    openAt(Date.now() + 10_000);
    render(<TimerBar />);
    const pressed = screen.getByRole("button", { name: new RegExp(name) });
    await user.click(pressed);
    await waitFor(() => expect(pressed).toBeEnabled());
    expect(logged).toHaveBeenCalledWith("Grab-it: no countdown");
  });
});
