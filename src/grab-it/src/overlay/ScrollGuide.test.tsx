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
    open: false,
    onOpen: vi.fn(),
    spot: "bottom",
    folded: false,
    onInUse: vi.fn(),
    at: { left: 100, bottom: 24 },
    onDocs: vi.fn(),
    ...overrides,
  };
}

function guide(overrides: Partial<Props> = {}): Props {
  const given = props(overrides);
  render(<ScrollGuide {...given} />);
  return given;
}

const step = () => screen.getByRole("status").textContent;
const points = () => screen.getAllByRole("listitem").map((item) => item.textContent);

describe("ScrollGuide", () => {
  it("says what to do now, where it was placed, and that Esc cancels", () => {
    const { rerender } = render(<ScrollGuide {...props()} />);
    expect(screen.getByRole("complementary", { name: "Scrolling capture" })).toHaveStyle({ left: "100px", bottom: "24px" });
    expect(step()).toBe("Click a window or drag over the part that scrolls");
    expect(screen.getByText("Esc").parentElement).toHaveTextContent("Esc Cancel");
    rerender(<ScrollGuide {...props({ stage: "adjust" })} />);
    expect(step()).toBe("Trim the edges if you like, then press Enter");
  });

  it("folds to its title, and says when the pointer or the focus is on it", async () => {
    const { onInUse } = guide({ spot: "inside", folded: true });
    const panel = screen.getByRole("complementary", { name: "Scrolling capture" });
    expect(panel).toHaveAttribute("data-folded", "true");
    await userEvent.hover(panel);
    expect(onInUse).toHaveBeenLastCalledWith(true);
    await userEvent.unhover(panel);
    expect(onInUse).toHaveBeenLastCalledWith(false);
    act(() => screen.getByRole("radio", { name: "Me" }).focus());
    expect(onInUse).toHaveBeenLastCalledWith(true);
  });

  it("offers Grab-it and Me, and says when to pick the one chosen", async () => {
    const { rerender } = render(<ScrollGuide {...props()} />);
    const group = screen.getByRole("radiogroup", { name: "Who scrolls?" });
    const auto = within(group).getByRole("radio", { name: "Grab-it" });
    const me = within(group).getByRole("radio", { name: "Me" });
    expect(auto).toBeChecked();
    expect(me).not.toBeChecked();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(auto).toHaveAccessibleDescription("Hands-free. Best for most pages.");
    rerender(<ScrollGuide {...props({ byHand: true })} />);
    expect(me).toHaveAccessibleDescription("For pages that load as you scroll, or apps Grab-it can't scroll.");
  });

  it("lets the user choose who scrolls", async () => {
    const { onByHand } = guide();
    await userEvent.click(screen.getByRole("radio", { name: "Me" }));
    await userEvent.click(screen.getByRole("radio", { name: "Grab-it" }));
    expect(vi.mocked(onByHand).mock.calls).toEqual([[true], [false]]);
  });

  it("keeps the details behind How it works", async () => {
    const given = props();
    const { rerender } = render(<ScrollGuide {...given} />);
    const more = screen.getByRole("button", { name: "How it works" });
    expect(more).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("listitem")).not.toBeInTheDocument();
    await userEvent.click(more);
    expect(given.onOpen).toHaveBeenCalledWith(true);
    rerender(<ScrollGuide {...given} open />);
    expect(more).toHaveAttribute("aria-expanded", "true");
    await userEvent.click(more);
    expect(given.onOpen).toHaveBeenLastCalledWith(false);
  });

  it.each([
    {
      who: "Grab-it",
      byHand: false,
      what: [
        "Starts from what's on screen now and scrolls down. Not at the top? Press Esc, scroll up, and start again.",
        "Hands off the mouse and trackpad. Moving them hands scrolling to you.",
        "Stops at the end and saves on its own.",
        "Fixed headers and sidebars are fine. They appear once, at the top.",
      ],
    },
    {
      who: "Me",
      byHand: true,
      what: [
        "Starts from what's on screen now.",
        "Scroll at a steady pace. If the bar says you went too fast, scroll back a little.",
        "Choose Finish on the bar at the top of the screen when you reach the end.",
        "Fixed headers and sidebars are fine. They appear once, at the top.",
      ],
    },
  ])("lists what happens with $who chosen", ({ who, byHand, what }) => {
    guide({ byHand, open: true });
    expect(screen.getByRole("radio", { name: who })).toBeChecked();
    expect(points()).toEqual(what);
  });

  it("links to the docs page through the overlay, which cancels first", async () => {
    const { onDocs } = guide({ open: true });
    const link = screen.getByRole("link", { name: "Read the guide" });
    expect(link).toHaveAttribute("href", "https://kerwincarpede.github.io/grab-it/capture/scrolling/");
    await userEvent.click(link);
    expect(onDocs).toHaveBeenCalledTimes(1);
  });

  it("offers Open Settings when Accessibility is off, and the user scrolls", async () => {
    const calls = mockCommands({ accessibility_open_settings: () => null });
    guide({ accessibility: false });
    expect(screen.getByRole("radio", { name: "Grab-it" })).toBeDisabled();
    expect(screen.getByRole("radio", { name: "Me" })).toBeChecked();
    const banner = screen.getByRole("alert");
    expect(banner).toHaveTextContent("Grab-it needs Accessibility permission to scroll for you.");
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
