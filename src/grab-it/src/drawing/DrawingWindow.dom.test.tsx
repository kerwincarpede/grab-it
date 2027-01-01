import { render, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { renderCapture } from "../editor/renderCapture";
import { mockCommands } from "../test/mockCommands";
import type { ShotAnnotations_Serialize } from "../app/bindings";
import DrawingWindow from "./DrawingWindow";

vi.mock("../editor/renderCapture", () => ({ renderCapture: vi.fn(async () => new Uint8Array([1, 2])) }));

afterEach(() => {
  window.location.hash = "";
  vi.clearAllMocks();
});

function open(annotations: () => ShotAnnotations_Serialize) {
  window.location.hash = "#/drawing?7";
  const calls = mockCommands({
    library_image: () => new ArrayBuffer(4),
    library_annotations: annotations,
    drawing_done: () => null,
    drawing_failed: () => undefined,
  });
  render(<DrawingWindow />);
  return calls;
}

it("hands back the capture drawn with its edits", async () => {
  const annotations = { version: 1, shapes: [] };
  const calls = open(() => ({ annotations, scaleFactor: 2, pointer: null, showPointer: false, editedAt: 5 }));
  await waitFor(() => expect(calls.find((call) => call.cmd === "drawing_done")?.payload).toEqual(new Uint8Array([1, 2])));
  expect(calls).toContainEqual({ cmd: "library_image", payload: { id: 7 } });
  expect(vi.mocked(renderCapture).mock.calls[0][1]).toEqual(annotations);
  expect(vi.mocked(renderCapture).mock.calls[0][2]).toMatchObject({ whole: true });
  expect(calls.map((call) => call.cmd)).not.toContain("drawing_failed");
});

it("sends no picture when the edits cannot be read", async () => {
  const calls = open(() => {
    throw new Error("unsupported annotations version 9");
  });
  await waitFor(() => expect(calls).toContainEqual({ cmd: "drawing_failed", payload: { message: "unsupported annotations version 9" } }));
  expect(calls.map((call) => call.cmd)).not.toContain("drawing_done");
});
