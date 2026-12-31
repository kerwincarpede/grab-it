import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RecordingChoice } from "./api";
import RecordingPicker from "./RecordingPicker";
import { mockCommands } from "../test/mockCommands";
import { resetThumbnails } from "../library/thumbnails";

const choice = (id: number, source: string, durationMs: number | null): RecordingChoice => ({
  id,
  path: `/shots/recordings/${source}`,
  source,
  capturedAt: new Date(2026, 2, 7, 9, id).getTime(),
  durationMs,
  width: 1920,
  height: 1080,
  bytes: 1000,
  editedAt: null,
  thumbStale: false,
});

function show(answer: RecordingChoice[] | string) {
  mockCommands({
    recording_choices: () => (typeof answer === "string" ? Promise.reject(answer) : answer),
    library_thumbnail: () => new ArrayBuffer(4),
  });
  const onPick = vi.fn();
  const onBrowse = vi.fn();
  render(<RecordingPicker own="own.mp4" busy={null} onPick={onPick} onBrowse={onBrowse} />);
  return { onPick, onBrowse };
}

describe("RecordingPicker", () => {
  beforeEach(() => {
    resetThumbnails();
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:thumb");
  });

  it("lists recordings with their picture, date and length, and picks one", async () => {
    const { onPick, onBrowse } = show([choice(1, "own.mp4", 32_000), choice(2, "2026-03/other.mp4", 65_000), choice(3, "old.mp4", null)]);
    const items = await screen.findAllByRole("listitem");
    expect(items.map((item) => item.textContent)).toEqual([expect.stringMatching(/2026.*0:32 · This recording$/), expect.stringMatching(/2026.*1:05$/), expect.stringMatching(/2026/)]);
    await vi.waitFor(() => expect(items[1].querySelector("img")).toHaveAttribute("src", "blob:thumb"));
    await userEvent.click(screen.getByRole("button", { name: /, 1:05 long$/ }));
    expect(onPick).toHaveBeenCalledWith("/shots/recordings/2026-03/other.mp4");
    await userEvent.click(screen.getByRole("button", { name: "Choose a file…" }));
    expect(onBrowse).toHaveBeenCalled();
  });

  it("still offers a file when there is nothing to list, or the list cannot be read", async () => {
    show([]);
    expect(await screen.findByText("The Library has no recordings to add.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Choose a file…" })).toBeEnabled();
  });

  it("says why the list cannot be read", async () => {
    show("the Library is busy");
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not list your recordings: the Library is busy");
  });
});
