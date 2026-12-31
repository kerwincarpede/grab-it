import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import VolumeControl from "./VolumeControl";
import type { Sound } from "./volume";

function show(sound: Sound) {
  const onPreview = vi.fn();
  const onCommit = vi.fn();
  render(<VolumeControl label="Audio 1" sound={sound} disabled={false} onPreview={onPreview} onCommit={onCommit} />);
  return { onPreview, onCommit, slider: screen.getByRole("slider", { name: "Audio 1 volume" }) };
}

describe("VolumeControl", () => {
  it("previews a drag as it moves, and saves it once when it ends", () => {
    const { onPreview, onCommit, slider } = show({});
    expect(slider).toHaveValue("100");
    fireEvent.change(slider, { target: { value: "60" } });
    fireEvent.change(slider, { target: { value: "35" } });
    expect(onPreview).toHaveBeenLastCalledWith({ volume: 35, muted: false });
    expect(screen.getByText("35%")).toBeInTheDocument();
    expect(onCommit).not.toHaveBeenCalled();
    fireEvent.pointerUp(slider);
    fireEvent.blur(slider);
    expect(onPreview).toHaveBeenLastCalledWith(null);
    expect(onCommit.mock.calls).toEqual([[{ volume: 35, muted: false }]]);
  });

  it("mutes without losing the volume, and dragging unmutes", () => {
    const { onCommit, slider } = show({ volume: 40, muted: true });
    expect(slider).toHaveValue("0");
    expect(slider).toHaveAttribute("aria-valuetext", "Muted");
    fireEvent.click(screen.getByRole("button", { name: "Unmute Audio 1" }));
    expect(onCommit).toHaveBeenLastCalledWith({ muted: false });
    fireEvent.change(slider, { target: { value: "20" } });
    fireEvent.keyUp(slider);
    expect(onCommit).toHaveBeenLastCalledWith({ volume: 20, muted: false });
  });
});
