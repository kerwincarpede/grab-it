import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { describe, expect, it } from "vitest";
import { mockCommands, type CommandCall } from "../test/mockCommands";
import ScrollBar from "./ScrollBar";
import { SCROLL_BAR_STATE_EVENT, type ScrollBarState } from "./api";

const STATE: ScrollBarState = {
  sessionId: 7,
  width: 1200,
  height: 4800,
  length: 4800,
  progress: 0.16,
  capped: false,
  autoScrolling: true,
  message: null,
  saving: false,
  enterFinishes: true,
  preview: "data:image/png;base64,AAAA",
};

function backend(state: ScrollBarState | null = STATE, fail = false) {
  return mockCommands(
    {
      scroll_bar_state: () => state,
      scroll_done: () => {
        if (fail) throw new Error("not running");
      },
      scroll_cancel: () => undefined,
    },
    { shouldMockEvents: true },
  );
}

const sent = (calls: CommandCall[], cmd: string) => calls.filter((call) => call.cmd === cmd).map((call) => call.payload);

describe("ScrollBar", () => {
  it("shows the length, progress, preview and what is happening", async () => {
    backend();
    render(<ScrollBar />);
    expect(await screen.findByText("4,800 px")).toBeInTheDocument();
    expect(screen.getByText("Scrolling")).toBeInTheDocument();
    expect(screen.getByTestId("scrollbar").querySelector(".bar-dot")).toHaveAttribute("data-tone", "capture");
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "16");
    expect(screen.getByRole("img")).toHaveAttribute("src", STATE.preview);
    expect(screen.getByRole("status")).toHaveTextContent("Hands off the mouse. It stops and saves at the end.");
    const head = screen.getByText("4,800 px").parentElement as HTMLElement;
    expect(head).toContainElement(screen.getByText("Grab-it is scrolling"));
    expect(head).toContainElement(screen.getByRole("button", { name: /Finish/ }));
  });

  it("promises Enter only while Grab-it holds the key", async () => {
    backend({ ...STATE, enterFinishes: false });
    render(<ScrollBar />);
    await screen.findByText("4,800 px");
    const finish = screen.getByRole("button", { name: "Finish" });
    expect(finish).toHaveTextContent(/^Finish$/);
    expect(finish).not.toHaveAttribute("aria-keyshortcuts");
    await act(() => emit(SCROLL_BAR_STATE_EVENT, STATE));
    expect(finish).toHaveTextContent("Finish↵");
    expect(finish).toHaveAttribute("aria-keyshortcuts", "Enter");
  });

  it("says what to do by hand when the capture sends no message", async () => {
    backend({ ...STATE, autoScrolling: false });
    render(<ScrollBar />);
    await screen.findByText("You're scrolling");
    expect(screen.getByRole("status")).toHaveTextContent("Scroll at a steady pace. Choose Finish at the end.");
  });

  it("follows the states the capture sends, such as the user taking over", async () => {
    backend();
    render(<ScrollBar />);
    await screen.findByText("Grab-it is scrolling");
    await act(() =>
      emit(SCROLL_BAR_STATE_EVENT, {
        ...STATE,
        height: 6000,
        length: 6000,
        autoScrolling: false,
        message: "Too fast to join. Scroll back a little.",
      }),
    );
    expect(await screen.findByText("6,000 px")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Too fast to join. Scroll back a little.");
    expect(screen.getByText("You're scrolling")).toBeInTheDocument();
    expect(screen.queryByText("Grab-it is scrolling")).not.toBeInTheDocument();
  });

  it("shows the length along the scroll axis, so a sideways scroll grows too", async () => {
    backend({ ...STATE, width: 9600, height: 900, length: 9600 });
    render(<ScrollBar />);
    expect(await screen.findByText("9,600 px")).toBeInTheDocument();
    expect(screen.queryByText("900 px")).not.toBeInTheDocument();
  });

  it("marks the length limit, and says no more who is scrolling", async () => {
    backend({ ...STATE, progress: 1, capped: true, message: "Reached the 30,000 px limit. Choose Finish to save it." });
    render(<ScrollBar />);
    await screen.findByText("Reached the 30,000 px limit. Choose Finish to save it.");
    expect(screen.getByRole("progressbar")).toHaveAttribute("data-capped", "true");
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100");
    expect(screen.queryByText("Grab-it is scrolling")).not.toBeInTheDocument();
    expect(screen.queryByText("You're scrolling")).not.toBeInTheDocument();
  });

  it("saves once with Finish and says it is saving", async () => {
    const calls = backend();
    render(<ScrollBar />);
    const done = await screen.findByRole("button", { name: /Finish/ });
    expect(done).toHaveClass("bar-main");
    expect(done).toHaveAttribute("aria-keyshortcuts", "Enter");
    await waitFor(() => expect(done).toBeEnabled());
    await userEvent.click(done);
    expect(screen.getByRole("button", { name: "Saving…" })).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent("Saving…");
    expect(screen.getByText("Saving")).toBeInTheDocument();
    expect(screen.getByTestId("scrollbar").querySelector(".bar-dot")).toHaveAttribute("data-paused", "true");
    expect(sent(calls, "scroll_done")).toEqual([{ sessionId: 7 }]);
  });

  it.each([
    ["Cancel", (cancel: HTMLElement) => fireEvent.click(cancel)],
    ["Esc", () => fireEvent.keyDown(window, { key: "Escape" })],
  ])("cancels the session it shows with %s, once", async (_with, press) => {
    const calls = backend();
    render(<ScrollBar />);
    const cancel = await screen.findByRole("button", { name: "Cancel" });
    expect(cancel).toHaveAttribute("aria-keyshortcuts", "Escape");
    expect(cancel).toHaveAttribute("title", "Cancel (Esc)");
    await waitFor(() => expect(cancel).toBeEnabled());
    press(cancel);
    press(cancel);
    await waitFor(() => expect(sent(calls, "scroll_cancel")).toEqual([{ sessionId: 7 }]));
  });

  it("finishes with Enter", async () => {
    const calls = backend();
    render(<ScrollBar />);
    await waitFor(() => expect(screen.getByRole("button", { name: /Finish/ })).toBeEnabled());
    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() => expect(sent(calls, "scroll_done")).toEqual([{ sessionId: 7 }]));
  });

  it("can be pressed again when Finish failed", async () => {
    backend(STATE, true);
    render(<ScrollBar />);
    const done = await screen.findByRole("button", { name: /Finish/ });
    await waitFor(() => expect(done).toBeEnabled());
    await userEvent.click(done);
    expect(await screen.findByText("not running")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Finish/ })).toBeEnabled();
  });
});
