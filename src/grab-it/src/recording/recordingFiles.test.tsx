import { StrictMode } from "react";
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { holdRecording, useRecordingSrc } from "./recordingFiles";

const api = vi.hoisted(() => ({
  fromBlob: true,
  pickRecording: vi.fn<(path: string) => Promise<Blob>>(),
  fetchRecording: vi.fn<(url: string, onShare: (share: number) => void) => Promise<Blob>>(),
}));
vi.mock("./api", () => ({
  playsFromBlob: () => api.fromBlob,
  pickRecording: api.pickRecording,
  fetchRecording: api.fetchRecording,
  videoSrc: (path: string) => `grab-it-video://localhost${path}`,
}));

const revoke = vi.fn();

beforeEach(() => {
  let made = 0;
  api.fromBlob = true;
  api.pickRecording.mockReset().mockImplementation(async () => new Blob(["x"]));
  api.fetchRecording.mockReset().mockImplementation(async () => new Blob(["x"]));
  revoke.mockReset();
  Object.assign(URL, { createObjectURL: () => `blob:${++made}`, revokeObjectURL: revoke });
});

afterEach(() => act(async () => undefined));

describe("useRecordingSrc", () => {
  it("opens the file once, and lets it go when the last player closes", async () => {
    const { result, unmount } = renderHook(() => useRecordingSrc("/a.mp4"), { wrapper: StrictMode });
    await waitFor(() => expect(result.current.src).toBe("blob:1"));
    const other = holdRecording("/a.mp4");
    expect(await other.url).toBe("blob:1");
    unmount();
    await act(async () => undefined);
    expect(revoke).not.toHaveBeenCalled();
    other.release();
    other.release();
    await act(async () => undefined);
    expect(revoke.mock.calls).toEqual([["blob:1"]]);
    expect(api.pickRecording).toHaveBeenCalledTimes(1);
    expect(api.fetchRecording).not.toHaveBeenCalled();
  });

  it("reads the whole file when it cannot be opened, and tells how far it got", async () => {
    api.pickRecording.mockRejectedValue(new Error("no"));
    let report: (share: number) => void = () => undefined;
    let finish: (blob: Blob) => void = () => undefined;
    api.fetchRecording.mockImplementation((_, onShare) => {
      report = onShare;
      return new Promise((resolve) => (finish = resolve));
    });
    const { result, unmount } = renderHook(() => useRecordingSrc("/b.mp4"));
    await waitFor(() => expect(api.fetchRecording).toHaveBeenCalledWith("grab-it-video://localhost/b.mp4", expect.any(Function)));
    act(() => report(0.25));
    expect(result.current).toEqual({ src: null, share: 0.25, error: null });
    const late = vi.fn();
    const held = holdRecording("/b.mp4", late);
    expect(late).toHaveBeenCalledWith(0.25);
    await act(async () => finish(new Blob(["x"])));
    expect(result.current.src).toBe("blob:1");
    held.release();
    unmount();
  });

  it.each([
    [new Error("answered 403"), "answered 403"],
    ["gone", "gone"],
  ])("says why nothing could be read", async (reason, error) => {
    api.pickRecording.mockRejectedValue("no");
    api.fetchRecording.mockRejectedValue(reason);
    const { result, unmount } = renderHook(() => useRecordingSrc("/c.mp4"));
    await waitFor(() => expect(result.current.error).toBe(error));
    unmount();
    await act(async () => undefined);
    expect(revoke).not.toHaveBeenCalled();
  });

  it("plays straight from the scheme elsewhere", () => {
    api.fromBlob = false;
    const { result } = renderHook(() => useRecordingSrc("/a.mp4"));
    expect(result.current).toEqual({ src: "grab-it-video://localhost/a.mp4", share: null, error: null });
    expect(api.pickRecording).not.toHaveBeenCalled();
  });
});
