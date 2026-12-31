import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Tips, { TIP_DELAY_MS } from "./Tips";

const wait = () => act(() => vi.advanceTimersByTime(TIP_DELAY_MS));
const shown = () => screen.queryByRole("tooltip")?.textContent ?? null;

function show(label = "Undo (Ctrl+Z)") {
  return render(<Scene label={label} />);
}

function Scene({ label, open = false }: { label: string; open?: boolean }) {
  return (
    <main title="Outer">
      <Tips />
      <button type="button" title={label}>
        <span>icon</span>
      </button>
      <button type="button" title="Add a track" aria-expanded={open}>
        Track
      </button>
      {open && (
        <div role="menu">
          <button type="button" title="In the menu">
            Item
          </button>
        </div>
      )}
    </main>
  );
}

describe("Tips", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("shows the title after a moment in place of the browser's own, and gives it back", () => {
    show();
    const button = screen.getByText("icon").parentElement!;
    fireEvent.pointerOver(screen.getByText("icon"));
    expect(button).not.toHaveAttribute("title");
    expect(screen.getByRole("main")).not.toHaveAttribute("title");
    expect(shown()).toBeNull();
    wait();
    expect(shown()).toBe("UndoCtrl+Z");
    fireEvent.pointerOut(button, { relatedTarget: null });
    expect(shown()).toBeNull();
    expect(button).toHaveAttribute("title", "Undo (Ctrl+Z)");
    expect(screen.getByRole("main")).toHaveAttribute("title", "Outer");
  });

  it("goes away on a press and stays away until the pointer comes back", () => {
    show();
    const button = screen.getByText("icon");
    fireEvent.pointerOver(button);
    wait();
    fireEvent.pointerDown(button);
    expect(shown()).toBeNull();
    fireEvent.pointerOver(button);
    wait();
    expect(shown()).toBeNull();
    fireEvent.pointerOver(screen.getByText("Track"));
    fireEvent.pointerOver(button);
    wait();
    expect(shown()).toBe("UndoCtrl+Z");
  });

  it("keeps clear of an open menu, but still names what is in it", () => {
    const { rerender } = show();
    rerender(<Scene label="Undo" open />);
    for (const name of ["Track", "icon"]) {
      fireEvent.pointerOver(screen.getByText(name));
      wait();
      expect(shown()).toBeNull();
    }
    fireEvent.pointerOver(screen.getByText("Item"));
    wait();
    expect(shown()).toBe("In the menu");
  });

  it("follows a title that changes under the pointer", async () => {
    const { rerender } = show("Play (Space)");
    fireEvent.pointerOver(screen.getByText("icon"));
    wait();
    rerender(<Scene label="Pause (Space)" />);
    await act(async () => {});
    expect(shown()).toBe("PauseSpace");
    expect(screen.getByText("icon").parentElement).not.toHaveAttribute("title");
  });

  it("leaves out a title that only repeats the label, unless the label is cut short", () => {
    render(
      <main>
        <Tips />
        <button type="button" title="Split">
          <span>Split</span>
        </button>
      </main>,
    );
    const label = screen.getByText("Split");
    fireEvent.pointerOver(label);
    wait();
    expect(shown()).toBeNull();
    fireEvent.pointerOut(label, { relatedTarget: null });
    Object.defineProperties(label, { clientWidth: { value: 10 }, scrollWidth: { value: 40 } });
    fireEvent.pointerOver(label);
    wait();
    expect(shown()).toBe("Split");
  });

  it("shows for the keyboard, and not for touch or a drag", () => {
    show();
    const track = screen.getByText("Track");
    fireEvent.pointerOver(track, { pointerType: "touch" });
    wait();
    expect(shown()).toBeNull();
    fireEvent.pointerOver(track, { buttons: 1 });
    wait();
    expect(shown()).toBeNull();
    fireEvent.pointerOut(track, { relatedTarget: null });
    fireEvent.keyDown(document.body, { key: "Tab" });
    vi.spyOn(track, "matches").mockReturnValue(true);
    act(() => track.focus());
    wait();
    expect(shown()).toBe("Add a track");
    act(() => track.blur());
    expect(shown()).toBeNull();
  });
});
