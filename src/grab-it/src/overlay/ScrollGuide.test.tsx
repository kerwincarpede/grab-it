import { act, render, renderHook, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import ScrollGuide from "./ScrollGuide";
import { RECHECK_MS, useAccessibility } from "./useAccessibility";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";
import { mockCommands } from "../test/mockCommands";

type Props = Parameters<typeof ScrollGuide>[0];

function props(overrides: Partial<Props> = {}): Props {
  return {
    stage: "choose",
    byHand: false,
    onByHand: vi.fn(),
    accessibility: true,
    edge: "bottom",
    top: 0,
    onStart: vi.fn(),
    onDocs: vi.fn(),
    ...overrides,
  };
}

function guide(overrides: Partial<Props> = {}): Props {
  const given = props(overrides);
  render(<ScrollGuide {...given} />);
  return given;
}

function steps() {
  const list = screen.getByRole("complementary", { name: "Scrolling capture" }).querySelector("ol");
  return within(list as HTMLElement).getAllByRole("listitem");
}

function points() {
  return within(screen.getByRole("status"))
    .getAllByRole("listitem")
    .map((item) => item.textContent);
}

describe("ScrollGuide", () => {
  it("shows three steps with only the first current, and that Esc cancels", () => {
    guide();
    expect(screen.getByRole("heading", { name: "Scrolling capture" })).toBeInTheDocument();
    expect(screen.getByText("Esc").parentElement).toHaveTextContent("Esc to cancel");
    const list = steps();
    expect(list).toHaveLength(3);
    expect(list.filter((step) => step.getAttribute("aria-current") === "step")).toEqual([list[0]]);
    expect(list[0]).toHaveTextContent("Click a window or drag over an area");
    expect(list[0]).toHaveTextContent("Pick the part of the screen that scrolls.");
    expect(list[1]).not.toHaveTextContent("Fixed headers and sidebars are fine.");
    expect(list[1]).toHaveAttribute("data-state", "next");
    expect(list[2]).toHaveAttribute("data-state", "next");
    expect(list.map((step) => within(step).queryByText("optional") !== null)).toEqual([false, true, false]);
  });

  it("ticks the first step once an area is held, and makes trimming current", () => {
    guide({ stage: "adjust" });
    const list = steps();
    expect(list[0]).toHaveAttribute("data-state", "done");
    expect(within(list[0]).getByRole("img", { name: "Done" })).toBeInTheDocument();
    expect(list[1]).toHaveAttribute("aria-current", "step");
    expect(list[1]).toHaveTextContent("Trim the edges");
    expect(list[1]).toHaveTextContent("Fixed headers and sidebars are fine. They appear once, at the top.");
    expect(list[2]).toHaveAttribute("data-state", "next");
    expect(list[2]).not.toHaveAttribute("aria-current");
  });

  it("offers Grab-it and Me as cards that say when to pick each", () => {
    guide();
    const group = screen.getByRole("radiogroup", { name: "Who scrolls?" });
    const auto = within(group).getByRole("radio", { name: "Grab-it" });
    const me = within(group).getByRole("radio", { name: "Me" });
    expect(auto).toBeChecked();
    expect(me).not.toBeChecked();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(auto).toHaveAccessibleDescription("Hands-free. Best for most pages.");
    expect(me).toHaveAccessibleDescription("For pages that load more as you scroll, or apps Grab-it can't scroll.");
  });

  it("lets the user choose to scroll", async () => {
    const { onByHand } = guide();
    await userEvent.click(screen.getByRole("radio", { name: "Me" }));
    expect(onByHand).toHaveBeenCalledWith(true);
  });

  it.each([
    {
      who: "Grab-it",
      byHand: false,
      what: [
        "Starts from what's on screen now and scrolls down. Not at the top? Press Esc, scroll up, and start again.",
        "Hands off the mouse and trackpad. Moving them hands scrolling to you.",
        "Stops at the end and saves on its own.",
      ],
    },
    {
      who: "Me",
      byHand: true,
      what: [
        "Starts from what's on screen now.",
        "Scroll at a steady pace. If the bar says you went too fast, scroll back a little.",
        "Choose Finish on the bar at the top of the screen when you reach the end.",
      ],
    },
  ])("lists what happens with $who chosen", ({ who, byHand, what }) => {
    guide({ byHand });
    expect(screen.getByRole("radio", { name: who })).toBeChecked();
    expect(screen.getByRole("region", { name: "What happens" })).toBeInTheDocument();
    expect(points()).toEqual(what);
  });

  it("keeps room for either list, so the cards do not move", () => {
    const { rerender } = render(<ScrollGuide {...props({ stage: "adjust" })} />);
    const cell = screen.getByRole("status").parentElement as HTMLElement;
    const shown = () => Array.from(cell.querySelectorAll("li"), (item) => item.textContent).sort();
    const automatic = shown();
    rerender(<ScrollGuide {...props({ stage: "adjust", byHand: true })} />);
    expect(shown()).toEqual(automatic);
    expect(automatic).toHaveLength(6);
    expect(automatic).toContain("Starts from what's on screen now.");
    expect(automatic).toContain("Stops at the end and saves on its own.");
    expect(cell.querySelector(".scroll-guide-spacer")).toHaveAttribute("aria-hidden", "true");
  });

  it("links to the docs page through the overlay, which cancels first", async () => {
    const { onDocs } = guide();
    const link = screen.getByRole("link", { name: "How scrolling capture works" });
    expect(link).toHaveAttribute("href", "https://kerwincarpede.github.io/grab-it/capture/scrolling/");
    await userEvent.click(link);
    expect(onDocs).toHaveBeenCalledTimes(1);
  });

  it("starts scrolling only once an area is held", async () => {
    const given = props();
    const { rerender } = render(<ScrollGuide {...given} />);
    const start = screen.getByRole("button", { name: /Start scrolling/ });
    expect(start).toBeDisabled();
    expect(within(start).getByText("Enter")).toBeInTheDocument();
    await userEvent.click(start);
    expect(given.onStart).not.toHaveBeenCalled();

    rerender(<ScrollGuide {...given} stage="adjust" />);
    await userEvent.click(start);
    expect(given.onStart).toHaveBeenCalledTimes(1);
  });

  it("shows a banner with Open Settings when Accessibility is off, and the user scrolls", async () => {
    const calls = mockCommands({ accessibility_open_settings: () => null });
    guide({ accessibility: false });
    const auto = screen.getByRole("radio", { name: "Grab-it" });
    expect(auto).toBeDisabled();
    expect(auto).toHaveAccessibleDescription("Needs Accessibility permission.");
    expect(screen.getByRole("radio", { name: "Me" })).toBeChecked();
    const banner = screen.getByRole("alert");
    expect(banner).toHaveTextContent(
      "Grab-it needs Accessibility permission to scroll for you. Until you allow it, you scroll.",
    );
    expect(banner.parentElement?.lastElementChild).toBe(banner);
    await userEvent.click(within(banner).getByRole("button", { name: "Open Settings" }));
    expect(calls.map(({ cmd }) => cmd)).toContain("accessibility_open_settings");
  });
});

describe("useAccessibility", () => {
  fakeTimersInEachTest();

  it("asks without prompting, only in Scroll", async () => {
    const calls = mockCommands({ accessibility_status: () => false });
    const { result, rerender } = renderHook(({ on }) => useAccessibility(on), { initialProps: { on: false } });
    await pass(RECHECK_MS);
    expect(result.current).toBeNull();
    expect(calls).toHaveLength(0);
    rerender({ on: true });
    await pass(0);
    expect(result.current).toBe(false);
    expect(calls.map(({ cmd }) => cmd)).toEqual(["accessibility_status"]);
  });

  it("asks again every second and on focus until it is allowed", async () => {
    let allowed = false;
    const calls = mockCommands({ accessibility_status: () => allowed });
    const { result } = renderHook(() => useAccessibility(true));
    await pass(0);
    await pass(RECHECK_MS);
    expect(calls).toHaveLength(2);
    expect(result.current).toBe(false);

    allowed = true;
    act(() => window.dispatchEvent(new Event("focus")));
    await pass(0);
    expect(result.current).toBe(true);
    expect(calls).toHaveLength(3);
    await pass(5 * RECHECK_MS);
    expect(calls).toHaveLength(3);
  });

  it("scrolls for the user when the check itself fails", async () => {
    mockCommands({
      accessibility_status: () => {
        throw new Error("no such command");
      },
    });
    const { result } = renderHook(() => useAccessibility(true));
    await pass(0);
    expect(result.current).toBe(true);
  });
});
