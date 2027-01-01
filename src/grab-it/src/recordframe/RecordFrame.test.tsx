import { act, render, screen } from "@testing-library/react";
import { emit } from "@tauri-apps/api/event";
import { afterEach, describe, expect, it, vi } from "vitest";
import RecordFrame from "./RecordFrame";
import { frameOptions, type FrameOptions } from "./api";
import { RECORD_BAR_EVENT, type BarStatus } from "../recordbar/api";
import { mockCommands } from "../test/mockCommands";

const RECORDING: BarStatus = {
  phase: "recording",
  countdownEndsAt: null,
  startedAt: Date.now() - 5_000,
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

const countdown = (endsIn = 2_500): BarStatus => ({
  ...RECORDING,
  phase: "countdown",
  startedAt: null,
  countdownEndsAt: Date.now() + endsIn,
});

const options = (shape: FrameOptions["shape"], isProtected = false): FrameOptions => ({
  shape,
  margin: shape === "screen" ? 0 : 6,
  protected: isProtected,
  solid: false,
});

afterEach(() => {
  vi.useRealTimers();
  window.location.hash = "";
});

describe("frameOptions", () => {
  it("reads the shape, the margin and the protection from the hash", () => {
    expect(frameOptions("#/recordframe?shape=window&margin=7.5&protected=1")).toEqual({
      shape: "window",
      margin: 7.5,
      protected: true,
      solid: false,
    });
    expect(frameOptions("#/recordframe?shape=screen&margin=0&protected=0&solid=1")).toEqual({
      shape: "screen",
      margin: 0,
      protected: false,
      solid: true,
    });
  });

  it("is a region with no margin when the hash says nothing it knows", () => {
    expect(frameOptions("#/recordframe")).toEqual({ shape: "region", margin: 0, protected: false, solid: false });
    expect(frameOptions("#/recordframe?shape=star&margin=-4")).toEqual({ shape: "region", margin: 0, protected: false, solid: false });
  });
});

describe("RecordFrame", () => {
  it.each([
    { what: "a region with a dashed edge", shown: options("region"), rounded: "false", bracketAt: "3px", edges: 1 },
    { what: "a window left out of the recording with a rounded edge", shown: options("window", true), rounded: "true", bracketAt: "3px", edges: 1 },
    { what: "a recorded window with a square edge", shown: options("window"), rounded: "false", bracketAt: "3px", edges: 1 },
    { what: "a whole display with no edge", shown: options("screen", true), rounded: "false", bracketAt: "0px", edges: 0 },
  ])("marks $what and four brackets", ({ shown, rounded, bracketAt, edges }) => {
    render(<RecordFrame options={shown} status={RECORDING} />);
    const frame = screen.getByTestId("recordframe");
    expect(frame).toHaveAttribute("data-shape", shown.shape);
    expect(frame).toHaveAttribute("data-rounded", rounded);
    expect(frame.style.getPropertyValue("--rf-margin")).toBe(`${shown.margin}px`);
    expect(frame.style.getPropertyValue("--rf-bracket-at")).toBe(bracketAt);
    expect(screen.queryAllByTestId("recordframe-edge")).toHaveLength(edges);
    expect(screen.getAllByTestId("recordframe-corner")).toHaveLength(4);
    expect(screen.queryByTestId("recordframe-count")).not.toBeInTheDocument();
  });

  it("keeps a display's brackets out of a recording that would show them", () => {
    const { rerender } = render(<RecordFrame options={options("screen")} status={countdown()} />);
    expect(screen.getAllByTestId("recordframe-corner")).toHaveLength(4);
    rerender(<RecordFrame options={options("screen")} status={RECORDING} />);
    expect(screen.queryByTestId("recordframe-corner")).not.toBeInTheDocument();
  });

  it("counts down in the middle, and drops the number as the countdown runs out", () => {
    vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] });
    render(<RecordFrame options={options("region")} status={countdown()} />);
    const count = () => screen.queryByTestId("recordframe-count");
    expect(count()).toHaveTextContent("3");
    act(() => void vi.advanceTimersByTime(1_100));
    expect(count()).toHaveTextContent("2");
    for (let second = 0; second < 2; second += 1) act(() => void vi.advanceTimersByTime(1_010));
    expect(count()).not.toBeInTheDocument();
  });

  it("follows what the backend says the recording is doing, from when it opens", async () => {
    window.location.hash = "#/recordframe?shape=screen&margin=0&protected=0";
    mockCommands({ record_bar_status: () => countdown() }, { shouldMockEvents: true });
    const { unmount } = render(<RecordFrame />);
    expect(await screen.findByTestId("recordframe-count")).toHaveTextContent("3");
    await act(() => emit(RECORD_BAR_EVENT, RECORDING));
    expect(screen.queryByTestId("recordframe-count")).not.toBeInTheDocument();
    expect(screen.queryByTestId("recordframe-corner")).not.toBeInTheDocument();
    unmount();
    expect(document.documentElement).not.toHaveClass("recordframe-clear");
  });

});
