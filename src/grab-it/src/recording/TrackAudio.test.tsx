import { render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import TrackAudio from "./TrackAudio";

vi.mock("./api", () => ({
  videoSrc: (path: string) => `grab-it-video://localhost${path}`,
}));

const clip = (id: string, atMs: number, gain = 1) => ({ id, source: "a.mp4", startMs: 1000, endMs: 3000, atMs, gain });

afterEach(() => {
  vi.restoreAllMocks();
});

describe("TrackAudio", () => {
  const at = (currentMs: number, playing: boolean) => <TrackAudio clips={[clip("s", 2000)]} pathOf={() => "/a.mp4"} currentMs={currentMs} playing={playing} />;

  it("waits at a clip's first moment before its place, and follows the playhead inside it", () => {
    const placed = vi.spyOn(HTMLMediaElement.prototype, "currentTime", "set");
    const { rerender } = render(at(0, false));
    expect(placed).toHaveBeenLastCalledWith(1);
    rerender(at(2500, false));
    expect(placed).toHaveBeenLastCalledWith(1.5);
  });

  it("plays each clip at its volume, and follows a change", () => {
    const quiet = (gain: number) => <TrackAudio clips={[clip("s", 0, gain), clip("t", 5000)]} pathOf={() => "/a.mp4"} currentMs={0} playing={false} />;
    const { container, rerender } = render(quiet(0.35));
    const volumes = () => [...container.querySelectorAll("audio")].map((audio) => audio.volume);
    expect(volumes()).toEqual([0.35, 1]);
    rerender(quiet(0));
    expect(volumes()).toEqual([0, 1]);
  });

  it("opens a clip's sound shortly before the playhead reaches it, and keeps it open", () => {
    const far = (currentMs: number) => <TrackAudio clips={[clip("s", 0), clip("t", 60_000)]} pathOf={() => "/a.mp4"} currentMs={currentMs} playing={false} />;
    const { container, rerender } = render(far(0));
    const open = () => [...container.querySelectorAll("audio")].map((audio) => audio.dataset.clip);
    expect(open()).toEqual(["s"]);
    rerender(far(55_000));
    expect(open()).toEqual(["s", "t"]);
    rerender(far(0));
    expect(open()).toEqual(["s", "t"]);
  });

  it("while playing, nudges the rate for a small drift and seeks for a large one, then pauses at the clip's end", () => {
    let time = 1.5;
    let clock = 0;
    vi.spyOn(performance, "now").mockImplementation(() => clock);
    let paused = true;
    vi.spyOn(HTMLMediaElement.prototype, "currentTime", "get").mockImplementation(() => time);
    const placed = vi.spyOn(HTMLMediaElement.prototype, "currentTime", "set").mockReturnValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockImplementation(() => paused);
    vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(async () => void (paused = false));
    const pause = vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => void (paused = true));
    const { container, rerender } = render(at(2500, true));
    const audio = container.querySelector("audio")!;
    expect(audio).toMatchObject({ paused: false, playbackRate: 1 });
    time = 1.6;
    rerender(at(2550, true));
    expect(audio.playbackRate).toBe(0.97);
    rerender(at(2700, true));
    expect(audio.playbackRate).toBe(0.97);
    clock += 300;
    rerender(at(2700, true));
    expect(audio.playbackRate).toBe(1.03);
    expect(placed).not.toHaveBeenCalled();
    rerender(at(3000, true));
    expect(placed).toHaveBeenLastCalledWith(2);
    clock += 300;
    rerender(at(3100, true));
    expect(placed).toHaveBeenCalledTimes(1);
    clock += 1000;
    rerender(at(3200, true));
    expect(placed).toHaveBeenCalledTimes(2);
    rerender(at(2200, true));
    expect(placed).toHaveBeenCalledTimes(3);
    expect(pause).not.toHaveBeenCalled();
    rerender(at(4000, true));
    expect(audio).toMatchObject({ paused: true, playbackRate: 1 });
  });
});
