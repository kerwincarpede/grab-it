import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import QuickAccess from "./QuickAccess";
import {
  codeFormats,
  describeCodes,
  describeText,
  dismissAfter,
  firstLink,
  formatBytes,
  formatElapsed,
  formatName,
  UNDO_SECONDS,
  type QuickCode,
  type QuickItem,
} from "./api";
import { LIBRARY_CHANGED_EVENT, type ShotText } from "../library/api";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";
import { mockCommands, type CommandCall } from "../test/mockCommands";
import { renderCapture } from "../editor/renderCapture";

const DRAWN = new Uint8Array([137, 80, 78, 71, 9]);
vi.mock("../editor/renderCapture", () => ({ renderCapture: vi.fn(async () => DRAWN) }));

fakeTimersInEachTest();
let user: UserEvent;
beforeEach(() => {
  user = userEvent.setup({ delay: null });
});

const CAPTURE: QuickItem = {
  kind: "capture",
  path: "/shots/originals/Grab-it 2026-03-07 09-05-01.png",
  fileName: "Grab-it 2026-03-07 09-05-01.png",
  width: 900,
  height: 520,
  copied: true,
};

const COLOUR: QuickItem = { kind: "colour", hex: "#EF4444", rgb: "rgb(239, 68, 68)" };
const MP4 = {
  kind: "recorded",
  path: "/shots/recordings/Grab-it 2026-03-07 09-05-01.mp4",
  fileName: "Grab-it 2026-03-07 09-05-01.mp4",
  durationMs: 70_000,
  bytes: 5_242_880,
  format: "mp4",
} satisfies QuickItem;
const GIF = {
  kind: "recorded",
  path: "/shots/recordings/Grab-it 2026-03-07 09-05-01.gif",
  fileName: "Grab-it 2026-03-07 09-05-01.gif",
  durationMs: 6100,
  bytes: 720_815,
  format: "gif",
} satisfies QuickItem;

interface Backend {
  calls: CommandCall[];
  failAction?: string;
  failCopyText?: string;
  drag?: Promise<void>;
  pointerGone?: boolean;
  failDrag?: string;
  text?: ShotText;
  events?: boolean;
  edited?: boolean;
  failEdits?: string;
}

const SHOT_ID = 42;
const BLUR = { version: 1, shapes: [{ type: "blur", x: 1, y: 2, width: 30, height: 10 }] };

function mockBackend(item: QuickItem | null, options: Partial<Backend> = {}): Backend {
  const backend: Backend = { calls: [], ...options };
  backend.calls = mockCommands(
    {
      quick_info: () => item && { generation: 7, item, seconds: 8 },
      quick_hovered: () => !backend.pointerGone,
      quick_thumbnail: () => new ArrayBuffer(4),
      quick_edits: () => {
        if (backend.failEdits) throw backend.failEdits;
        return backend.edited ? { annotations: BLUR, scaleFactor: 2, pointer: null, showPointer: true, editedAt: 5_000 } : null;
      },
      quick_image: () => new ArrayBuffer(8),
      editor_copy: () => null,
      editor_pin: () => null,
      quick_drag: () => {
        if (backend.failDrag) throw backend.failDrag;
        return backend.drag?.then(() => null) ?? null;
      },
      quick_action: () => {
        if (backend.failAction) throw backend.failAction;
        return null;
      },
      library_shot_id: () => (backend.text ? SHOT_ID : null),
      library_text: () => {
        if (!backend.text) throw new Error("not in the library");
        return backend.text;
      },
      library_copy_text: () => {
        if (backend.failCopyText) throw backend.failCopyText;
        if (backend.text?.state !== "read") throw new Error("no text read");
        return backend.text.text;
      },
    },
    {
      shouldMockEvents: backend.events,
      otherwise: () => null,
    },
  );
  return backend;
}

const actionCalls = (backend: Backend) =>
  backend.calls
    .filter((call) => call.cmd === "quick_action")
    .map((call) => call.payload as { action: string; generation: number });
const actions = (backend: Backend) => actionCalls(backend).map((call) => call.action);

describe("QuickAccess", () => {
  it("shows a capture with its size, that it was copied, and its actions", async () => {
    mockBackend(CAPTURE);
    render(<QuickAccess />);

    expect(await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` })).toBeInTheDocument();
    expect(screen.getByText("900 × 520")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Copied");
    const toolbar = screen.getByRole("toolbar", { name: "Capture actions" });
    expect(toolbar).toHaveTextContent("Copy");
    expect(toolbar).toHaveTextContent("Annotate");
    expect(toolbar).toHaveTextContent("Pin");
    expect(screen.getByRole("button", { name: "Show in folder" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Delete" })).toBeInTheDocument();
  });

  it.each([
    ["Annotate", "edit"],
    ["Pin", "pin"],
    ["Show in folder", "reveal"],
    ["Delete", "delete"],
  ])("%s runs the %s action on the card it was clicked on", async (name, action) => {
    const backend = mockBackend(CAPTURE);
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name }));
    await waitFor(() => expect(actionCalls(backend)).toEqual([{ action, generation: 7 }]));
  });

  it.each([
    ["Copy", "editor_copy", []],
    ["Pin", "editor_pin", ["close"]],
  ])("%s gives an edited capture with its edits drawn in, never the original", async (name, command, after) => {
    const backend = mockBackend({ ...CAPTURE, copied: false }, { edited: true });
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name }));
    await waitFor(() => expect(backend.calls.find((call) => call.cmd === command)?.payload).toEqual(DRAWN));
    await pass(50);
    expect(vi.mocked(renderCapture)).toHaveBeenLastCalledWith(expect.any(ArrayBuffer), BLUR, expect.objectContaining({ scaleFactor: 2, showPointer: true }));
    expect(actions(backend)).toEqual(after);
    if (name === "Copy") expect(screen.getByRole("status")).toHaveTextContent("Copied");
    else expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
  });

  it.each(["Copy", "Pin"])("%s says so, and gives nothing out, when the edits cannot be read", async (name) => {
    const backend = mockBackend({ ...CAPTURE, copied: false }, { failEdits: "unsupported annotations version 9" });
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name }));
    expect(await screen.findByRole("alert")).toHaveTextContent("unsupported annotations version 9");
    expect(actions(backend)).toEqual([]);
    expect(backend.calls.map((call) => call.cmd)).not.toContain("editor_copy");
    expect(backend.calls.map((call) => call.cmd)).not.toContain("editor_pin");
  });

  it("stays while the edits are drawn, and copies nothing once a newer capture has taken its place", async () => {
    let finish: (png: Uint8Array) => void = () => undefined;
    vi.mocked(renderCapture).mockReturnValueOnce(
      new Promise<Uint8Array>((resolve) => {
        finish = resolve;
      }),
    );
    const backend = mockBackend({ ...CAPTURE, copied: false }, { edited: true, events: true });
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name: "Copy" }));
    await pass(20_000);
    expect(actions(backend)).toEqual([]);
    await act(() => emit("quick-changed", { generation: 8, item: CAPTURE, seconds: 8 }));
    await act(async () => finish(DRAWN));
    await pass(50);
    expect(backend.calls.map((call) => call.cmd)).not.toContain("editor_copy");
  });

  it("runs Pin once however fast it is clicked", async () => {
    const backend = mockBackend(CAPTURE);
    render(<QuickAccess />);
    await user.dblClick(await screen.findByRole("button", { name: "Pin" }));
    await pass(0);
    expect(actions(backend)).toEqual(["pin"]);
  });

  it("says Copied only once Copy is clicked when nothing was copied, and copies again", async () => {
    const backend = mockBackend({ ...CAPTURE, copied: false });
    render(<QuickAccess />);
    const copy = await screen.findByRole("button", { name: "Copy" });
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    await user.click(copy);
    expect(await screen.findByRole("status")).toHaveTextContent("Copied");
    await user.click(copy);
    await waitFor(() => expect(actions(backend)).toEqual(["copy", "copy"]));
  });

  it("shows why an action failed, and keeps the card for another try", async () => {
    const backend = mockBackend(CAPTURE, { failAction: "could not open the editor: busy" });
    render(<QuickAccess />);
    const preview = await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` });
    await user.click(preview);
    expect(await screen.findByRole("alert")).toHaveTextContent("could not open the editor: busy");
    await user.unhover(screen.getByTestId("quick"));
    await pass(60_000);
    expect(actions(backend)).toEqual(["edit"]);

    backend.failAction = undefined;
    await user.click(preview);
    await waitFor(() => expect(preview).not.toBeInTheDocument());
    expect(actions(backend)).toEqual(["edit", "edit"]);
  });

  it("offers Copy text once the capture's text has been read, and copies it", async () => {
    const backend = mockBackend(
      { ...CAPTURE, copied: false },
      { text: { state: "read", text: "Invoice 2026-03\nTotal due: $12" } },
    );
    render(<QuickAccess />);

    await user.click(await screen.findByRole("button", { name: "Copy text" }));

    await waitFor(() => expect(backend.calls.filter((call) => call.cmd === "library_copy_text")).toHaveLength(1));
    expect(backend.calls.find((call) => call.cmd === "library_shot_id")?.payload).toEqual({ path: CAPTURE.path });
    expect(backend.calls.find((call) => call.cmd === "library_copy_text")?.payload).toEqual({ id: SHOT_ID });
    expect(await screen.findByRole("status")).toHaveTextContent("Copied 2 lines of text");
    expect(actions(backend)).toEqual([]);
  });

  it("says why the capture's text could not be copied", async () => {
    mockBackend(CAPTURE, { text: { state: "read", text: "Hello" }, failCopyText: "the clipboard is busy" });
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name: "Copy text" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("the clipboard is busy");
  });

  it("says it is reading the text until OCR finishes", async () => {
    const backend = mockBackend(CAPTURE, { text: { state: "waiting" }, events: true });
    render(<QuickAccess />);

    expect(await screen.findByRole("button", { name: "Reading text…" })).toBeDisabled();
    await pass(0);

    backend.text = { state: "read", text: "Hello" };
    await act(async () => {
      await emit(LIBRARY_CHANGED_EVENT);
    });

    expect(await screen.findByRole("button", { name: "Copy text" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Reading text…" })).not.toBeInTheDocument();
  });

  it.each<[string, ShotText | undefined]>([
    ["is not in the library", undefined],
    ["could not be read", { state: "failed" }],
    ["has no text", { state: "read", text: "  " }],
  ])("offers no Copy text when the capture %s", async (_, text) => {
    const backend = mockBackend(CAPTURE, { text });
    render(<QuickAccess />);
    await screen.findByRole("toolbar", { name: "Capture actions" });
    await waitFor(() => expect(backend.calls.some((call) => call.cmd === "library_shot_id")).toBe(true));
    await pass(0);
    expect(screen.queryByRole("button", { name: "Copy text" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reading text…" })).not.toBeInTheDocument();
  });

  it("shows copied text with a count", async () => {
    mockBackend({ kind: "text", text: "Invoice 2026-03\nTotal due: $12" });
    render(<QuickAccess />);
    expect(await screen.findByText("Text copied")).toBeInTheDocument();
    expect(screen.getByText("2 lines, 30 characters")).toBeInTheDocument();
    expect(screen.getByText(/Invoice 2026-03/)).toBeInTheDocument();
  });

  it("says when letters were read as question marks", async () => {
    mockBackend({ kind: "text", text: "Gr??e", missesLetters: true });
    const { unmount } = render(<QuickAccess />);
    expect(await screen.findByText(/can't read letters such as é or ü/)).toBeInTheDocument();
    unmount();

    mockBackend({ kind: "text", text: "Size" });
    render(<QuickAccess />);
    expect(await screen.findByText("Text copied")).toBeInTheDocument();
    expect(screen.queryByText(/can't read letters/)).not.toBeInTheDocument();
  });

  it("says the AI is tidying the text, and stays until it is done", async () => {
    mockBackend({ kind: "text", text: "{a: l}", tidy: { state: "working", by: "Claude Code" } });
    render(<QuickAccess />);
    expect(await screen.findByText("Text copied")).toBeInTheDocument();
    expect(screen.getByTestId("quick-tidy")).toHaveTextContent("Claude Code is tidying it up…");
    expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();
  });

  it("shows tidied JSON with both copies on offer", async () => {
    const backend = mockBackend({
      kind: "text",
      text: '{\n  "a": 1\n}',
      original: "{a: l}",
      tidy: { state: "done", by: "Claude Code", format: "json", language: null, changed: true, copied: true },
    });
    render(<QuickAccess />);
    expect(await screen.findByTestId("quick-tidy")).toHaveTextContent("Tidied by Claude Code · JSON");
    expect(screen.getByText("Text copied")).toBeInTheDocument();
    expect(screen.getByText(/"a": 1/)).toHaveClass("is-code");

    await user.click(screen.getByRole("button", { name: "Copy as read" }));
    await waitFor(() => expect(actions(backend)).toEqual(["copyOriginal"]));
    expect(await screen.findByText("Copied as read")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => expect(actions(backend)).toEqual(["copyOriginal", "copy"]));
  });

  it("leaves tidied text for Copy when something else was copied meanwhile", async () => {
    mockBackend({
      kind: "text",
      text: "def f():\n    return 1",
      original: "def f():\nreturn l",
      tidy: { state: "done", by: "Codex", format: "code", language: "python", changed: true, copied: false },
    });
    render(<QuickAccess />);
    expect(await screen.findByText("Text tidied")).toBeInTheDocument();
    expect(screen.queryByText("Text copied")).not.toBeInTheDocument();
    expect(screen.getByTestId("quick-tidy")).toHaveTextContent("Tidied by Codex · Python");
    expect(screen.getByRole("button", { name: "Copy" })).toBeInTheDocument();
  });

  it("says when the AI found nothing to change or could not tidy", async () => {
    mockBackend({
      kind: "text",
      text: "Hello",
      tidy: { state: "done", by: "Claude Code", format: "plain", language: null, changed: false, copied: true },
    });
    const { unmount } = render(<QuickAccess />);
    expect(await screen.findByTestId("quick-tidy")).toHaveTextContent(/^Checked by Claude Code$/);
    expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();
    unmount();

    mockBackend({ kind: "text", text: "Hello", tidy: { state: "failed", by: "Claude Code", message: "not signed in" } });
    render(<QuickAccess />);
    const failed = await screen.findByTestId("quick-tidy");
    expect(failed).toHaveTextContent("Claude Code could not tidy it up");
    expect(failed).toHaveAttribute("title", "not signed in");
    expect(screen.getByText("Text copied")).toBeInTheDocument();
  });

  it("shows a failure as an alert", async () => {
    mockBackend({ kind: "error", message: "could not capture the screen" });
    render(<QuickAccess />);
    expect(await screen.findByRole("alert")).toHaveTextContent("could not capture the screen");
  });

  it("shows a notice with its title and message", async () => {
    mockBackend({ kind: "notice", title: "Nothing found", message: "There is no text in that area." });
    render(<QuickAccess />);
    expect(await screen.findByRole("status")).toHaveTextContent("Nothing foundThere is no text in that area.");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows a picked colour, and dismisses itself after its time is up", async () => {
    const backend = mockBackend(COLOUR);
    render(<QuickAccess />);
    expect(await screen.findByText("#EF4444")).toBeInTheDocument();
    expect(screen.getByText("rgb(239, 68, 68)")).toBeInTheDocument();
    await pass(7900);
    expect(actions(backend)).toEqual([]);
    await pass(100);
    expect(actions(backend)).toEqual(["close"]);
  });

  it("stays while the pointer rests on it", async () => {
    const backend = mockBackend(COLOUR);
    render(<QuickAccess />);
    await screen.findByText("#EF4444");
    await user.hover(screen.getByTestId("quick"));
    expect(screen.getByTestId("quick")).toHaveAttribute("data-hovered");
    await pass(20_000);
    expect(actions(backend)).toEqual([]);
    await user.unhover(screen.getByTestId("quick"));
    await pass(8000);
    expect(actions(backend)).toEqual(["close"]);
  });

  it("leaves on time when the pointer left without saying so", async () => {
    const backend = mockBackend(COLOUR);
    render(<QuickAccess />);
    await screen.findByText("#EF4444");
    fireEvent.mouseEnter(screen.getByTestId("quick"));
    await pass(20_000);
    expect(actions(backend)).toEqual([]);
    backend.pointerGone = true;
    await pass(1000);
    await pass(8000);
    expect(actions(backend)).toEqual(["close"]);
  });

  it("ignores the second click of a double click on Undo, which lands on the card brought back", async () => {
    const backend = mockBackend({ kind: "deleted", fileName: CAPTURE.fileName }, { events: true });
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name: "Undo" }));
    await act(() => emit("quick-changed", { generation: 8, item: CAPTURE, seconds: 8 }));
    await act(() => emit("quick-changed", { generation: 8, item: CAPTURE, seconds: 8 }));
    await user.click(await screen.findByRole("button", { name: "Pin" }));
    expect(actions(backend)).toEqual(["undo"]);
    await pass(600);
    await user.click(screen.getByRole("button", { name: "Pin" }));
    expect(actions(backend)).toEqual(["undo", "pin"]);
  });

  it("clears itself once dismissed, ready to be reused", async () => {
    const backend = mockBackend(COLOUR);
    render(<QuickAccess />);
    await screen.findByText("#EF4444");

    await user.click(screen.getByRole("button", { name: "Dismiss" }));

    await waitFor(() => expect(screen.queryByText("#EF4444")).not.toBeInTheDocument());
    expect(actions(backend)).toEqual(["close"]);
  });

  it("shows a saved video with its length, size and a frame, and offers to edit it", async () => {
    const backend = mockBackend(MP4);
    render(<QuickAccess />);
    expect(await screen.findByText("Video saved")).toBeInTheDocument();
    expect(screen.getByText("1:10 · 5.0 MB")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit" })).toBeInTheDocument();
    expect(backend.calls.some((call) => call.cmd === "quick_thumbnail")).toBe(true);
  });

  it("names a recording's buttons without a tooltip over its filename", async () => {
    mockBackend(MP4);
    render(<QuickAccess />);
    const toolbar = await screen.findByRole("toolbar", { name: "Recording actions" });
    for (const name of ["Copy", "Edit", "Show in folder", "Delete"]) {
      expect(within(toolbar).getByRole("button", { name })).not.toHaveAttribute("title");
    }
  });

  it("copies a recording's file, says so, and stays", async () => {
    const backend = mockBackend(MP4);
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name: "Copy" }));
    expect(await screen.findByText("Copied")).toHaveClass("quick-badge");
    expect(screen.queryByText("Video saved")).not.toBeInTheDocument();
    expect(actions(backend)).toEqual(["copy"]);
    expect(screen.getByRole("button", { name: "Edit" })).toBeInTheDocument();
  });

  it("says when a saved capture is not in the Library", async () => {
    const note = "Not added to the Library: the disk is full. Grab-it tries again when it next starts.";
    mockBackend({ ...CAPTURE, note } as QuickItem);
    render(<QuickAccess />);
    expect(await screen.findByText(note)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy" })).toBeInTheDocument();
  });

  it("shows a saved GIF, without Edit, and says why an MP4 recording became one", async () => {
    const fallback = "Saved as a GIF: ffmpeg, which MP4 needs, is still downloading.";
    mockBackend({ ...GIF, fallback });
    render(<QuickAccess />);
    expect(await screen.findByText("GIF saved")).toBeInTheDocument();
    expect(screen.getByText("0:06 · 704 KB")).toBeInTheDocument();
    expect(screen.getByText(fallback)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Edit" })).not.toBeInTheDocument();
  });

  it.each([
    { name: `Play ${MP4.fileName}`, action: "open" },
    { name: "Edit", action: "edit" },
    { name: "Show in folder", action: "reveal" },
    { name: "Delete", action: "delete" },
  ])("$name runs the $action action on a recording", async ({ name, action }) => {
    const backend = mockBackend(MP4);
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name }));
    await waitFor(() => expect(actions(backend)).toEqual([action]));
  });

  it("offers to undo a deletion for a few seconds, then lets it go", async () => {
    const backend = mockBackend({ kind: "deleted", fileName: MP4.fileName });
    render(<QuickAccess />);
    expect(await screen.findByText("Deleted")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(MP4.fileName);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(actions(backend)).toEqual(["undo"]);
  });

  it("lets a deletion go when nothing is pressed, and says why Undo failed", async () => {
    const backend = mockBackend({ kind: "deleted", fileName: MP4.fileName }, { failAction: "too late" });
    render(<QuickAccess />);
    await screen.findByText("Deleted");
    await pass(UNDO_SECONDS * 1000);
    expect(actions(backend)).toEqual(["close"]);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("too late");
  });

  it("waits for as long as work is under way", async () => {
    const backend = mockBackend({ kind: "working", message: "Reading text…" });
    render(<QuickAccess />);
    await screen.findByText("Reading text…");
    await pass(60_000);
    expect(actions(backend)).toEqual([]);
  });
});

const LINK: QuickCode = { format: "QR code", value: "https://example.com/menu", isLink: true };
const BARCODE: QuickCode = { format: "Code 128", value: "GRAB-IT 0043", isLink: false };

describe("QuickAccess code card", () => {
  it("shows a code's value as copied, with only Copy when there is no text or link", async () => {
    mockBackend({ kind: "code", codes: [BARCODE], text: "" });
    render(<QuickAccess />);
    expect(await screen.findByText("Code 128 copied")).toBeInTheDocument();
    expect(screen.getByTestId("quick-codes")).toHaveTextContent("GRAB-IT 0043");
    const toolbar = screen.getByRole("toolbar", { name: "Code actions" });
    expect(Array.from(toolbar.querySelectorAll("button")).map((button) => button.textContent)).toEqual(["Copy"]);
    expect(screen.queryByRole("button", { name: "Copy text" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open link" })).not.toBeInTheDocument();
  });

  it("shows several codes one per line, with their formats", async () => {
    mockBackend({ kind: "code", codes: [LINK, BARCODE, { ...LINK, value: "second QR", isLink: false }], text: "" });
    render(<QuickAccess />);
    expect(await screen.findByText("3 codes copied")).toBeInTheDocument();
    expect(screen.getByText("QR code · Code 128")).toBeInTheDocument();
    expect(screen.getByTestId("quick-codes").textContent).toBe("https://example.com/menu\nGRAB-IT 0043\nsecond QR");
  });

  it("copies the values and the text on request, and keeps the card", async () => {
    const backend = mockBackend({ kind: "code", codes: [LINK], text: "Scan for the menu" });
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name: "Copy text" }));
    await waitFor(() => expect(actions(backend)).toEqual(["copyText"]));
    expect(await screen.findByText("Text copied")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => expect(actions(backend)).toEqual(["copyText", "copy"]));
    expect(await screen.findByText("Copied")).toBeInTheDocument();
  });

  it("opens the link only when Open link is clicked, once", async () => {
    const backend = mockBackend({ kind: "code", codes: [LINK], text: " \n" });
    render(<QuickAccess />);
    const open = await screen.findByRole("button", { name: "Open link" });
    expect(open).toHaveAttribute("title", "Open https://example.com/menu in your browser");
    expect(screen.queryByRole("button", { name: "Copy text" })).not.toBeInTheDocument();
    expect(actions(backend)).toEqual([]);
    await user.dblClick(open);
    await waitFor(() => expect(actionCalls(backend)).toEqual([{ action: "openLink", generation: 7 }]));
  });

  it.each<[string, QuickItem]>([
    ["code", { kind: "code", codes: [BARCODE], text: "" }],
    ["text", { kind: "text", text: "{}", original: "{l", tidy: { state: "done", by: "Codex", format: "json", language: null, changed: true, copied: true } }],
  ])("says why the %s could not be copied", async (_, item) => {
    mockBackend(item, { failAction: "the clipboard is busy" });
    render(<QuickAccess />);
    await user.click(await screen.findByRole("button", { name: "Copy" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("the clipboard is busy");
  });
});

describe("quick helpers", () => {
  it("stays for the chosen time, longer for errors, and without limit for work", () => {
    expect(dismissAfter(CAPTURE)).toBe(8000);
    expect(dismissAfter(CAPTURE, 3)).toBe(3000);
    expect(dismissAfter({ kind: "text", text: "x" }, 20)).toBe(20000);
    expect(dismissAfter({ kind: "working", message: "…" })).toBeNull();
    expect(dismissAfter({ kind: "text", text: "x", tidy: { state: "working", by: "Codex" } }, 20)).toBeNull();
    expect(
      dismissAfter({ kind: "text", text: "x", tidy: { state: "failed", by: "Codex", message: "x" } }, 20),
    ).toBe(20000);
    expect(dismissAfter({ kind: "error", message: "x" }, 3)).toBe(10000);
    expect(dismissAfter(GIF, 3)).toBe(12000);
    expect(dismissAfter(CAPTURE, 0)).toBeNull();
    expect(dismissAfter({ kind: "deleted", fileName: "x.png" }, 0)).toBe(UNDO_SECONDS * 1000);
  });

  it("formats a clock and a file size", () => {
    expect(formatElapsed(0)).toBe("0:00");
    expect(formatElapsed(59_999)).toBe("0:59");
    expect(formatElapsed(61_000)).toBe("1:01");
    expect(formatElapsed(-5)).toBe("0:00");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2 KB");
    expect(formatBytes(2_816_389)).toBe("2.7 MB");
  });

  it("names what tidied text was laid out as", () => {
    expect(formatName("json", null)).toBe("JSON");
    expect(formatName("table", null)).toBe("Table");
    expect(formatName("code", "python")).toBe("Python");
    expect(formatName("code", "typescript")).toBe("TypeScript");
    expect(formatName("code", null)).toBe("Code");
    expect(formatName("plain", null)).toBeNull();
  });

  it("describes the codes found and picks the link to open", () => {
    expect(describeCodes([LINK])).toBe("QR code copied");
    expect(describeCodes([LINK, BARCODE])).toBe("2 codes copied");
    expect(codeFormats([LINK, BARCODE, LINK])).toBe("QR code · Code 128");
    expect(firstLink([BARCODE, LINK])).toBe("https://example.com/menu");
    expect(firstLink([BARCODE])).toBeNull();
    expect(dismissAfter({ kind: "code", codes: [LINK], text: "" }, 5)).toBe(5000);
  });

  it("counts lines and characters", () => {
    expect(describeText("one")).toBe("1 line, 3 characters");
    expect(describeText("a\n\nb")).toBe("2 lines, 4 characters");
    expect(describeText("x")).toBe("1 line, 1 character");
  });
});

function pointer(target: Element | Window, type: string, x: number, y: number, button = 0) {
  const event = new MouseEvent(type, { bubbles: true, clientX: x, clientY: y, button });
  Object.defineProperty(event, "pointerId", { value: 1 });
  fireEvent(target, event);
}

const dragCalls = (backend: Backend) => backend.calls.filter((call) => call.cmd === "quick_drag");

describe("Quick Access native dragging", () => {
  it("keeps a short press a click that opens the editor", async () => {
    const backend = mockBackend(CAPTURE);
    render(<QuickAccess />);
    const source = await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` });
    pointer(source, "pointerdown", 10, 10);
    pointer(window, "pointermove", 12, 12);
    pointer(window, "pointerup", 12, 12);
    fireEvent.click(source, { detail: 1 });
    await waitFor(() => expect(actions(backend)).toEqual(["edit"]));
    expect(dragCalls(backend)).toEqual([]);
  });

  it("starts one drag at the threshold and suppresses the following click", async () => {
    const backend = mockBackend(CAPTURE);
    render(<QuickAccess />);
    const source = await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` });
    pointer(source, "pointerdown", 10, 10);
    pointer(window, "pointermove", 15, 10);
    pointer(window, "pointermove", 30, 10);
    pointer(window, "pointerup", 30, 10);
    fireEvent.click(source, { detail: 1 });
    await pass(0);
    expect(dragCalls(backend).map((call) => call.payload)).toEqual([{ generation: 7 }]);
    expect(actions(backend)).toEqual([]);
    pointer(source, "pointerdown", 10, 10);
    pointer(window, "pointerup", 10, 10);
    fireEvent.click(source, { detail: 1 });
    await waitFor(() => expect(actions(backend)).toEqual(["edit"]));
  });

  it("waits for native completion even after pointerup and restarts the dismiss lifetime", async () => {
    let complete!: () => void;
    const backend = mockBackend(CAPTURE, { drag: new Promise<void>((resolve) => { complete = resolve; }) });
    render(<QuickAccess />);
    const source = await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` });
    pointer(source, "pointerdown", 0, 0);
    pointer(window, "pointermove", 20, 0);
    pointer(window, "pointerup", 20, 0);
    await pass(30_000);
    expect(actions(backend)).toEqual([]);
    expect(source).toBeInTheDocument();
    await act(async () => { complete(); });
    expect(source).toBeInTheDocument();
    await pass(7999);
    expect(actions(backend)).toEqual([]);
    await pass(1);
    expect(actions(backend)).toEqual(["close"]);
  });

  it("drags a recording from its details or its picture, but not from its buttons", async () => {
    const backend = mockBackend(MP4);
    render(<QuickAccess />);
    const details = (await screen.findByText(MP4.fileName)).closest(".quick-body")!;
    pointer(details, "pointerdown", 0, 0);
    pointer(window, "pointermove", 10, 0);
    await waitFor(() => expect(dragCalls(backend)).toHaveLength(1));
    pointer(window, "pointerup", 10, 0);
    const picture = screen.getByRole("button", { name: `Play ${MP4.fileName}` });
    await pass(0);
    pointer(picture, "pointerdown", 0, 0);
    pointer(window, "pointermove", 10, 0);
    pointer(window, "pointerup", 10, 0);
    fireEvent.click(picture, { detail: 1 });
    await waitFor(() => expect(dragCalls(backend)).toHaveLength(2));
    expect(actions(backend)).toEqual([]);
    await pass(0);
    const folder = screen.getByRole("button", { name: "Show in folder" });
    pointer(folder, "pointerdown", 0, 0);
    pointer(window, "pointermove", 20, 0);
    pointer(window, "pointerup", 20, 0);
    await user.click(folder);
    expect(dragCalls(backend)).toHaveLength(2);
    expect(actions(backend)).toEqual(["reveal"]);
  });

  it("shows a start error, preserves the card and allows another attempt", async () => {
    const backend = mockBackend(CAPTURE, { failDrag: "file missing" });
    render(<QuickAccess />);
    const source = await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` });
    pointer(source, "pointerdown", 0, 0);
    pointer(window, "pointermove", 10, 0);
    expect(await screen.findByRole("alert")).toHaveTextContent("file missing");
    expect(source).toBeInTheDocument();
    backend.failDrag = undefined;
    pointer(source, "pointerdown", 0, 0);
    pointer(window, "pointermove", 10, 0);
    await waitFor(() => expect(dragCalls(backend)).toHaveLength(2));
    expect(actions(backend)).toEqual([]);
  });

  it("abandons a pending gesture when a newer card arrives", async () => {
    const backend = mockBackend(CAPTURE, { events: true });
    render(<QuickAccess />);
    const source = await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` });
    await waitFor(() => expect(backend.calls.filter((call) => call.cmd === "quick_info")).toHaveLength(2));
    pointer(source, "pointerdown", 0, 0);
    await act(async () => {
      await emit("quick-changed", { generation: 8, item: { ...CAPTURE, fileName: "new.png" } });
    });
    pointer(window, "pointermove", 20, 0);
    expect(dragCalls(backend)).toEqual([]);
    expect(screen.getByRole("button", { name: "Annotate new.png" })).toBeInTheDocument();
  });

  it("ignores right presses and cancelled gestures", async () => {
    const backend = mockBackend(CAPTURE);
    render(<QuickAccess />);
    const source = await screen.findByRole("button", { name: `Annotate ${CAPTURE.fileName}` });
    pointer(source, "pointerdown", 0, 0, 2);
    pointer(window, "pointermove", 20, 0, 2);
    pointer(source, "pointerdown", 0, 0);
    pointer(window, "pointercancel", 0, 0);
    pointer(window, "pointermove", 20, 0);
    expect(dragCalls(backend)).toEqual([]);
  });
});
