import { emit } from "@tauri-apps/api/event";
import { mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockCommands } from "../test/mockCommands";
import { SAVE_EDITS_EVENT } from "./api";
import { answerSaveRequests, beforeClose } from "./closing";

describe("answerSaveRequests", () => {
  let answers: unknown[];
  let stops: (() => void)[];

  beforeEach(async () => {
    answers = [];
    mockWindows("main");
    mockCommands(
      {
        edits_saved: (args) => void answers.push(args),
      },
      { shouldMockEvents: true },
    );
    stops = [await answerSaveRequests()];
  });

  afterEach(() => stops.forEach((stop) => stop()));

  it("answers at once from a window with nothing to save", async () => {
    await emit(SAVE_EDITS_EVENT, 7);
    await vi.waitFor(() => expect(answers).toEqual([{ request: 7, saved: true }]));
  });

  it("leaves the field being typed in, then waits until everything is saved", async () => {
    const field = document.body.appendChild(document.createElement("textarea"));
    const left = vi.fn();
    field.addEventListener("blur", left);
    field.focus();
    let finish: (saved: boolean) => void = () => {};
    stops.push(
      beforeClose(() => {
        expect(left).toHaveBeenCalled();
        return new Promise((resolve) => (finish = resolve));
      }),
    );
    await emit(SAVE_EDITS_EVENT, 1);
    await vi.waitFor(() => expect(left).toHaveBeenCalled());
    expect(answers).toEqual([]);
    finish(true);
    await vi.waitFor(() => expect(answers).toEqual([{ request: 1, saved: true }]));
    field.remove();
  });

  it.each([
    ["holds its close", () => Promise.resolve(false)],
    ["fails", () => Promise.reject(new Error("the disk is full"))],
  ])("says the edits are not saved when a part of the window %s", async (_, mayClose) => {
    stops.push(beforeClose(() => Promise.resolve(true)), beforeClose(mayClose));
    await emit(SAVE_EDITS_EVENT, 2);
    await vi.waitFor(() => expect(answers).toEqual([{ request: 2, saved: false }]));
  });

  it("no longer asks a part of the window that has gone", async () => {
    beforeClose(() => Promise.resolve(false))();
    await emit(SAVE_EDITS_EVENT, 3);
    await vi.waitFor(() => expect(answers).toEqual([{ request: 3, saved: true }]));
  });
});
