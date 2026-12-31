import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { mockCommands } from "../test/mockCommands";
import { describe, expect, it, vi } from "vitest";
import StepsBar from "./StepsBar";
import { STEPS_TAKEN_EVENT } from "./api";

function backend(fail = false) {
  return mockCommands(
    {
      steps_bar_stop: () => {
        if (fail) throw new Error("no step capture");
      },
    },
    { otherwise: () => null },
  );
}

describe("StepsBar", () => {
  it("says a step capture is on, and stops it once", async () => {
    const calls = backend();
    render(<StepsBar />);
    const stop = screen.getByRole("button", { name: "Stop" });
    expect(screen.getByText("Step capture")).toBeInTheDocument();
    await userEvent.click(stop);
    expect(stop).toBeDisabled();
    await userEvent.click(stop);
    expect(calls.filter((call) => call.cmd === "steps_bar_stop")).toHaveLength(1);
  });

  it("counts the steps as they are taken", async () => {
    mockCommands({ steps_bar_taken: () => 1 }, { shouldMockEvents: true, otherwise: () => null });
    render(<StepsBar />);
    expect(screen.getByRole("status")).toHaveTextContent("0 steps");
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("1 step"));
    await act(() => emit(STEPS_TAKEN_EVENT, 3));
    expect(screen.getByRole("status")).toHaveTextContent("3 steps");
    await act(() => emit(STEPS_TAKEN_EVENT, 2));
    expect(screen.getByRole("status")).toHaveTextContent("3 steps");
  });

  it("can be pressed again when stopping failed", async () => {
    backend(true);
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(<StepsBar />);
    const stop = screen.getByRole("button", { name: "Stop" });
    await userEvent.click(stop);
    await waitFor(() => expect(stop).toBeEnabled());
    expect(logged).toHaveBeenCalledWith("Grab-it: no step capture");
  });

});
