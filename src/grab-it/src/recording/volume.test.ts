import { describe, expect, it } from "vitest";
import { EDITS_VERSION, parseEdits, serializeEdits, TRACKS_VERSION, VOLUME_VERSION } from "./edits";
import { defaultTimeline, exportAudio, heardClips, needsTracks, setClipSound, setTrackSound, splitAt, withTimeline, type Timeline } from "./tracks";
import { gainOf, heardLevel, parseSound, soundFields, withSound } from "./volume";

const OWN = "a.mp4";
const hasAudio = () => true;
const timeline = (): Timeline => defaultTimeline([{ id: "own", source: OWN, startMs: 0, endMs: 10_000 }], hasAudio);
const saved = (next: Timeline) => serializeEdits(withTimeline({ version: 1 }, next, OWN, 10_000, hasAudio));

describe("a sound's volume", () => {
  it("multiplies a clip's volume with its track's, and is silent when either is muted", () => {
    expect(gainOf({}, {})).toBe(1);
    expect(gainOf({ volume: 50 }, { volume: 40 })).toBeCloseTo(0.2);
    expect(gainOf({ volume: 50, muted: true }, {})).toBe(0);
    expect(gainOf({}, { volume: 0 })).toBe(0);
  });

  it("keeps only what differs from full volume", () => {
    expect(soundFields({ volume: 100, muted: false })).toEqual({});
    expect(withSound({ volume: 40, muted: true }, { muted: false })).toEqual({ volume: 40 });
    expect(withSound({ volume: 40 }, { volume: 100 })).toEqual({});
    expect(withSound({}, { volume: 140 })).toEqual({});
    expect(withSound({}, { volume: 33.6 })).toEqual({ volume: 34 });
  });

  it("reads anything it does not understand as full volume", () => {
    expect(parseSound({ volume: "loud", muted: "yes" })).toEqual({});
    expect(parseSound({ volume: -4, muted: true })).toEqual({ volume: 0, muted: true });
  });
});

describe("volumes on the timeline", () => {
  it("writes the newer version only for edits that change a volume", () => {
    const plain = timeline();
    expect(needsTracks(plain, hasAudio)).toBe(false);
    expect(saved(plain)).toEqual({ version: 1 });
    const locked = { ...plain, tracks: plain.tracks.map((track) => ({ ...track, locked: true })) };
    expect(saved(locked).version).toBe(TRACKS_VERSION);
    expect(saved(setTrackSound(plain, "audio-1", { volume: 60 })).version).toBe(VOLUME_VERSION);
    expect(saved(setTrackSound(plain, "audio-1", { volume: 100 }))).toEqual({ version: 1 });
  });

  it("reads back what it saved, and ignores a volume in an older version", () => {
    const next = setClipSound(setTrackSound(timeline(), "audio-1", { volume: 60 }), new Set(["own-sound"]), { muted: true });
    const written = JSON.parse(JSON.stringify(saved(next)));
    const read = parseEdits(written);
    expect(read.version).toBe(EDITS_VERSION);
    expect(read.tracks?.[1]).toMatchObject({ volume: 60, clips: [{ id: "own-sound", muted: true }] });
    expect(serializeEdits(read)).toEqual(written);
    const older = parseEdits({ ...written, version: TRACKS_VERSION });
    expect(older.tracks?.[1]).not.toHaveProperty("volume");
    expect(older.version).toBe(TRACKS_VERSION);
  });

  it("sends the export each clip's gain, and leaves silent clips out", () => {
    const halves = splitAt(timeline(), 4000, undefined, undefined, (() => {
      let next = 0;
      return () => `n${next++}`;
    })());
    const [first, second] = halves.tracks[1].clips;
    const quieter = setTrackSound(setClipSound(halves, new Set([first.id]), { volume: 50 }), "audio-1", { volume: 50 });
    expect(exportAudio(quieter).map((clip) => clip.gain)).toEqual([0.25, 0.5]);
    const muted = setClipSound(quieter, new Set([second.id]), { muted: true });
    expect(exportAudio(muted)).toEqual([{ source: OWN, startMs: 0, endMs: 4000, atMs: 0, gain: 0.25 }]);
    expect(heardClips(muted).map((clip) => clip.gain)).toEqual([0.25, 0]);
    expect(exportAudio(timeline())[0]).not.toHaveProperty("gain");
  });

  it("keeps a clip's volume on both halves of a split", () => {
    const next = splitAt(setClipSound(timeline(), new Set(["own-sound"]), { volume: 30 }), 4000);
    expect(next.tracks[1].clips.map((clip) => clip.volume)).toEqual([30, 30]);
  });

  it("leaves the picture tracks alone", () => {
    expect(setTrackSound(timeline(), "video-1", { muted: true }).tracks[0]).not.toHaveProperty("muted");
  });
});

describe("the level a clip is heard at", () => {
  it.each([
    [{}, {}, 1, null],
    [{ volume: 50 }, {}, 0.5, "50%"],
    [{ volume: 50 }, { volume: 40 }, 0.2, "20%"],
    [{ volume: 0 }, {}, 0, "0%"],
    [{}, { muted: true, volume: 40 }, 0, "Muted"],
    [{ muted: true }, {}, 0, null],
  ])("of a track at %j and a clip at %j", (track, clip, gain, label) => {
    expect(heardLevel(track, clip)).toEqual({ gain, label });
  });
});
