import { invoke } from "@tauri-apps/api/core";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PICK_TIMEOUT_MS, pickRecording } from "./api";

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  invoke: vi.fn(async () => null),
}));

describe("pickRecording", () => {
  afterEach(() => vi.useRealTimers());

  const input = () => document.querySelector<HTMLInputElement>("input[type=file]");
  const answer = (files: File[]) => {
    const field = input()!;
    Object.defineProperty(field, "files", { value: files });
    field.dispatchEvent(new Event("change"));
  };

  it("hands over the file the app chose for a hidden field, and takes the field away", async () => {
    const file = new File(["x"], "clip.mp4", { type: "video/mp4" });
    const picking = pickRecording("/recordings/clip.mp4");
    const pick = Number(input()!.id.replace("recording-file-", ""));
    expect(input()).toMatchObject({ hidden: true, accept: `video/x-grab-it-${pick}` });
    expect(invoke).toHaveBeenLastCalledWith("recording_open_file", { pick, path: "/recordings/clip.mp4" }, undefined);
    answer([file]);
    expect(await picking).toBe(file);
    expect(input()).toBeNull();
  });

  it("gives up on an empty answer, a refusal or a long silence", async () => {
    const empty = pickRecording("/recordings/clip.mp4");
    answer([]);
    await expect(empty).rejects.toThrow("was not opened");
    vi.mocked(invoke).mockRejectedValueOnce("not a recording");
    await expect(pickRecording("/etc/passwd")).rejects.toBe("not a recording");
    vi.useFakeTimers();
    const silent = expect(pickRecording("/recordings/clip.mp4")).rejects.toThrow("not opened in time");
    await vi.advanceTimersByTimeAsync(PICK_TIMEOUT_MS);
    await silent;
    expect(input()).toBeNull();
  });
});
