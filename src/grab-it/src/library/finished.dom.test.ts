import { afterEach, expect, it, vi } from "vitest";
import { renderCapture } from "../editor/renderCapture";
import { mockCommands } from "../test/mockCommands";
import { copyFinished } from "./finished";

vi.mock("../editor/renderCapture", () => ({ renderCapture: vi.fn(async () => new Uint8Array([1])) }));

afterEach(() => vi.clearAllMocks());

it("copies an edited capture with its pointer and its own added images", async () => {
  const pointer = { image: "", width: 16, height: 24, hotX: 2, hotY: 4, x: 50, y: 60 };
  const annotations = { version: 1, shapes: [] };
  const calls = mockCommands({
    library_image: () => new ArrayBuffer(4),
    library_annotations: () => ({ annotations, scaleFactor: 2, pointer, showPointer: true, editedAt: 5 }),
    library_asset_image: () => new ArrayBuffer(8),
    editor_copy: () => null,
  });
  await copyFinished({ id: 7, editedAt: 5 });
  expect(calls.map((call) => call.cmd)).toContain("editor_copy");

  const [, drawn, parts] = vi.mocked(renderCapture).mock.calls[0];
  expect(drawn).toEqual(annotations);
  expect(parts).toMatchObject({ scaleFactor: 2, pointer, showPointer: true });
  await parts?.asset?.("logo.png");
  expect(calls[calls.length - 1]).toEqual({ cmd: "library_asset_image", payload: { id: 7, name: "logo.png" } });
});
