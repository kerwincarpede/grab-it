/// <reference types="node" />

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit } from "@tauri-apps/api/event";
import { mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import GuideWindow from "./GuideWindow";
import type { CaptureParts } from "../editor/renderCapture";
import type { Annotations } from "../editor/model";
import type { GuideInfo_Serialize, GuideStep, GuideStepInfo_Serialize, Value } from "../app/bindings";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";
import { mockCommands, type CommandCall, type CommandHandlers } from "../test/mockCommands";

fakeTimersInEachTest();

vi.mock("@tauri-apps/api/path", async () => {
  const { posix } = await import("node:path");
  return { join: posix.join, dirname: posix.dirname };
});

interface Drawn {
  annotations: Annotations;
  parts: CaptureParts;
}

const drawing = vi.hoisted(() => ({ drawn: [] as unknown[], hold: null as Promise<void> | null }));
vi.mock("../editor/renderCapture", () => ({
  renderCapture: async (png: ArrayBuffer, annotations: Annotations, parts: CaptureParts) => {
    drawing.drawn.push({ annotations, parts });
    await drawing.hold;
    if (png.byteLength === 0) throw new Error("could not load the capture");
    const badge = annotations.shapes.find((shape) => shape.type === "step");
    return new Uint8Array([badge?.type === "step" && badge.number ? badge.number : 0]);
  },
}));
const drawn = () => drawing.drawn as Drawn[];

const badge = (number: number) => ({ version: 1, shapes: [{ id: "guide-step", type: "step", color: "#e5484d", x: 5, y: 5, radius: 20, number }], crop: null });
const saved = (annotations: Value = null, more: Partial<NonNullable<GuideStepInfo_Serialize["saved"]>> = {}) => ({
  annotations,
  scaleFactor: null,
  pointer: null,
  showPointer: false,
  editedAt: null,
  ...more,
});

const info: GuideInfo_Serialize = {
  path: "/pictures/Grab-it/guides/Grab-it Guide 2026-01-02 03-04-05.guide.json",
  title: "Grab-it Guide 2026-01-02 03-04-05",
  steps: [
    { capture: "originals/a.png", description: "Open the File menu", saved: saved(badge(1)), error: null, exists: true },
    { capture: "originals/b.png", description: "Click Save", saved: saved(badge(2)), error: null, exists: true },
    { capture: "originals/c.png", description: "Click Close", saved: saved(), error: null, exists: false },
  ],
};

function mockGuide(handlers: CommandHandlers = {}, exportTo: string | null = "/desktop/guide.md") {
  const saves: GuideStep[][] = [];
  mockWindows("guide");
  const calls = mockCommands(
    {
      guide_info: () => info,
      guide_image: () => new ArrayBuffer(4),
      guide_save: ({ steps }) => {
        saves.push(steps);
        return null;
      },
      ...handlers,
    },
    {
      shouldMockEvents: true,
      otherwise: (cmd) => {
        if (cmd === "get_settings") return { saveFolder: "/pictures", lastExportFolder: "/exports" };
        if (cmd === "choose_export_file") return exportTo;
        return null;
      },
    },
  );
  return { saved: saves, calls };
}

async function open() {
  render(<GuideWindow />);
  await screen.findByRole("heading", { name: info.title });
}

const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const captures = (steps: GuideStep[]) => steps.map((step) => step.capture);

describe("GuideWindow", () => {
  it("lists the steps with their descriptions, and one whose capture is gone", async () => {
    mockGuide();
    await open();
    expect(screen.getByRole("textbox", { name: "Step 1" })).toHaveValue("Open the File menu");
    expect(screen.getByRole("textbox", { name: "Step 2" })).toHaveValue("Click Save");
    const missing = within(screen.getAllByRole("listitem")[2]);
    expect(missing.getByText("Capture not found")).toBeInTheDocument();
    expect(missing.getByRole("button", { name: "Open in editor" })).toBeDisabled();
  });

  it("says why the guide could not be opened", async () => {
    mockGuide({
      guide_info: () => {
        throw "the guide file is missing";
      },
    });
    render(<GuideWindow />);
    expect(await screen.findByRole("alert")).toHaveTextContent("the guide file is missing");
  });

  it("says when a guide has no steps, with nothing to copy or export", async () => {
    mockGuide({ guide_info: () => ({ ...info, steps: [] }) });
    await open();
    expect(screen.getByText("This guide has no steps. Deleted steps stay in the Library.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Export" })).toBeDisabled();
  });

  it("saves a reordered guide", async () => {
    const { saved } = mockGuide();
    await open();
    expect(screen.getByRole("button", { name: "Move step 1 up" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move step 3 down" })).toBeDisabled();
    click("Move step 2 up");
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual([
      { capture: "originals/b.png", description: "Click Save" },
      { capture: "originals/a.png", description: "Open the File menu" },
      { capture: "originals/c.png", description: "Click Close" },
    ]);
    click("Move step 2 down");
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(captures(saved[1])).toEqual(["originals/b.png", "originals/c.png", "originals/a.png"]);
  });

  it("keeps the focus with a step that is moved, and near one that is deleted", async () => {
    mockGuide();
    await open();
    const press = (name: string) => {
      const button = screen.getByRole("button", { name });
      button.focus();
      fireEvent.click(button);
    };
    const focused = (name: string) => expect(screen.getByRole("button", { name })).toHaveFocus();
    press("Move step 3 up");
    focused("Move step 2 up");
    press("Move step 2 up");
    focused("Move step 1 down");
    press("Delete step 1");
    focused("Delete step 1");
    press("Delete step 2");
    focused("Delete step 1");
    press("Delete step 1");
    focused("Undo");
    press("Undo");
    focused("Delete step 1");
  });

  it("saves an edited description, and says why when it cannot", async () => {
    let fails = false;
    const saves: GuideStep[][] = [];
    mockGuide({
      guide_save: ({ steps }) => {
        if (fails) throw "the disk is full";
        saves.push(steps);
        return null;
      },
    });
    await open();
    const text = screen.getByDisplayValue("Click Save");
    fireEvent.change(text, { target: { value: "Click Save in the toolbar" } });
    fireEvent.blur(text);
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0][1].description).toBe("Click Save in the toolbar");

    fails = true;
    fireEvent.change(text, { target: { value: "Save it" } });
    fireEvent.blur(text);
    expect(await screen.findByRole("alert")).toHaveTextContent("the disk is full");
    expect(text).toHaveValue("Save it");
  });

  it("saves the description being typed when the window closes", async () => {
    const { saved, calls } = mockGuide();
    await open();
    const text = screen.getByDisplayValue("Click Save");
    text.focus();
    fireEvent.change(text, { target: { value: "Click Save in the toolbar" } });
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(calls.map(({ cmd }) => cmd)).toContain("plugin:window|destroy"));
    expect(saved).toHaveLength(1);
    expect(saved[0][1].description).toBe("Click Save in the toolbar");
  });

  it("holds the first close when the guide could not be saved", async () => {
    const { calls } = mockGuide({
      guide_save: () => {
        throw "the disk is full";
      },
    });
    await open();
    const text = screen.getByDisplayValue("Click Save");
    text.focus();
    fireEvent.change(text, { target: { value: "Save it" } });
    const closed = () => calls.some(({ cmd }) => cmd === "plugin:window|destroy");
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Could not save the guide. Close again to discard your changes."));
    expect(closed()).toBe(false);
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(closed()).toBe(true));
  });

  it("takes descriptions written by the AI as they arrive, except where the user has typed", async () => {
    let current = info;
    mockGuide({ guide_info: () => current });
    await open();
    fireEvent.change(screen.getByDisplayValue("Click Save"), { target: { value: "My own words" } });
    current = { ...info, steps: info.steps.map((step) => ({ ...step, description: `AI: ${step.description}` })) };
    await act(() => emit("guide-changed"));
    expect(await screen.findByDisplayValue("AI: Open the File menu")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Step 2" })).toHaveValue("My own words");
  });

  it("deletes a step from the guide only, and puts it back in its place from the toast's Undo", async () => {
    const { saved } = mockGuide();
    await open();
    click("Delete step 2");
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(captures(saved[0])).toEqual(["originals/a.png", "originals/c.png"]);
    expect(screen.getByRole("status")).toHaveTextContent("Step 2 deleted.");
    click("Undo");
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]).toEqual([
      { capture: "originals/a.png", description: "Open the File menu" },
      { capture: "originals/b.png", description: "Click Save" },
      { capture: "originals/c.png", description: "Click Close" },
    ]);
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
  });

  it("restores deleted steps in reverse order with Ctrl Z, even once the toast has gone", async () => {
    const { saved } = mockGuide();
    await open();
    click("Delete step 1");
    click("Delete step 2");
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(captures(saved[1])).toEqual(["originals/b.png"]);
    await pass(8000);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(saved).toHaveLength(3));
    expect(captures(saved[2])).toEqual(["originals/b.png", "originals/c.png"]);
    fireEvent.keyDown(window, { key: "я", code: "KeyZ", ctrlKey: true });
    await waitFor(() => expect(saved).toHaveLength(4));
    expect(captures(saved[3])).toEqual(["originals/a.png", "originals/b.png", "originals/c.png"]);

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await act(async () => {});
    expect(saved).toHaveLength(4);
  });

  it("leaves Ctrl Z to a description being edited", async () => {
    const { saved } = mockGuide();
    await open();
    click("Delete step 1");
    await waitFor(() => expect(saved).toHaveLength(1));
    fireEvent.keyDown(screen.getByDisplayValue("Click Save"), { key: "z", ctrlKey: true });
    await act(async () => {});
    expect(saved).toHaveLength(1);
    expect(screen.queryByDisplayValue("Open the File menu")).not.toBeInTheDocument();
  });
});

describe("GuideWindow's pictures", () => {
  beforeEach(() => {
    drawing.drawn.length = 0;
    Object.assign(URL, { createObjectURL: () => "blob:step", revokeObjectURL: () => {} });
  });

  afterEach(() => {
    drawing.drawn.length = 0;
    drawing.hold = null;
  });

  async function openDrawn() {
    await open();
    await waitFor(() => expect(screen.getAllByRole("button", { name: /^View step/ })).toHaveLength(2));
  }
  const png = (number: number) => btoa(String.fromCharCode(number));
  const sent = [
    { description: "Open the File menu", png: png(1) },
    { description: "Click Save", png: png(2) },
    { description: "Click Close", png: null },
  ];
  const payloads = (calls: CommandCall[], name: string) => calls.filter(({ cmd }) => cmd === name).map(({ payload }) => payload);


  const blurred = (number: number) => ({
    ...badge(number),
    shapes: [...badge(number).shapes, { id: "b", type: "blur", x: 1, y: 2, width: 30, height: 10, pixelSize: 12 }],
  });
  const hides = (entry: Drawn) => entry.annotations.shapes.some((shape) => shape.type === "blur");

  it("draws a step again once the editor has saved a blur on it, and only that step", async () => {
    let current = info;
    mockGuide({ guide_info: () => current });
    await open();
    await waitFor(() => expect(drawn()).toHaveLength(2));
    current = { ...info, steps: info.steps.map((step, at) => (at === 0 ? { ...step, saved: saved(blurred(1)) } : step)) };
    await act(() => emit("library-changed"));
    await waitFor(() => expect(drawn()).toHaveLength(3));
    expect(hides(drawn()[2])).toBe(true);
  });

  it("takes away a picture whose edits can no longer be read", async () => {
    let current = info;
    mockGuide({ guide_info: () => current });
    await open();
    await screen.findByRole("button", { name: "View step 1 larger" });
    current = { ...info, steps: info.steps.map((step, at) => (at === 0 ? { ...step, saved: null, error: "damaged" } : step)) };
    await act(() => emit("library-changed"));
    expect(await screen.findByText("Could not read this step's edits")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "View step 1 larger" })).not.toBeInTheDocument();
  });

  it.each(["Copy", "Export"])("%s holds the latest blur, even on a renamed capture and before the window has heard of it", async (way) => {
    let current = info;
    const { calls } = mockGuide({ guide_info: () => current });
    await open();
    await waitFor(() => expect(drawn()).toHaveLength(2));
    current = { ...info, steps: info.steps.map((step, at) => (at === 0 ? { ...step, capture: "originals/new.png", saved: saved(blurred(1)) } : step)) };
    click(way);
    if (way === "Export") fireEvent.click(screen.getByRole("menuitem", { name: /HTML/ }));
    await waitFor(() => expect(calls.map(({ cmd }) => cmd)).toContain(way === "Copy" ? "guide_copy" : "guide_export"));
    expect(drawn()).toHaveLength(3);
    expect(hides(drawn()[2])).toBe(true);
  });

  it("copies nothing when the latest edits cannot be read", async () => {
    let fails = false;
    const { calls } = mockGuide({
      guide_info: () => {
        if (fails) throw "the guide file is missing";
        return info;
      },
    });
    await open();
    fails = true;
    click("Copy");
    expect(await screen.findByRole("alert")).toHaveTextContent("the guide file is missing");
    expect(calls.map(({ cmd }) => cmd)).not.toContain("guide_copy");
  });

  it("exports a guide from the shared folder, remembers its destination and names the steps without a picture", async () => {
    const { calls } = mockGuide({ guide_export: () => null });
    await openDrawn();
    click("Export");
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "Markdown .md",
      "HTML .html",
      "Word document .docx",
      "PowerPoint deck .pptx",
    ]);
    fireEvent.click(screen.getByRole("menuitem", { name: /Markdown/ }));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(await screen.findByText("Exported to /desktop/guide.md. Step without a picture: 3.")).toBeInTheDocument();
    expect(calls.find(({ cmd }) => cmd === "choose_export_file")?.payload).toMatchObject({
      options: { defaultPath: `/exports/${info.title}.md` },
    });
    expect(calls).toContainEqual({ cmd: "guide_export", payload: { format: "markdown", path: "/desktop/guide.md", steps: sent } });
    expect(calls).toContainEqual({ cmd: "set_last_export_folder", payload: { folder: "/desktop" } });
  });

  it("exports nothing when the save dialog is cancelled", async () => {
    const { calls } = mockGuide({ guide_export: () => null }, null);
    await openDrawn();
    click("Export");
    fireEvent.click(screen.getByRole("menuitem", { name: /Markdown/ }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Export" })).toBeEnabled());
    expect(calls.map(({ cmd }) => cmd)).toContain("choose_export_file");
    expect(calls.map(({ cmd }) => cmd)).not.toContain("guide_export");
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("copies the guide, saying when it is done and why it failed", async () => {
    let fails = true;
    const { calls } = mockGuide({
      guide_info: () => ({ ...info, steps: info.steps.slice(0, 2) }),
      guide_copy: () => {
        if (fails) throw "the clipboard is busy";
        return null;
      },
    });
    await openDrawn();
    click("Copy");
    expect(await screen.findByRole("alert")).toHaveTextContent("the clipboard is busy");

    fails = false;
    click("Copy");
    expect(await screen.findByText("Copied the guide.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(payloads(calls, "guide_copy")[1]).toEqual({ steps: sent.slice(0, 2) });
  });

  it("waits for steps still being drawn before it copies", async () => {
    let finish = () => {};
    drawing.hold = new Promise((resolve) => (finish = resolve));
    const { calls } = mockGuide({ guide_copy: () => null });
    await open();
    click("Copy");
    await act(async () => {});
    expect(payloads(calls, "guide_copy")).toEqual([]);
    finish();
    expect(await screen.findByText("Copied the guide. Step without a picture: 3.")).toBeInTheDocument();
    expect(payloads(calls, "guide_copy")).toEqual([{ steps: sent }]);
  });

  it("copies the badge numbers of the new order right after a step is moved or deleted", async () => {
    const { calls } = mockGuide({ guide_copy: () => null });
    await openDrawn();
    click("Move step 2 up");
    click("Copy");
    await waitFor(() => expect(payloads(calls, "guide_copy")).toHaveLength(1));
    expect(payloads(calls, "guide_copy")[0]).toEqual({
      steps: [
        { description: "Click Save", png: png(1) },
        { description: "Open the File menu", png: png(2) },
        { description: "Click Close", png: null },
      ],
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Copy" })).toBeEnabled());
    click("Delete step 1");
    click("Copy");
    await waitFor(() => expect(payloads(calls, "guide_copy")).toHaveLength(2));
    expect(payloads(calls, "guide_copy")[1]).toMatchObject({ steps: [{ png: png(1) }, { png: null }] });
  });

  it("copies the rest when a capture cannot be opened or its edits cannot be read, never the plain capture", async () => {
    const steps = [
      { ...info.steps[0], capture: "originals/broken.png" },
      info.steps[1],
      { ...info.steps[0], saved: null, error: "could not parse a.annotations.json" },
      { ...info.steps[0], capture: "originals/newer.png", saved: saved({ version: 99, shapes: [] }) },
    ];
    const { calls } = mockGuide({
      guide_info: () => ({ ...info, steps }),
      guide_image: ({ capture }) => new ArrayBuffer(capture === "originals/broken.png" ? 0 : 4),
      guide_copy: () => null,
    });
    await open();
    expect(await screen.findByText("Could not open this capture")).toBeInTheDocument();
    expect(await screen.findAllByText("Could not read this step's edits")).toHaveLength(2);
    click("Copy");
    expect(await screen.findByText("Copied the guide. Steps without a picture: 1, 3, 4.")).toBeInTheDocument();
    expect(payloads(calls, "guide_copy")[0]).toMatchObject({ steps: [{ png: null }, { png: png(2) }, { png: null }, { png: null }] });
  });

  it("shows a step larger, and opens its capture in the editor", async () => {
    const { calls } = mockGuide({ guide_open_editor: () => null });
    await openDrawn();
    click("View step 2 larger");
    const dialog = within(screen.getByRole("dialog", { name: "Step 2" }));
    expect(dialog.getByRole("img", { name: "Step 2" })).toHaveAttribute("src", "blob:step");
    expect(dialog.getByText("Click Save")).toBeInTheDocument();
    fireEvent.click(screen.getAllByRole("button", { name: "Open in editor" })[1]);
    expect(calls).toContainEqual({ cmd: "guide_open_editor", payload: { capture: "originals/b.png" } });
  });

  it("draws a step with everything the editor saved: turn, backdrop, cuts, pointer and added images", async () => {
    const edits = {
      ...badge(1),
      rotation: 90,
      backdrop: { fill: "ocean", padding: 40, radius: 12, shadow: true },
      cuts: [{ axis: "y", start: 100, end: 160, edge: "straight" }],
    };
    const pointer = { image: "cG9pbnRlcg==", width: 16, height: 24, hotX: 2, hotY: 4, x: 50, y: 60 };
    const step = { ...info.steps[0], saved: saved(edits as Value, { scaleFactor: 2, pointer, showPointer: true }) };
    const { calls } = mockGuide({ guide_info: () => ({ ...info, steps: [step] }), guide_asset_image: () => new ArrayBuffer(8) });
    await open();
    await waitFor(() => expect(drawn()).toHaveLength(1));
    const [{ annotations, parts }] = drawn();
    expect(annotations).toMatchObject({ rotation: 90, backdrop: edits.backdrop, cuts: edits.cuts });
    expect(parts).toMatchObject({ scaleFactor: 2, pointer, showPointer: true });
    await parts.asset?.("logo.png");
    expect(calls).toContainEqual({ cmd: "guide_asset_image", payload: { capture: "originals/a.png", name: "logo.png" } });
  });
});
