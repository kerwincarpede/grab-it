import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import ExportButton from "./ExportButton";
import { exportChoices } from "./exportChoices";

const choices = exportChoices({ width: 1920, height: 1080 }, null);

function show(props: Partial<Parameters<typeof ExportButton>[0]> = {}) {
  const onExport = vi.fn();
  render(<ExportButton choices={choices} durationMs={12_000} exporting={false} disabled={false} title="Save" onExport={onExport} {...props} />);
  return onExport;
}

const openMenu = () => fireEvent.click(screen.getByRole("button", { name: "Export size and format" }));
const items = () => screen.getAllByRole("menuitem");

describe("ExportButton", () => {
  it("exports the full size in one click", () => {
    const onExport = show();
    fireEvent.click(screen.getByRole("button", { name: "Export" }));
    expect(onExport).toHaveBeenCalledWith(choices[0]);
  });

  it("names its arrow, or says why it is held back", () => {
    const { rerender } = render(<ExportButton choices={choices} durationMs={12_000} exporting={false} disabled={false} title="Save" onExport={vi.fn()} />);
    const arrow = screen.getByRole("button", { name: "Export size and format" });
    expect(arrow).toHaveAttribute("title", "Size and format");
    rerender(<ExportButton choices={choices} durationMs={12_000} exporting={false} disabled title="Nothing to export" onExport={vi.fn()} />);
    expect(arrow).toHaveAttribute("title", "Nothing to export");
  });

  it("offers smaller sizes and two GIFs, and closes once one is chosen", () => {
    const onExport = show();
    openMenu();
    expect(items().map((item) => item.textContent)).toEqual(["MP41920×1080", "MP41280×720", "MP4720×406", "GIF1280×720", "GIF640×360"]);
    fireEvent.click(items()[3]);
    expect(onExport).toHaveBeenCalledWith(choices[3]);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("moves with the arrow keys, Home and End, past a GIF that would be too long", () => {
    show({ durationMs: 61_000 });
    openMenu();
    const [first, second, third, gif] = items();
    expect(gif).toBeDisabled();
    expect(gif).toHaveTextContent("Up to 60 seconds");
    expect(first).toHaveFocus();
    const step = (key: string) => fireEvent.keyDown(document.activeElement!, { key });
    step("ArrowDown");
    expect(second).toHaveFocus();
    step("End");
    expect(third).toHaveFocus();
    step("ArrowDown");
    expect(first).toHaveFocus();
    step("ArrowUp");
    expect(third).toHaveFocus();
    step("Home");
    expect(first).toHaveFocus();
    step("x");
    expect(first).toHaveFocus();
  });

  it("closes with Escape, Tab, or a click elsewhere", () => {
    show();
    openMenu();
    fireEvent.keyDown(items()[0], { key: "Escape" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Export size and format" })).toHaveFocus();
    openMenu();
    fireEvent.keyDown(items()[0], { key: "Tab" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    openMenu();
    fireEvent.pointerDown(items()[0]);
    expect(screen.getByRole("menu")).toBeInTheDocument();
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("is off while an export runs", () => {
    show({ exporting: true, disabled: true });
    expect(screen.getByRole("button", { name: "Exporting…" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Export size and format" })).toBeDisabled();
  });
});
