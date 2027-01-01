import { act, fireEvent, renderHook, waitFor } from "@testing-library/react";
import { emit } from "@tauri-apps/api/event";
import { mockWindows } from "@tauri-apps/api/mocks";
import { describe, expect, it } from "vitest";
import type { Annotations, Shape } from "./model";
import { addShape } from "./tools";
import { AUTOSAVE_DELAY_MS, SAVE_RETRY_MS, useAnnotations } from "./useAnnotations";
import type { Value } from "../app/bindings";
import { mockCommands } from "../test/mockCommands";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";

fakeTimersInEachTest();

const step: Shape = { id: "s1", type: "step", color: "#e5484d", x: 10, y: 10, radius: 16 };
const rect: Shape = { id: "r1", type: "rect", color: "#0090ff", strokeWidth: 4, x: 1, y: 2, width: 30, height: 40 };

function mockEditor(annotations: Annotations | Value = { version: 1, shapes: [step] }, calls: string[] = [], disk = { full: false }, around: { hasNewer: boolean; hasOlder: boolean; annotations?: Value } = { hasNewer: false, hasOlder: false }, written?: () => Promise<void>): Annotations[] {
  const saved: Annotations[] = [];
  mockWindows("editor-1");
  mockCommands(
    {
      editor_info: () => ({ path: "/p/originals/shot.png", fileName: "shot.png", annotations: (around.annotations ?? annotations) as Value, scaleFactor: null, pointer: null, hasNewer: around.hasNewer, hasOlder: around.hasOlder }),
      editor_save_annotations: (payload) => {
        if (disk.full) throw "the disk is full";
        saved.push(JSON.parse(JSON.stringify(payload.annotations)));
        calls.push("save");
        return written ? written().then(() => null) : null;
      },
    },
    {
      shouldMockEvents: true,
      otherwise: (cmd) => {
        if (cmd === "plugin:window|destroy") {
          calls.push("destroy");
          return null;
        }
        throw new Error(`unexpected command ${cmd}`);
      },
    },
  );
  return saved;
}

const last = <T,>(items: T[]): T | undefined => items[items.length - 1];

async function loaded() {
  const hook = renderHook(() => useAnnotations(finishing));
  await waitFor(() => expect(hook.result.current.info).not.toBeNull());
  return hook;
}

const finishing = { current: () => undefined };

describe("useAnnotations", () => {
  it("reloads the saved sidecar without writing it back", async () => {
    const saved = mockEditor();
    const { result } = await loaded();
    expect(result.current.doc.shapes).toEqual([step]);
    expect(result.current.canUndo).toBe(false);
    await pass(AUTOSAVE_DELAY_MS * 2);
    expect(saved).toEqual([]);
  });

  it("starts empty for a capture without a sidecar", async () => {
    mockEditor(null);
    const { result } = await loaded();
    expect(result.current.doc).toEqual({ version: 1, shapes: [], crop: null });
  });

  it("auto-saves edits, undo and redo to the sidecar", async () => {
    const saved = mockEditor();
    const { result } = await loaded();

    act(() => result.current.commit(addShape(result.current.doc, rect)));
    await waitFor(() => expect(last(saved)?.shapes).toEqual([step, rect]));
    expect(last(saved)).toEqual({ version: 1, shapes: [step, rect], crop: null });
    await waitFor(() => expect(result.current.status).toBe("saved"));

    act(() => result.current.undo());
    await waitFor(() => expect(last(saved)?.shapes).toEqual([step]));

    act(() => result.current.redo());
    await waitFor(() => expect(last(saved)?.shapes).toEqual([step, rect]));
  });

  it("debounces a burst of edits into one write", async () => {
    const saved = mockEditor();
    const { result } = await loaded();
    act(() => {
      result.current.commit(addShape(result.current.doc, rect));
    });
    act(() => {
      result.current.commit({ ...result.current.doc, crop: { x: 0, y: 0, width: 20, height: 20 } });
    });
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].crop).toEqual({ x: 0, y: 0, width: 20, height: 20 });
  });

  it("writes nothing when an edit is undone before the save", async () => {
    const saved = mockEditor();
    const { result, unmount } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    act(() => result.current.undo());
    await pass(AUTOSAVE_DELAY_MS * 2);
    unmount();
    expect(saved).toEqual([]);
  });

  it("keeps an edit that could not be written, and writes it with the next one", async () => {
    const disk = { full: true };
    const saved = mockEditor(undefined, [], disk);
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    await waitFor(() => expect(result.current.status).toBe("error"));
    expect(result.current.doc.shapes).toEqual([step, rect]);

    disk.full = false;
    act(() => result.current.commit({ ...result.current.doc, crop: { x: 0, y: 0, width: 20, height: 20 } }));
    await waitFor(() => expect(result.current.status).toBe("saved"));
    expect(saved).toEqual([{ version: 1, shapes: [step, rect], crop: { x: 0, y: 0, width: 20, height: 20 } }]);
  });

  it("takes no edits while the editor steps away, and says whether the last one was written", async () => {
    const disk = { full: true };
    const saved = mockEditor(undefined, [], disk);
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    let written: boolean | undefined;
    await act(async () => {
      written = await result.current.freeze();
    });
    expect(written).toBe(false);
    act(() => result.current.undo());
    expect(result.current.doc.shapes).toEqual([step, rect]);

    disk.full = false;
    await act(async () => {
      written = await result.current.freeze();
    });
    expect(written).toBe(true);
    expect(last(saved)?.shapes).toEqual([step, rect]);
    act(() => result.current.thaw());
    act(() => result.current.undo());
    expect(result.current.doc.shapes).toEqual([step]);
  });

  it.each([
    ["the editor unmounts", (unmount: () => void) => unmount()],
    ["the page is put away", () => fireEvent(window, new Event("pagehide"))],
  ])("writes a pending edit when %s", async (_, leave) => {
    const saved = mockEditor();
    const { result, unmount } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    leave(unmount);
    await act(async () => {});
    expect(last(saved)?.shapes).toEqual([step, rect]);
  });

  it("writes a pending edit before the window closes", async () => {
    const calls: string[] = [];
    const saved = mockEditor(undefined, calls);
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(calls).toEqual(["save", "destroy"]), { timeout: AUTOSAVE_DELAY_MS / 2 });
    expect(last(saved)).toEqual({ version: 1, shapes: [step, rect], crop: null });
  });

  it("closes at once when nothing is pending", async () => {
    const calls: string[] = [];
    mockEditor(undefined, calls);
    await loaded();
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(calls).toEqual(["destroy"]));
  });

  it("holds the first close when the edits could not be saved, and lets a second one through", async () => {
    const calls: string[] = [];
    const disk = { full: true };
    const saved = mockEditor(undefined, calls, disk);
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(result.current.closeHeld).toBe(true));
    expect(calls).toEqual([]);

    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(calls).toEqual(["destroy"]));
    expect(saved).toEqual([]);
  });

  it("tries a failed save again by itself, and then closes as usual", async () => {
    const calls: string[] = [];
    const disk = { full: true };
    const saved = mockEditor(undefined, calls, disk);
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(result.current.closeHeld).toBe(true));
    await pass(SAVE_RETRY_MS);
    expect(result.current.closeHeld).toBe(true);

    disk.full = false;
    await pass(SAVE_RETRY_MS);
    await waitFor(() => expect(result.current).toMatchObject({ status: "saved", closeHeld: false }));
    expect(last(saved)?.shapes).toEqual([step, rect]);
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(calls).toEqual(["save", "destroy"]));
  });

  describe("with a slow save that fails once a newer one waits", () => {
    const answers: ((err?: string) => void)[] = [];
    const slow = async () => {
      answers.length = 0;
      const saved = mockEditor(undefined, [], undefined, undefined, () => new Promise<void>((done, fail) => answers.push((err) => (err ? fail(new Error(err)) : done()))));
      const hook = await loaded();
      act(() => hook.result.current.commit(addShape(hook.result.current.doc, rect)));
      await pass(AUTOSAVE_DELAY_MS);
      act(() => hook.result.current.commit({ ...hook.result.current.doc, shapes: [rect] }));
      await pass(AUTOSAVE_DELAY_MS);
      expect(answers).toHaveLength(1);
      await act(async () => answers[0]("the drive is gone"));
      await waitFor(() => expect(answers).toHaveLength(2));
      return { ...hook, saved };
    };

    it("never writes the older edits over the newer ones", async () => {
      const { result, saved } = await slow();
      await act(async () => answers[1]());
      await waitFor(() => expect(result.current.status).toBe("saved"));
      await pass(SAVE_RETRY_MS * 2);
      expect(saved.map((doc) => doc.shapes)).toEqual([[step, rect], [rect]]);
    });

    it("still saves the older edits when the newer one fails too and is undone", async () => {
      const { result, saved } = await slow();
      await act(async () => answers[1]("the drive is gone"));
      await waitFor(() => expect(result.current.status).toBe("error"));
      act(() => result.current.undo());
      await pass(AUTOSAVE_DELAY_MS);
      await act(async () => answers[2]());
      await waitFor(() => expect(result.current.status).toBe("saved"));
      expect(last(saved)?.shapes).toEqual([step, rect]);
    });
  });

  it("closes at once when the edit that could not be saved was undone", async () => {
    const calls: string[] = [];
    mockEditor(undefined, calls, { full: true });
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    await waitFor(() => expect(result.current.status).toBe("error"));
    act(() => result.current.undo());
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(calls).toEqual(["destroy"]));
  });

  it("undoes a run of previews in one step, and starts another once settled", async () => {
    mockEditor();
    const { result } = await loaded();
    const start = result.current.doc;
    const crop = (width: number) => ({ ...start, crop: { x: 0, y: 0, width, height: 20 } });
    act(() => result.current.preview(crop(1)));
    act(() => result.current.preview(crop(2)));
    act(() => result.current.settle());
    act(() => result.current.preview(crop(3)));
    act(() => result.current.preview(crop(4)));
    expect(result.current.doc).toEqual(crop(4));
    act(() => result.current.undo());
    expect(result.current.doc).toEqual(crop(2));
    act(() => result.current.preview(crop(5)));
    act(() => result.current.undo());
    act(() => result.current.undo());
    expect(result.current.doc).toBe(start);
  });

  it("offers a neighbouring capture as soon as there is one, keeping the edits", async () => {
    const around = { hasNewer: false, hasOlder: false };
    mockEditor(undefined, [], undefined, around);
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    around.hasNewer = true;
    await act(() => emit("library-changed"));
    await waitFor(() => expect(result.current.info?.hasNewer).toBe(true));
    expect(result.current.doc.shapes).toEqual([step, rect]);
  });

  it("takes on the number a guide gave a badge, in every undo step", async () => {
    const badge = (number: number): Shape => ({ ...step, number });
    const around: { hasNewer: boolean; hasOlder: boolean; annotations?: Value } = { hasNewer: false, hasOlder: false };
    const saved = mockEditor({ version: 1, shapes: [badge(3)] }, [], undefined, around);
    const { result } = await loaded();
    act(() => result.current.commit(addShape(result.current.doc, rect)));
    await waitFor(() => expect(saved).toHaveLength(1));
    around.annotations = { version: 1, shapes: [badge(1)] } as unknown as Value;
    await act(() => emit("library-changed"));
    await waitFor(() => expect(result.current.doc.shapes).toEqual([badge(1), rect]));
    act(() => result.current.undo());
    expect(result.current.doc.shapes).toEqual([badge(1)]);
    expect(result.current.canRedo).toBe(true);
  });

  it("reports a sidecar from a newer version instead of editing it", async () => {
    mockEditor({ version: 9, shapes: [] });
    const { result } = renderHook(() => useAnnotations(finishing));
    await waitFor(() => expect(result.current.error).toMatch(/version 9/));
  });
});
