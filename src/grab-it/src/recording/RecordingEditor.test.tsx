import { StrictMode } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { mockConvertFileSrc, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { afterEach, describe, expect, it, vi } from "vitest";
import RecordingEditor from "./RecordingEditor";
import { SIZE_WAIT_MS } from "./RecordingVideo";
import { probeVideo } from "./sources";
import { HEAD_WIDTH, SIDE_PAD } from "./Timeline";
import { CAPTIONS_VERSION, TRACKS_VERSION } from "./edits";
import type { AudioKind, BackdropPreset, Value } from "../app/bindings";
import { mockCommands, type CommandCall } from "../test/mockCommands";
import { viewAt, viewTransform, type CursorPath, type Zoom } from "./zooms";
import type { RecordingChoice, RecordingPauses, RecordingProbe } from "./api";
import type { Transcript } from "./captions";

const clipOptions = () => {
  const row = screen.queryByRole("listbox", { name: "Clips" });
  return row ? within(row).queryAllByRole("option") : [];
};

vi.mock("./sources", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./sources")>();
  return { ...actual, probeVideo: vi.fn((path: string) => Promise.resolve(path.includes("Other") ? { durationMs: 6000, width: 720, height: 720 } : { durationMs: 12_000, width: 1920, height: 1080 })) };
});

let subtitlesAt: string | null = null;
const chooseExportFile = vi.fn<(name: string) => Promise<string | null>>(() => Promise.resolve(subtitlesAt));
vi.mock("../app/exportDialog", () => ({ chooseExportFile: (name: string) => chooseExportFile(name) }));

const VIEW = 100 + HEAD_WIDTH + SIDE_PAD * 2;

const user = userEvent.setup({ delay: null });
function button(name: string): HTMLElement {
  const labelled = Array.from(document.querySelectorAll("button")).filter((each) => (each.getAttribute("aria-label") ?? each.textContent?.trim()) === name);
  const groups = [...new Set(labelled.map((each) => each.parentElement as HTMLElement))];
  const found = groups.flatMap((group) => within(group).queryAllByRole("button", { name }));
  return found.length === 1 ? found[0] : screen.getByRole("button", { name });
}
const press = (name: string) => user.click(button(name));

const PATH = "/shots/recordings/Grab-it 2026-03-07 09-05-01.mp4";
const RECORDINGS = "/shots/recordings";
const OWN = "Grab-it 2026-03-07 09-05-01.mp4";
const OTHER = "Other take.mp4";
const OTHER_PATH = "/shots/recordings/Other take.mp4";
let probed: RecordingProbe | null = null;
let refused: Partial<Record<"plugin:dialog|open" | "recording_export_cancel" | "recording_info" | "recording_save_edits" | "recording_save_subtitles" | "recording_transcribe" | "recording_transcribe_cancel" | "save_backdrop_preset_image" | "set_backdrop_presets", string>> = {};
let storedPresets: BackdropPreset[] = [];
let picked: string | null | Promise<string> = null;
let presetImage: (path: string) => string | Promise<string> = (path) => path;
let frame: () => ArrayBuffer | Promise<ArrayBuffer> = () => new ArrayBuffer(4);
let gone: string[] = [];
let separate: string[] = [];
let silent: string[] = [];
let heard: RecordingPauses | string | ((noiseDb: number) => RecordingPauses | Promise<RecordingPauses>) = { sound: "microphone", pauses: [], canClean: true, pointer: null };
let spoken: Record<string, Transcript> = {};
let transcripts: Record<string, Transcript> = {};
let heldTranscribe: Record<string, { resolve: (transcript: Transcript) => void; reject: (err: string) => void }> = {};
let holdTranscribe: string[] = [];
let auditioned: (() => Promise<ArrayBuffer>) | null = null;
let sourceAudio: Record<string, AudioKind[]> = {};
const PEAKS = () => new Uint8Array(1200).fill(128).buffer;
let waveform: (fileName: string, audio: number) => ArrayBuffer | Promise<ArrayBuffer> = PEAKS;

const FILMSTRIP = () => new Uint8Array([4, 0, 0, 0, 255, 216]).buffer;
let filmstrip: (fileName: string) => ArrayBuffer | Promise<ArrayBuffer> = FILMSTRIP;
let choices: RecordingChoice[] = [];

interface Noise {
  removeNoise?: boolean;
  separateMicrophone?: boolean;
}

interface Backend {
  calls: (CommandCall & { headers?: Record<string, string> })[];
  exported?: { resolve: (path: string) => void; reject: (err: string) => void };
}

function mockBackend(edits: Value | null = null, cursor: CursorPath | null = null, audio: AudioKind[] = [], noise: Noise = {}, own = OWN): Backend {
  const backend: Backend = { calls: [] };
  mockConvertFileSrc("linux");
  const source = (name: string) => {
    if (gone.includes(name)) return Promise.reject(`${name} is not in the recordings folder`);
    return {
      path: `${RECORDINGS}/${name}`,
      fileName: name.slice(name.lastIndexOf("/") + 1),
      source: name,
      fps: 30,
      cursor: null,
      hasAudio: !silent.includes(name),
      audio: sourceAudio[name] ?? [],
      removeNoise: false,
      separateMicrophone: separate.includes(name),
    };
  };
  backend.calls = mockCommands(
    {
      recording_info: () => ({
        path: `${RECORDINGS}/${own}`,
        fileName: own.slice(own.lastIndexOf("/") + 1),
        source: own,
        recordingsFolder: RECORDINGS,
        edits,
        fps: 60,
        cursor,
        audio,
        removeNoise: noise.removeNoise ?? false,
        separateMicrophone: noise.separateMicrophone ?? false,
      }),
      get_editor_preferences: () => ({ backdropPresets: storedPresets }),
      set_backdrop_presets: ({ presets }) => (storedPresets = presets),
      save_backdrop_preset_image: ({ path }) => presetImage(path),
      recording_save_edits: () => null,
      recording_source: ({ fileName }) => source(fileName),
      recording_pick_source: ({ path }) => {
        if (!path.startsWith(`${RECORDINGS}/`)) return Promise.reject("Only recordings in the recordings folder can be added.");
        return source(path.slice(RECORDINGS.length + 1));
      },
      recording_export_cancel: () => undefined,
      recording_probe: ({ fileName }) => probed ?? Promise.reject(`ffmpeg cannot read ${fileName}`),
      recording_pauses: ({ noiseDb }) => (typeof heard === "function" ? heard(noiseDb) : typeof heard === "string" ? Promise.reject(heard) : heard),
      recording_audition: () => (auditioned ? auditioned() : new ArrayBuffer(4)),
      recording_waveform: ({ fileName, audio }) => waveform(fileName, audio),
      recording_filmstrip: ({ fileName }) => filmstrip(fileName),
      recording_frame: () => frame(),
      recording_choices: () => choices,
      recording_transcribe_model: () => ({ downloaded: false, bytes: 290_000_000 }),
      recording_transcript: ({ source }) => transcripts[source] ?? null,
      recording_transcribe: ({ source }) =>
        holdTranscribe.includes(source)
          ? new Promise<Transcript>((resolve, reject) => {
              heldTranscribe[source] = { resolve, reject };
            })
          : (spoken[source] ?? { version: 1, model: "whisper-base", language: null, segments: [] }),
      recording_transcribe_cancel: () => undefined,
      recording_save_subtitles: () => null,
      recording_export: () =>
        new Promise<string>((resolve, reject) => {
          backend.exported = { resolve, reject };
        }),
    },
    {
      shouldMockEvents: true,
      otherwise: (cmd) => (cmd === "plugin:dialog|open" ? picked : null),
    },
  );
  const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, args?: unknown, options?: { headers?: Record<string, string> }) => Promise<unknown> } })
    .__TAURI_INTERNALS__;
  const invoke = internals.invoke;
  internals.invoke = (cmd, args, options) => {
    const why = refused[cmd as keyof typeof refused];
    const answer = invoke(cmd, args, options);
    const result = why === undefined ? answer : answer.then(() => Promise.reject(why));
    const call = backend.calls[backend.calls.length - 1];
    if (call?.cmd === cmd && options?.headers) call.headers = options.headers;
    return result;
  };
  return backend;
}

async function exportCall(backend: Backend) {
  const call = await waitFor(() => {
    const found = backend.calls.find((entry) => entry.cmd === "recording_export");
    if (!found || !backend.exported) throw new Error("not exported yet");
    return found;
  });
  const header = call.headers?.["x-recording-export"] ?? "";
  return { plan: JSON.parse(decodeURIComponent(header)), body: Array.from(call.payload as unknown as Uint8Array) };
}

function stubCanvas(pngs: number[][]) {
  const ctx = new Proxy({} as Record<string | symbol, unknown>, {
    get: (target, key) => (key in target ? target[key] : () => ({ addColorStop: () => undefined })),
    set: (target, key, value) => {
      target[key] = value;
      return true;
    },
  });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as unknown as CanvasRenderingContext2D);
  let next = 0;
  vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation((callback) => {
    callback(new Blob([new Uint8Array(pngs[next++] ?? [])]));
  });
}

afterEach(() => {
  vi.restoreAllMocks();
  picked = null;
  probed = null;
  gone = [];
  separate = [];
  storedPresets = [];
  silent = [];
  heard = { sound: "microphone", pauses: [], canClean: true, pointer: null };
  auditioned = null;
  sourceAudio = {};
  waveform = PEAKS;
  filmstrip = FILMSTRIP;
  choices = [];
  presetImage = (path) => path;
  frame = () => new ArrayBuffer(4);
  vi.unstubAllGlobals();
  spoken = {};
  transcripts = {};
  heldTranscribe = {};
  holdTranscribe = [];
  subtitlesAt = null;
  refused = {};
  chooseExportFile.mockClear();
});

const saved = (backend: Backend) => backend.calls.filter((call) => call.cmd === "recording_save_edits").map((call) => (call.payload as { edits: unknown }).edits);
const lastSaved = (backend: Backend) => saved(backend)[saved(backend).length - 1];
const savedCaptions = (backend: Backend) => (lastSaved(backend) as { captions?: { burnIn: boolean; cues: { startMs: number; endMs: number }[] } } | undefined)?.captions;

function setVideoMetadata(video: HTMLVideoElement, duration: number, width: number, height: number) {
  Object.defineProperties(video, {
    readyState: { configurable: true, value: HTMLMediaElement.HAVE_CURRENT_DATA },
    duration: { configurable: true, value: duration },
    videoWidth: { configurable: true, value: width },
    videoHeight: { configurable: true, value: height },
  });
}

async function previewVideo(source: string): Promise<HTMLVideoElement> {
  return waitFor(() => {
    const video = Array.from(screen.getByTestId("recording-stage").querySelectorAll("video")).find((element) => element.dataset.source === source);
    if (!video) throw new Error(`Waiting for the preview of ${source}`);
    return video;
  });
}

async function loadVideo(source = OWN): Promise<HTMLVideoElement> {
  const video = await previewVideo(source);
  setVideoMetadata(video, 12, 1920, 1080);
  fireEvent.loadedMetadata(video);
  await waitFor(() => expect(screen.getByRole("slider", { name: "Trim end" })).toHaveAttribute("aria-valuemax", "12000"));
  return video;
}

async function showVideo(source: string): Promise<HTMLVideoElement> {
  const video = await previewVideo(source);
  if (source === OTHER) setVideoMetadata(video, 6, 720, 720);
  else setVideoMetadata(video, 12, 1920, 1080);
  fireEvent.loadedMetadata(video);
  return video;
}

async function loadSequence(clips = 2): Promise<HTMLVideoElement> {
  const video = await showVideo(OWN);
  await waitFor(() => expect(clipOptions()).toHaveLength(clips));
  return video;
}

function placeAt(element: Element, width: number, height: number, left = 0, top = 0) {
  vi.spyOn(element, "getBoundingClientRect").mockReturnValue({ left, top, x: left, y: top, width, height, right: left + width, bottom: top + height, toJSON: () => ({}) } as DOMRect);
}

function tap(element: Element, clientX: number) {
  fireEvent.pointerDown(element, { clientX });
  fireEvent.pointerUp(element, { clientX });
}

function drag(element: Element, from: number, to: number) {
  fireEvent.pointerDown(element, { clientX: from });
  fireEvent.pointerMove(element, { clientX: to });
  fireEvent.pointerUp(element, { clientX: to });
}

function placeTimeline(width: number, height: number, left = 0): HTMLElement {
  const ruler = screen.getByTestId("timeline-ruler");
  for (const element of [ruler, screen.queryByTestId("trim-strip")]) if (element) placeAt(element, width, height, left);
  return ruler;
}

async function addRecording() {
  if (!screen.queryByRole("complementary", { name: "Add a recording" })) await press("Recording");
  await press("Choose a file…");
}

function seekTo(x: number, width: number) {
  tap(placeTimeline(width, 26), x);
}

function layOutTimeline(): HTMLElement {
  const scroller = screen.getByTestId("timeline-scroll");
  Object.defineProperty(scroller, "clientWidth", { configurable: true, value: VIEW });
  Object.defineProperty(scroller, "scrollLeft", { configurable: true, writable: true, value: 0 });
  placeAt(scroller, VIEW, 80);
  fireEvent.scroll(scroller);
  return scroller;
}

function fakePlayback() {
  return {
    play: vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined),
    pause: vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {}),
  };
}

function playTo(video: HTMLVideoElement, seconds: number) {
  Object.defineProperty(video, "currentTime", { configurable: true, writable: true, value: seconds });
}

function holdFrames(): () => void {
  const frames: FrameRequestCallback[] = [];
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => frames.push(callback));
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});
  let at = 0;
  return () => act(() => {
    at += 20;
    frames.splice(0).forEach((frame) => frame(at));
  });
}

const undoKeys = () => fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });

interface SavedTracks {
  version: number;
  tracks: { id: string; name: string; kind: string; locked?: boolean; clips: { id: string; source?: string; startMs: number; endMs: number; atMs: number; link?: string }[] }[];
}
const savedTracks = (backend: Backend) => (lastSaved(backend) as SavedTracks | undefined)?.tracks ?? [];
const savedWithTracks = (backend: Backend) => waitFor(() => expect((lastSaved(backend) as SavedTracks).version).toBe(TRACKS_VERSION));

const JOINED = {
  version: 2,
  clips: [
    { id: "a", source: OWN, startMs: 1000, endMs: 5000 },
    { id: "b", source: OTHER, startMs: 0, endMs: 6000 },
  ],
};

const withTracks = (main: unknown[], sound: unknown[], name = "Audio 1") =>
  ({
    version: TRACKS_VERSION,
    tracks: [
      { id: "video-1", name: "Video 1", kind: "video", clips: main },
      { id: "audio-1", name, kind: "audio", clips: sound },
    ],
  }) as unknown as Value;

const withOverlay = (overlay: unknown[], main: unknown[], sound: unknown[] = []) => {
  const edits = withTracks(main, sound) as unknown as { version: number; tracks: unknown[] };
  return { ...edits, tracks: [{ id: "video-2", name: "Video 2", kind: "video", clips: overlay }, ...edits.tracks] } as unknown as Value;
};

const AREA_ZOOM = { id: "z1", startMs: 2000, endMs: 4000, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } };

describe("RecordingEditor", () => {
  it("plays the recording from the grab-it-video scheme", async () => {
    mockBackend();
    render(<RecordingEditor />);
    const video = await loadVideo();
    expect(video.getAttribute("src")).toBe(`grab-it-video://localhost/${encodeURIComponent(PATH)}`);
    expect(screen.getByText("Output 1920×1080")).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Trim start" })).toHaveAttribute("aria-valuenow", "0");
    expect(screen.getByRole("slider", { name: "Trim end" })).toHaveAttribute("aria-valuenow", "12000");
  });

  it("says why the recording could not be opened", async () => {
    refused = { recording_info: "the file is gone" };
    mockBackend();
    render(<RecordingEditor />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not open the recording: the file is gone");
    expect(screen.queryByRole("button", { name: "Export" })).not.toBeInTheDocument();
  });

  it("marks a recording the player cannot play, and holds Export back", async () => {
    mockBackend();
    render(<RecordingEditor />);
    const video = await loadVideo();
    fireEvent.error(video);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("The recording cannot be played."));
    expect(button("Export")).toBeDisabled();
  });

  it("still edits and exports a recording ffmpeg reads but the player cannot, and says what to install", async () => {
    probed = { durationMs: 9000, width: 1280, height: 720, install: "sudo apt install gstreamer1.0-libav" };
    const backend = mockBackend();
    render(<RecordingEditor />);
    expect(screen.queryByRole("region", { name: "Preview" })).not.toBeInTheDocument();
    fireEvent.error(await previewVideo(OWN));
    expect(await screen.findByRole("region", { name: "Preview" })).toHaveTextContent("sudo apt install gstreamer1.0-libav");
    expect(screen.queryByRole("status", { name: "Preview" })).not.toBeInTheDocument();
    expect(button("Play")).toBeDisabled();
    expect(screen.getByRole("slider", { name: "Trim end" })).toHaveAttribute("aria-valuemax", "9000");
    await press("Export");
    expect((await exportCall(backend)).plan.clips).toEqual([expect.objectContaining({ source: OWN, startMs: 0, endMs: 9000, sourceWidth: 1280, sourceHeight: 720 })]);
  });

  it("treats a recording that plays without a picture as one it cannot play", async () => {
    probed = { durationMs: 9000, width: 1280, height: 720, install: null };
    mockBackend();
    render(<RecordingEditor />);
    const video = await previewVideo(OWN);
    setVideoMetadata(video, 9, 0, 0);
    vi.useFakeTimers();
    fireEvent.canPlay(video);
    act(() => vi.advanceTimersByTime(SIZE_WAIT_MS));
    vi.useRealTimers();
    expect(await screen.findByText("This recording can’t be played here")).toBeInTheDocument();
    setVideoMetadata(video, 9, 1280, 720);
    fireEvent(video, new Event("resize"));
    await waitFor(() => expect(screen.queryByText("This recording can’t be played here")).not.toBeInTheDocument());
  });

  it("waits for a picture whose size comes just after the player says it can play", async () => {
    mockBackend();
    render(<RecordingEditor />);
    const video = await previewVideo(OWN);
    setVideoMetadata(video, 12, 0, 0);
    vi.useFakeTimers();
    fireEvent.loadedMetadata(video);
    fireEvent.canPlay(video);
    setVideoMetadata(video, 12, 800, 1000);
    fireEvent(video, new Event("resize"));
    act(() => vi.advanceTimersByTime(SIZE_WAIT_MS * 2));
    vi.useRealTimers();
    expect(screen.queryByText("This recording can’t be played here")).not.toBeInTheDocument();
    expect(await screen.findByText("Output 800×1000")).toBeInTheDocument();
  });

  it("shows a new caption at once, the only thing selected", async () => {
    mockBackend(JOINED);
    render(<RecordingEditor />);
    await loadSequence();
    await user.click(clipOptions()[0]);
    const track = screen.getByTestId("caption-track");
    placeAt(track, 1000, 26);
    fireEvent.doubleClick(track, { clientX: 200 });
    expect(screen.getByLabelText("Time")).toHaveTextContent("0:02.00 / 0:10.00");
    expect(screen.getByTestId("caption-cue")).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByRole("option", { selected: true })).not.toBeInTheDocument();
    expect(screen.queryByTestId("caption-preview")).not.toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Caption text" }), { target: { value: "Typing" } });
    expect(screen.getByTestId("caption-preview")).toBeInTheDocument();
  });

  it("keeps the playhead where it is when a split or a gap is undone", async () => {
    mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    const time = screen.getByLabelText("Time");
    tap(placeTimeline(120, 26), 60);
    await press("Split");
    tap(placeTimeline(120, 26), 90);
    expect(time).toHaveTextContent("0:09.00 / 0:12.00");
    await press("Undo");
    expect(time).toHaveTextContent("0:09.00 / 0:12.00");
    await press("Redo");
    expect(time).toHaveTextContent("0:09.00 / 0:12.00");
    await user.click(clipOptions()[1]);
    await press("Leave gap");
    tap(placeTimeline(120, 26), 80);
    await press("Undo");
    expect(time).toHaveTextContent("0:08.00 / 0:12.00");
  });

  it("says the recording is loading until it is ready", async () => {
    mockBackend();
    render(<RecordingEditor />);
    expect(await screen.findByRole("status", { name: "Preview" })).toHaveTextContent("Loading recording…");
    await loadVideo();
    expect(screen.queryByRole("status", { name: "Preview" })).not.toBeInTheDocument();
  });

  it("exports a smaller video or a GIF from the menu, and says how long is left", async () => {
    const backend = mockBackend({ version: 1, trim: { startMs: 0, endMs: 6000 } });
    render(<RecordingEditor />);
    await loadVideo();
    const now = vi.spyOn(performance, "now");
    await press("Export size and format");
    await user.click(screen.getByRole("menuitem", { name: /GIF.*640/ }));
    const { plan } = await exportCall(backend);
    expect(plan).toMatchObject({ format: "gif", width: 640, height: 360 });
    now.mockReturnValue(1000);
    await act(() => emit("recording-export-progress", { stage: "frames", done: 10, total: 100 }));
    now.mockReturnValue(11_000);
    await act(() => emit("recording-export-progress", { stage: "frames", done: 60, total: 100 }));
    expect(screen.getByRole("status")).toHaveTextContent("Exporting… 60%");
    expect(screen.getByText("About 10 s left")).toBeInTheDocument();
    await act(async () => backend.exported?.resolve("/shots/recordings/clip (edited).gif"));
    expect(screen.getByRole("status")).toHaveTextContent("Exported clip (edited).gif");
  });

  it("puts the recording on a backdrop, undoably with the keys, and shapes it 9:16", async () => {
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    const stage = screen.getByTestId("recording-stage");
    const sunset = { version: 1, backdrop: expect.objectContaining({ fill: "sunset" }) };
    await press("Backdrop");
    await press("Sunset gradient");
    await waitFor(() => expect(lastSaved(backend)).toEqual(sunset));

    undoKeys();
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    expect(stage).not.toHaveAttribute("data-framed");

    fireEvent.keyDown(document.body, { key: "Z", ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(lastSaved(backend)).toEqual(sunset));
    expect(stage).toHaveAttribute("data-framed", "true");

    fireEvent.keyDown(document.body, { key: "z", metaKey: true });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    fireEvent.keyDown(document.body, { key: "y", ctrlKey: true });
    await waitFor(() => expect(lastSaved(backend)).toEqual(sunset));

    await press("9:16");
    expect(screen.getByText("Output 1080×1920")).toBeInTheDocument();
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, backdrop: expect.objectContaining({ fill: "sunset", aspect: "9:16" }) }));
  });

  it("leaves the docked Backdrop panel where the side panel puts it", async () => {
    mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    expect(screen.getByRole("dialog", { name: "Backdrop" })).not.toHaveAttribute("style");
  });

  it.each(["Backdrop", "Captions"])("keeps the %s panel beside the preview until Esc, Close or its button closes it", async (name) => {
    mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    const opener = button(name);
    await user.click(opener);
    const panel = screen.getByRole("dialog", { name });
    fireEvent.pointerDown(document.body);
    expect(panel).toBeInTheDocument();
    expect(opener).toHaveAttribute("aria-expanded", "true");
    fireEvent.keyDown(panel, { key: "Escape" });
    expect(panel).not.toBeInTheDocument();
    await user.click(opener);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name })).not.toBeInTheDocument();
    await user.click(opener);
    await press("Close");
    expect(screen.queryByRole("dialog", { name })).not.toBeInTheDocument();
    await user.click(opener);
    await user.click(opener);
    expect(screen.queryByRole("dialog", { name })).not.toBeInTheDocument();
  });

  it.each(["zoom-segment", "caption-cue"])("closes the panel with Esc from a focused %s, then deselects it", async (id) => {
    mockBackend({ version: CAPTIONS_VERSION, zooms: [AREA_ZOOM], captions: { burnIn: true, cues: [{ id: "q", startMs: 5000, endMs: 7000, text: "Hello" }] } } as unknown as Value);
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    const item = screen.getByTestId(id);
    tap(item, 0);
    expect(item).toHaveAttribute("aria-pressed", "true");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Backdrop" })).not.toBeInTheDocument();
    expect(item).toHaveAttribute("aria-pressed", "true");
    await user.keyboard("{Escape}");
    expect(item).toHaveAttribute("aria-pressed", "false");
  });

  it("shows one side panel at a time", async () => {
    mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    for (const [name, title] of [["Backdrop", "Backdrop"], ["Captions", "Captions"], ["Suggest edits", "Suggested edits"], ["Recording", "Add a recording"]]) {
      await press(name);
      expect(screen.getAllByRole("complementary")).toEqual([screen.getByRole("complementary", { name: title })]);
    }
  });

  it("saves a custom backdrop colour on a click outside the panel, and undoes it", async () => {
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    await press("Custom gradient");
    const colour = screen.getByLabelText("Gradient start colour");
    const before = (colour as HTMLInputElement).value;
    act(() => colour.focus());
    fireEvent.change(colour, { target: { value: "#123456" } });
    fireEvent.pointerDown(document.body);
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ backdrop: { gradient: { from: "#123456" } } }));
    expect(saved(backend)).toHaveLength(2);
    await press("Undo");
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ backdrop: { gradient: { from: before } } }));
    expect(screen.getByLabelText("Gradient start colour")).toHaveValue(before);
    fireEvent.change(screen.getByLabelText("Gradient start colour"), { target: { value: "#654321" } });
    fireEvent.keyDown(screen.getByRole("dialog", { name: "Backdrop" }), { key: "Escape" });
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ backdrop: { gradient: { from: "#654321" } } }));
  });

  it.each([
    ["the window closes", () => emit("tauri://close-requested")],
    ["the page is put away", () => Promise.resolve(void fireEvent(window, new Event("pagehide")))],
  ])("saves a custom backdrop colour still open when %s", async (_, leave) => {
    mockWindows("recording-1");
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    await press("Custom gradient");
    const colour = screen.getByLabelText("Gradient start colour");
    act(() => colour.focus());
    fireEvent.change(colour, { target: { value: "#123456" } });
    await act(leave);
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ backdrop: { gradient: { from: "#123456" } } }));
  });

  it("saves the backdrop as a preset beside those saved meanwhile, and says when it cannot", async () => {
    const backdrop = { fill: "ocean", padding: 64, radius: 36, shadow: true };
    const names = (backend: Backend) => backend.calls.filter(({ cmd }) => cmd === "set_backdrop_presets").map(({ payload }) => (payload as { presets: { name: string }[] }).presets.map((preset) => preset.name));
    const backend = mockBackend({ version: 1, backdrop: { ...backdrop, fill: "sunset", radiusUnit: "pt" } });
    render(<RecordingEditor />);
    await loadVideo();
    storedPresets = [{ id: "p1", name: "Docs", backdrop }];
    await press("Backdrop");
    expect(await screen.findByRole("button", { name: "Docs" })).toBeInTheDocument();
    storedPresets = [...storedPresets, { id: "p2", name: "Blog", backdrop: { ...backdrop, padding: 32 } }];
    await press("Save as preset");
    await waitFor(() => expect(names(backend)).toEqual([["Docs", "Blog", expect.any(String)]]));

    refused = { set_backdrop_presets: "settings.json is locked" };
    await press("Delete preset");
    expect(await screen.findByText("Could not save presets: settings.json is locked")).toBeInTheDocument();
  });

  it("says when a preset's image could not be kept, and saves no preset", async () => {
    refused = { save_backdrop_preset_image: "the image is gone" };
    const backend = mockBackend({ version: 1, backdrop: { fill: "image", image: "/pictures/wall.png", padding: 64, radius: 36, radiusUnit: "pt", shadow: true } });
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    await press("Save as preset");
    expect(await screen.findByText("Could not save the preset: the image is gone")).toBeInTheDocument();
    expect(backend.calls.some(({ cmd }) => cmd === "set_backdrop_presets")).toBe(false);
  });

  const WALL = { fill: "image", image: "/pictures/wall.png", padding: 64, radius: 36, radiusUnit: "pt", shadow: true };
  const slide = (name: string, value: string) => fireEvent.change(screen.getByRole("slider", { name }), { target: { value } });

  it("keeps a backdrop change made while its preset's image is copied", async () => {
    let copied: (path: string) => void = () => undefined;
    presetImage = () => new Promise((resolve) => (copied = resolve));
    const backend = mockBackend({ version: 1, backdrop: WALL });
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    await press("Save as preset");
    slide("Padding", "120");
    await act(async () => copied("/presets/wall.png"));
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ backdrop: { image: "/presets/wall.png", padding: 120 } }));
    await press("Undo");
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ backdrop: { image: "/pictures/wall.png", padding: 120 } }));
  });

  it("leaves a fill chosen while a preset's image is copied", async () => {
    let copied: (path: string) => void = () => undefined;
    presetImage = () => new Promise((resolve) => (copied = resolve));
    const backend = mockBackend({ version: 1, backdrop: WALL });
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    await press("Save as preset");
    await press("Sunset gradient");
    await act(async () => copied("/presets/wall.png"));
    await waitFor(() => expect(backend.calls.some(({ cmd }) => cmd === "set_backdrop_presets")).toBe(true));
    expect(lastSaved(backend)).toMatchObject({ backdrop: { fill: "sunset" } });
  });

  it("keeps a backdrop change made while a picture is chosen", async () => {
    let choose: (path: string) => void = () => undefined;
    picked = new Promise((resolve) => (choose = resolve));
    const backend = mockBackend({ version: 1, backdrop: { ...WALL, fill: "ocean" } });
    render(<RecordingEditor />);
    await loadVideo();
    await press("Backdrop");
    await press("Image");
    slide("Padding", "120");
    await act(async () => choose("/pictures/sea.png"));
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ backdrop: { fill: "image", image: "/pictures/sea.png", padding: 120 } }));
  });

  describe("exporting a Blurred capture backdrop", () => {
    const BLURRED = { ...WALL, fill: "blur" };

    async function openUnplayable() {
      probed = { durationMs: 9000, width: 1280, height: 720, install: null };
      stubCanvas([[1], [2]]);
      const drawImage = vi.fn();
      (document.createElement("canvas").getContext("2d") as unknown as { drawImage: typeof drawImage }).drawImage = drawImage;
      const backend = mockBackend({ version: 1, trim: { startMs: 2000, endMs: 8000 }, backdrop: BLURRED });
      render(<RecordingEditor />);
      fireEvent.error(await previewVideo(OWN));
      await screen.findByText("This recording can’t be played here");
      fireEvent.keyDown(document.body, { key: "ArrowRight", shiftKey: true });
      return { backend, drawImage };
    }

    it("takes the frame from ffmpeg when the player cannot show the recording", async () => {
      const bitmap = { width: 640, height: 360 };
      vi.stubGlobal("createImageBitmap", vi.fn(() => Promise.resolve(bitmap)));
      const { backend, drawImage } = await openUnplayable();
      drawImage.mockClear();
      await press("Export");
      await exportCall(backend);
      expect(backend.calls.filter(({ cmd }) => cmd === "recording_frame").map(({ payload }) => payload)).toEqual([{ fileName: OWN, atMs: 3000 }]);
      expect(drawImage).toHaveBeenCalledWith(bitmap, ...Array.from({ length: 8 }, () => expect.any(Number)));
    });

    it("says so, and exports nothing, when ffmpeg cannot read the frame", async () => {
      frame = () => Promise.reject("ffmpeg cannot read it");
      const { backend } = await openUnplayable();
      await press("Export");
      await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Export failed: could not read the picture for the blurred backdrop: ffmpeg cannot read it"));
      expect(backend.calls.some(({ cmd }) => cmd === "recording_export")).toBe(false);
    });

    it("uses the player's own frame when it has one", async () => {
      stubCanvas([[1], [2]]);
      const backend = mockBackend({ version: 1, backdrop: BLURRED });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Export");
      await exportCall(backend);
      expect(backend.calls.some(({ cmd }) => cmd === "recording_frame")).toBe(false);
    });
  });

  it("never writes over edits it cannot read", async () => {
    const backend = mockBackend({ version: 99 });
    render(<RecordingEditor />);
    await loadVideo();
    expect(screen.getByRole("status")).toHaveTextContent("cannot be read");
    const end = screen.getByRole("slider", { name: "Trim end" });
    fireEvent.keyDown(end, { key: "ArrowLeft" });
    fireEvent.keyUp(end, { key: "ArrowLeft" });
    expect(screen.getByText("Clip 0:11.9")).toBeInTheDocument();
    expect(saved(backend)).toEqual([]);
  });

  it("exports the trimmed recording alone when there is no backdrop", async () => {
    const backend = mockBackend({ version: 1, trim: { startMs: 1500, endMs: 6000 } });
    render(<RecordingEditor />);
    await loadVideo();
    await press("Export");
    const { plan, body } = await exportCall(backend);
    expect(plan).toEqual({
      clips: [{ source: OWN, startMs: 1500, endMs: 6000, sourceWidth: 1920, sourceHeight: 1080, x: 0, y: 0, width: 1920, height: 1080, zooms: [] }],
      width: 1920,
      height: 1080,
      x: 0,
      y: 0,
      videoWidth: 1920,
      videoHeight: 1080,
      backdropBytes: 0,
      removeNoise: false,
    });
    expect(body).toEqual([]);

    await emit("recording-export-progress", { stage: "frames", done: 135, total: 270 });
    await waitFor(() => expect(screen.getByRole("progressbar", { name: "Export progress" })).toHaveAttribute("aria-valuenow", "47"));
    expect(screen.getByRole("status")).toHaveTextContent("Exporting… 47%");
    expect(button("Exporting…")).toBeDisabled();

    backend.exported?.resolve("/shots/recordings/Grab-it 2026-03-07 09-05-01 (edited).mp4");
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Exported Grab-it 2026-03-07 09-05-01 (edited).mp4"));
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
  });

  it("opens with the saved trim and backdrop, and exports the backdrop and then the mask", async () => {
    stubCanvas([
      [1, 2, 3],
      [9, 9],
    ]);
    const backend = mockBackend({
      version: 1,
      trim: { startMs: 2000, endMs: 9500 },
      backdrop: { fill: "ocean", padding: 64, radius: 36, radiusUnit: "pt", shadow: true, aspect: "9:16" },
    });
    render(<RecordingEditor />);
    await loadVideo();
    expect(screen.getByRole("slider", { name: "Trim start" })).toHaveAttribute("aria-valuenow", "2000");
    expect(screen.getByRole("slider", { name: "Trim end" })).toHaveAttribute("aria-valuenow", "9500");
    expect(screen.getByText("Clip 0:07.5")).toBeInTheDocument();
    expect(screen.getByText("Output 1080×1920")).toBeInTheDocument();
    await press("Export");
    const { plan, body } = await exportCall(backend);
    expect(plan).toEqual({
      clips: [{ source: OWN, startMs: 2000, endMs: 9500, sourceWidth: 1920, sourceHeight: 1080, x: 0, y: 0, width: 1012, height: 570, zooms: [] }],
      width: 1080,
      height: 1920,
      x: 34,
      y: 676,
      videoWidth: 1012,
      videoHeight: 570,
      backdropBytes: 3,
      removeNoise: false,
    });
    expect(body).toEqual([1, 2, 3, 9, 9]);
  });

  it("cancels an export, or says it could not, then exports again and says why that failed", async () => {
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    const status = () => screen.getByRole("status");
    await press("Export");
    await exportCall(backend);
    refused = { recording_export_cancel: "ffmpeg is not answering" };
    await act(() => emit("recording-export-progress", { stage: "frames", done: 0, total: 100 }));
    await press("Cancel");
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not cancel export: ffmpeg is not answering");
    refused = {};
    await press("Cancel");
    expect(button("Cancelling…")).toBeDisabled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(backend.calls.filter(({ cmd }) => cmd === "recording_export_cancel")).toHaveLength(2);
    backend.exported?.reject("Export cancelled");
    await waitFor(() => expect(status()).toHaveTextContent(/^Export cancelled$/));
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();

    backend.exported = undefined;
    await press("Export");
    await waitFor(() => expect(backend.exported).toBeDefined());
    expect(button("Cancel")).toBeInTheDocument();
    backend.exported!.reject("ffmpeg is not ready yet");
    await waitFor(() => expect(status()).toHaveTextContent("Export failed: ffmpeg is not ready yet"));
    expect(button("Export")).toBeEnabled();
  });

  it("on Linux plays the file itself", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)");
    mockBackend();
    render(<RecordingEditor />);
    const video = await loadVideo();
    expect(video.getAttribute("src")).toBe(`file://${PATH.split("/").map(encodeURIComponent).join("/")}`);
    expect(video).not.toHaveAttribute("crossorigin");
  });

  it("adds an area zoom at the playhead and picks its area on the preview, with the pointer or the arrow keys", async () => {
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    await press("Zoom");
    const added = { id: expect.any(String), startMs: 0, endMs: 2000, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } };
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [added] }));
    expect(screen.getByRole("button", { name: /^Area zoom 2×, 0:00.0 to 0:02.0/ })).toBeInTheDocument();
    const picker = screen.getByTestId("zoom-picker");
    placeAt(picker, 400, 200);
    fireEvent.pointerDown(picker, { clientX: 390, clientY: 20 });
    fireEvent.pointerUp(picker, { clientX: 390, clientY: 20 });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...added, focus: { kind: "area", x: 0.75, y: 0.25 } }] }));
    expect(screen.getByTestId("zoom-area")).toHaveStyle({ left: "50%", top: "0%", width: "50%", height: "50%" });
    fireEvent.keyDown(picker, { key: "ArrowLeft", shiftKey: true });
    expect(screen.getByTestId("zoom-area")).toHaveStyle({ left: "40%", top: "0%" });
    fireEvent.keyDown(picker, { key: "ArrowDown" });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...added, focus: { kind: "area", x: 0.65, y: 0.26 } }] }));
    for (let i = 0; i < 3; i++) fireEvent.keyDown(picker, { key: "ArrowRight", shiftKey: true });
    fireEvent.keyDown(picker, { key: "ArrowUp", shiftKey: true });
    expect(screen.getByTestId("zoom-area")).toHaveStyle({ left: "50%", top: "0%" });
  });

  it("moves, resizes, scales and deletes a zoom on the timeline", async () => {
    const backend = mockBackend({ version: 1, zooms: [AREA_ZOOM] });
    render(<RecordingEditor />);
    await loadVideo();
    placeAt(screen.getByTestId("zoom-track"), 120, 26);
    const segment = screen.getByTestId("zoom-segment");
    drag(segment, 25, 45);
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...AREA_ZOOM, startMs: 4000, endMs: 6000 }] }));

    const end = screen.getByTestId("zoom-edge-end");
    drag(end, 60, 90);
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...AREA_ZOOM, startMs: 4000, endMs: 9000 }] }));

    fireEvent.keyDown(segment, { key: "ArrowLeft", shiftKey: true });
    fireEvent.keyDown(segment, { key: "ArrowRight" });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...AREA_ZOOM, startMs: 3100, endMs: 8100 }] }));
    const count = saved(backend).length;
    const scale = screen.getByRole("slider", { name: "Zoom scale" });
    fireEvent.change(scale, { target: { value: "3" } });
    expect(screen.getByText("3×", { selector: "output" })).toBeInTheDocument();
    expect(saved(backend)).toHaveLength(count);
    fireEvent.pointerUp(scale);
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...AREA_ZOOM, startMs: 3100, endMs: 8100, scale: 3 }] }));
    expect(button("Follow cursor")).toHaveAttribute("title", "This recording has no pointer track");
    expect(button("Follow cursor")).toBeDisabled();

    fireEvent.keyDown(segment, { key: "Escape" });
    expect(screen.queryByRole("slider", { name: "Zoom scale" })).not.toBeInTheDocument();
    fireEvent.keyDown(segment, { key: "Delete" });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    expect(screen.queryByTestId("zoom-segment")).not.toBeInTheDocument();
  });

  it("adds a zoom where the row is double-clicked, or says there is no room", async () => {
    const next = { ...AREA_ZOOM, id: "z2", startMs: 4300, endMs: 6000 };
    const backend = mockBackend({ version: 1, zooms: [AREA_ZOOM, next] });
    render(<RecordingEditor />);
    await loadVideo();
    const track = screen.getByTestId("zoom-track");
    placeAt(track, 120, 26);
    fireEvent.doubleClick(track, { clientX: 41 });
    expect(screen.getByText("There is no room for a zoom there.")).toBeInTheDocument();
    expect(saved(backend)).toEqual([]);
    fireEvent.doubleClick(track, { clientX: 80 });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [AREA_ZOOM, next, expect.objectContaining({ startMs: 8000, endMs: 10_000 })] }));
    expect(screen.queryByText("There is no room for a zoom there.")).not.toBeInTheDocument();
  });

  it("follows the cursor only when the recording has a pointer track", async () => {
    const backend = mockBackend({ version: 1, zooms: [AREA_ZOOM] }, { fps: 60, points: [[0.2, 0.3]] });
    render(<RecordingEditor />);
    await loadVideo();
    tap(screen.getByTestId("zoom-segment"), 0);
    await press("Follow cursor");
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...AREA_ZOOM, focus: { kind: "cursor" } }] }));
    expect(screen.queryByTestId("zoom-picker")).not.toBeInTheDocument();
    await press("Area");
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [{ ...AREA_ZOOM, focus: { kind: "area", x: 0.25, y: 0.3 } }] }));
  });

  it.each([
    { source: undefined, name: OWN, at: 80, follows: true },
    { source: OTHER, name: OTHER, at: 10, follows: false },
  ])("offers Follow cursor for the recording the zoom sits on, $name, wherever the playhead is", async ({ source, at, follows }) => {
    mockBackend({ ...JOINED, zooms: [{ ...AREA_ZOOM, source }] } as unknown as Value, { fps: 60, points: [[0.2, 0.3]] });
    render(<RecordingEditor />);
    await loadSequence();
    tap(screen.getByTestId("zoom-segment"), 0);
    seekTo(at, 100);
    tap(screen.getByTestId("zoom-segment"), 0);
    expect((button("Follow cursor") as HTMLButtonElement).disabled).toBe(!follows);
  });

  it("keeps the labels of a clip, a zoom and a caption in view when the timeline is zoomed in", async () => {
    mockBackend({
      version: CAPTIONS_VERSION,
      zooms: [{ ...AREA_ZOOM, startMs: 0, endMs: 12_000 }],
      captions: { burnIn: true, cues: [{ id: "q", startMs: 0, endMs: 12_000, text: "Hello" }] },
    } as unknown as Value);
    render(<RecordingEditor />);
    await loadVideo();
    const scroller = layOutTimeline();
    await press("Zoom in");
    await press("Zoom in");
    scroller.scrollLeft = 150;
    fireEvent.scroll(scroller);
    const name = screen.getByTestId("trim-strip").querySelector(".clip-name") as HTMLElement;
    await waitFor(() => expect(parseFloat(name.style.left)).toBeGreaterThan(100));
    for (const id of ["zoom-segment", "caption-cue"]) {
      const label = screen.getByTestId(id).querySelector(".zoom-segment-label") as HTMLElement;
      expect(parseFloat(label.style.marginLeft), id).toBeGreaterThan(100);
      expect(parseFloat(label.style.marginRight), id).toBeGreaterThan(100);
    }
  });

  it("shows a new caption's text on its cue while it is typed", async () => {
    mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    const track = screen.getByTestId("caption-track");
    placeAt(track, 1000, 26);
    fireEvent.doubleClick(track, { clientX: 200 });
    const cue = screen.getByTestId("caption-cue");
    expect(cue).toHaveTextContent("…");
    expect(cue).toHaveAccessibleName(/Empty caption/);
    fireEvent.change(screen.getByRole("textbox", { name: "Caption text" }), { target: { value: "Typing" } });
    expect(cue).toHaveTextContent("Typing");
  });

  it("pauses at a caption added while playing", async () => {
    const { pause } = fakePlayback();
    mockBackend();
    render(<RecordingEditor />);
    const video = await loadVideo();
    await press("Play");
    fireEvent.play(video);
    pause.mockClear();
    const track = screen.getByTestId("caption-track");
    placeAt(track, 120, 26);
    fireEvent.doubleClick(track, { clientX: 50 });
    expect(pause).toHaveBeenCalled();
    fireEvent.pause(video);
    expect(button("Play")).toBeInTheDocument();
    expect(screen.getByLabelText("Time")).toHaveTextContent("0:05.00 /");
    expect(screen.getByRole("textbox", { name: "Caption text" })).toHaveFocus();
  });

  it("marks every selected clip on Video 1", async () => {
    mockBackend(JOINED);
    render(<RecordingEditor />);
    await loadSequence();
    tap(clipOptions()[0], 0);
    fireEvent.pointerDown(clipOptions()[1], { clientX: 0, shiftKey: true });
    fireEvent.pointerUp(clipOptions()[1], { clientX: 0, shiftKey: true });
    expect(clipOptions().map((clip) => clip.getAttribute("aria-selected"))).toEqual(["true", "true"]);
  });

  it("shows the zoom in the preview at its time", async () => {
    mockBackend({ version: 1, zooms: [AREA_ZOOM] });
    render(<RecordingEditor />);
    const video = await loadVideo();
    expect(video.style.transform).toBe("none");
    playTo(video, 3);
    fireEvent.timeUpdate(video);
    await waitFor(() => expect(video.style.transform).toContain("scale(2)"));
  });

  it("saves a trim when its handle is let go, and undoes and redoes it from the top bar", async () => {
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    const undoButton = button("Undo");
    const redoButton = button("Redo");
    expect(undoButton).toBeDisabled();
    expect(redoButton).toBeDisabled();

    const start = screen.getByRole("slider", { name: "Trim start" });
    fireEvent.keyDown(start, { key: "ArrowRight", shiftKey: true });
    expect(screen.getByText("Clip 0:11.0")).toBeInTheDocument();
    expect(saved(backend)).toEqual([]);
    fireEvent.keyUp(start, { key: "ArrowRight" });
    await waitFor(() => expect(saved(backend)).toEqual([{ version: 1, trim: { startMs: 1000, endMs: 12_000 } }]));
    await screen.findByText("Edits saved");
    expect(undoButton).toBeEnabled();

    await user.click(undoButton);
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    expect(start).toHaveAttribute("aria-valuenow", "0");
    expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
    expect(undoButton).toBeDisabled();
    expect(redoButton).toBeEnabled();

    await user.click(redoButton);
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, trim: { startMs: 1000, endMs: 12_000 } }));
    expect(start).toHaveAttribute("aria-valuenow", "1000");
    expect(redoButton).toBeDisabled();
    expect(saved(backend)).toHaveLength(3);

    fireEvent.keyDown(start, { key: "Home" });
    fireEvent.keyUp(start, { key: "Home" });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    const end = screen.getByRole("slider", { name: "Trim end" });
    fireEvent.keyDown(end, { key: "Home" });
    expect(end).toHaveAttribute("aria-valuenow", "500");
    fireEvent.keyDown(end, { key: "End" });
    expect(end).toHaveAttribute("aria-valuenow", "12000");
  });

  it("keeps the saved trim when a track, or a recording to add, is used before the recording has loaded", async () => {
    const backend = mockBackend({ version: 1, trim: { startMs: 1000, endMs: 5000 } }, null, ["mixed"]);
    picked = OTHER_PATH;
    render(<RecordingEditor />);
    await waitFor(() => expect(button("Recording")).toBeEnabled());
    expect(button("Mute Audio 1")).toBeDisabled();
    expect(button("Lock Video 1")).toBeDisabled();
    await user.dblClick(screen.getByText("Audio 1"));
    expect(screen.queryByRole("textbox", { name: "Rename Audio 1" })).not.toBeInTheDocument();
    await user.click(screen.getByText("Audio 1"));
    expect(screen.getByRole("slider", { name: "Audio 1 volume" })).toBeDisabled();
    await addRecording();
    expect(await screen.findByRole("alert")).toHaveTextContent("The recording is still loading");
    expect(saved(backend)).toEqual([]);
    await user.click(screen.getByText("Audio 1"));

    await loadVideo();
    await press("Mute Audio 1");
    await waitFor(() => expect(savedTracks(backend)[0].clips).toMatchObject([{ startMs: 1000, endMs: 5000 }]));
  });

  it("stops each trim handle half a second from the other, which stays where it is", async () => {
    const backend = mockBackend({ version: 1, trim: { startMs: 1000, endMs: 5000 } });
    render(<RecordingEditor />);
    await loadVideo();
    placeTimeline(120, 26);
    drag(screen.getByRole("slider", { name: "Trim start" }), 10, 72);
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, trim: { startMs: 4500, endMs: 5000 } }));
    drag(screen.getByRole("slider", { name: "Trim end" }), 50, 10);
    expect(screen.getByRole("slider", { name: "Trim end" })).toHaveAttribute("aria-valuenow", "5000");
    expect(saved(backend)).toHaveLength(1);
  });

  it("keeps a clip when its trim start is dragged past the end and longer sound is linked to it", async () => {
    const backend = mockBackend(withTracks([{ id: "a", source: OWN, startMs: 0, endMs: 5000, link: "L" }], [{ id: "s", source: OWN, startMs: 0, endMs: 12_000, atMs: 0, link: "L" }]));
    render(<RecordingEditor />);
    await loadVideo();
    placeTimeline(120, 26);
    drag(screen.getByRole("slider", { name: "Trim start" }), 0, 80);
    await waitFor(() => expect(savedTracks(backend)[0].clips).toMatchObject([{ startMs: 4500, endMs: 5000 }]));
  });

  it("refuses an edit made while an export runs, and says why", async () => {
    const edits = { version: CAPTIONS_VERSION, clips: JOINED.clips, zooms: [AREA_ZOOM], captions: { burnIn: true, cues: [{ id: "q", startMs: 2000, endMs: 4000, text: "Hello" }] } } as unknown as Value;
    const backend = mockBackend(edits);
    render(<RecordingEditor />);
    await loadSequence();
    await showVideo(OTHER);
    placeAt(screen.getByTestId("zoom-track"), 100, 26);
    placeAt(screen.getByTestId("caption-track"), 100, 26);
    placeAt(screen.getByRole("listbox", { name: "Clips" }), 100, 26);
    await press("Export");
    await exportCall(backend);
    const refusal = "Wait for the export to finish before editing.";
    const zoomBefore = screen.getByTestId("zoom-segment").style.left;
    drag(screen.getByTestId("zoom-segment"), 15, 25);
    expect(await screen.findByRole("alert")).toHaveTextContent(refusal);
    expect(screen.getByTestId("zoom-segment").style.left).toBe(zoomBefore);
    drag(screen.getByTestId("caption-cue"), 15, 25);
    drag(clipOptions()[0], 10, 90);
    fireEvent.keyDown(screen.getByTestId("caption-cue"), { key: "Delete" });
    await press("Mute Audio 1");
    expect(screen.getByRole("alert")).toHaveTextContent(refusal);
    expect(saved(backend)).toEqual([]);
    await act(async () => backend.exported?.resolve("/shots/recordings/out.mp4"));
    await press("Mute Audio 1");
    await waitFor(() => expect(saved(backend)).toHaveLength(1));
  });

  it("refuses an edit made while an export runs, and says why", async () => {
    const edits = { version: CAPTIONS_VERSION, clips: JOINED.clips, zooms: [AREA_ZOOM], captions: { burnIn: true, cues: [{ id: "q", startMs: 2000, endMs: 4000, text: "Hello" }] } } as unknown as Value;
    const backend = mockBackend(edits);
    render(<RecordingEditor />);
    await loadSequence();
    await showVideo(OTHER);
    placeAt(screen.getByTestId("zoom-track"), 100, 26);
    placeAt(screen.getByTestId("caption-track"), 100, 26);
    placeAt(screen.getByRole("listbox", { name: "Clips" }), 100, 26);
    await press("Export");
    await exportCall(backend);
    const refusal = "Wait for the export to finish before editing.";
    const zoomBefore = screen.getByTestId("zoom-segment").style.left;
    drag(screen.getByTestId("zoom-segment"), 15, 25);
    expect(await screen.findByRole("alert")).toHaveTextContent(refusal);
    expect(screen.getByTestId("zoom-segment").style.left).toBe(zoomBefore);
    drag(screen.getByTestId("caption-cue"), 15, 25);
    drag(clipOptions()[0], 10, 90);
    fireEvent.keyDown(screen.getByTestId("caption-cue"), { key: "Delete" });
    await press("Mute Audio 1");
    expect(screen.getByRole("alert")).toHaveTextContent(refusal);
    expect(saved(backend)).toEqual([]);
    await act(async () => backend.exported?.resolve("/shots/recordings/out.mp4"));
    await press("Mute Audio 1");
    await waitFor(() => expect(saved(backend)).toHaveLength(1));
  });

  it("says when an edit could not be saved, and saves the next", async () => {
    refused = { recording_save_edits: "No space left on device" };
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    await press("Zoom");
    expect(await screen.findByText("Could not save edits")).toBeInTheDocument();
    expect(screen.getByTestId("zoom-segment")).toBeInTheDocument();
    refused = {};
    await user.click(button("Delete zoom"));
    expect(await screen.findByText("Edits saved")).toBeInTheDocument();
    expect(lastSaved(backend)).toEqual({ version: 1 });
  });

  it("stays open once when the edits could not be saved, then discards them on a second close", async () => {
    mockWindows("recording-1");
    refused = { recording_save_edits: "No space left on device" };
    const backend = mockBackend();
    const closed = () => backend.calls.some(({ cmd }) => cmd === "plugin:window|destroy");
    render(<RecordingEditor />);
    await loadVideo();
    await press("Zoom");
    expect(await screen.findByText("Could not save edits")).toBeInTheDocument();
    await act(() => emit("tauri://close-requested"));
    expect(await screen.findByText("Could not save your edits. Close again to discard them.")).toBeInTheDocument();
    expect(closed()).toBe(false);
    await press("Delete zoom");
    await act(() => emit("tauri://close-requested"));
    expect(await screen.findByText("Could not save your edits. Close again to discard them.")).toBeInTheDocument();
    expect(closed()).toBe(false);
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(closed()).toBe(true));
  });

  it("saves the edits on closing when an earlier save failed", async () => {
    mockWindows("recording-1");
    refused = { recording_save_edits: "No space left on device" };
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    await press("Zoom");
    expect(await screen.findByText("Could not save edits")).toBeInTheDocument();
    refused = {};
    await act(() => emit("tauri://close-requested"));
    await waitFor(() => expect(backend.calls.some(({ cmd }) => cmd === "plugin:window|destroy")).toBe(true));
    expect(saved(backend)).toHaveLength(2);
    expect(saved(backend)[1]).toEqual(saved(backend)[0]);
  });

  it("undoes adding a zoom and drops the redo on a new edit", async () => {
    const backend = mockBackend({ version: 1, zooms: [AREA_ZOOM] });
    render(<RecordingEditor />);
    await loadVideo();
    await press("Zoom");
    const added = { id: expect.any(String), startMs: 0, endMs: 2000, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } };
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [added, AREA_ZOOM] }));
    expect(screen.getAllByTestId("zoom-segment")).toHaveLength(2);

    undoKeys();
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [AREA_ZOOM] }));
    expect(screen.getAllByTestId("zoom-segment")).toHaveLength(1);
    expect(button("Undo")).toBeDisabled();

    fireEvent.keyDown(screen.getByTestId("zoom-segment"), { key: "Delete" });
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    expect(button("Redo")).toBeDisabled();
    await press("Undo");
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, zooms: [AREA_ZOOM] }));
  });

  it("splits the recording at the playhead with S and the Split button, one undo step each", async () => {
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    const track = placeTimeline(120, 26);
    tap(track, 3);
    expect(button("Split")).toBeDisabled();
    fireEvent.keyDown(document.body, { key: "s" });
    expect(saved(backend)).toEqual([]);

    tap(track, 60);
    expect(button("Split")).toBeEnabled();
    fireEvent.keyDown(document.body, { key: "s" });
    await waitFor(() =>
      expect(lastSaved(backend)).toEqual({
        version: 2,
        clips: [
          { id: "own", source: OWN, startMs: 0, endMs: 6000 },
          { id: expect.any(String), source: OWN, startMs: 6000, endMs: 12_000 },
        ],
      }),
    );
    expect(clipOptions()).toHaveLength(2);
    expect(screen.getByLabelText("Time")).toHaveTextContent("0:06.00 / 0:12.00");

    const joinedTrack = placeTimeline(120, 26);
    tap(joinedTrack, 90);
    await press("Split");
    await waitFor(() => expect(clipOptions()).toHaveLength(3));
    expect(saved(backend)).toHaveLength(2);

    await press("Undo");
    await waitFor(() => expect(clipOptions()).toHaveLength(2));
    await press("Undo");
    await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    expect(button("Undo")).toBeDisabled();
  });

  describe("playing", () => {
    const space = (target: Element = document.body) => fireEvent.keyDown(target, { key: " " });

    it("plays the kept stretch with Space, stops at its end, and starts over from its start", async () => {
      const { play } = fakePlayback();
      const runFrames = holdFrames();
      mockBackend({ version: 1, trim: { startMs: 2000, endMs: 9000 } });
      render(<RecordingEditor />);
      const video = await loadVideo();
      space();
      expect(play).toHaveBeenCalledTimes(1);
      fireEvent.play(video);
      const time = screen.getByLabelText("Time");
      playTo(video, 5);
      runFrames();
      expect(time).toHaveTextContent("0:03.00 / 0:07.00");
      expect(button("Pause")).toBeInTheDocument();
      playTo(video, 9.02);
      runFrames();
      fireEvent.pause(video);
      expect(video.currentTime).toBe(9);
      expect(time).toHaveTextContent("0:07.00 / 0:07.00");
      expect(button("Play")).toBeInTheDocument();

      space();
      expect(video.currentTime).toBe(2);
      expect(play).toHaveBeenCalledTimes(2);
      fireEvent.play(video);
      space();
      expect(button("Play")).toBeInTheDocument();
      expect(play).toHaveBeenCalledTimes(2);
    });

    it("leaves Space and the undo keys to a text field", async () => {
      const { play } = fakePlayback();
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [{ id: "q", startMs: 2000, endMs: 4000, text: "Hello" }] } });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Zoom");
      await waitFor(() => expect(saved(backend)).toHaveLength(1));
      tap(screen.getByTestId("caption-cue"), 0);
      const field = screen.getByRole("textbox", { name: "Caption text" });
      space(field);
      fireEvent.keyDown(field, { key: "z", ctrlKey: true });
      expect(play).not.toHaveBeenCalled();
      expect(saved(backend)).toHaveLength(1);
    });

    it("plays and pauses with Space after any click, without pressing what was clicked", async () => {
      const { play } = fakePlayback();
      mockBackend({ ...JOINED, zooms: [AREA_ZOOM] } as unknown as Value);
      render(<RecordingEditor />);
      const video = await loadSequence();
      await user.click(screen.getByTestId("zoom-segment"));
      const count = () => play.mock.calls.length;
      const toggles = async (name: string, element: HTMLElement) => {
        await user.click(element);
        const checked = element instanceof HTMLInputElement ? element.checked : element.getAttribute("aria-pressed");
        const before = count();
        await user.keyboard(" ");
        expect(count(), name).toBe(before + 1);
        expect(element instanceof HTMLInputElement ? element.checked : element.getAttribute("aria-pressed"), name).toBe(checked);
        fireEvent.play(video);
        await user.keyboard(" ");
        expect(count(), name).toBe(before + 1);
        fireEvent.pause(video);
      };
      await toggles("Zoom scale", screen.getByRole("slider", { name: "Zoom scale" }));
      for (const name of ["Lock Audio 1", "Zoom in", "Area", "Backdrop"]) await toggles(name, button(name));
      const panelButton = within(screen.getByRole("dialog", { name: "Backdrop" })).getAllByRole("button")[0];
      await toggles("a panel button", panelButton);
    });

    it("plays with Space after a menu opened with the mouse is closed with Esc", async () => {
      const { play } = fakePlayback();
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      await press("Export size and format");
      expect(screen.getByRole("menu")).toBeInTheDocument();
      await user.keyboard("{Escape}");
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
      expect(button("Export size and format")).toHaveFocus();
      await user.keyboard(" ");
      expect(play).toHaveBeenCalledTimes(1);
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    });

    it("presses a button reached with Tab when Space is pressed", async () => {
      const { play } = fakePlayback();
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      const lock = button("Lock Audio 1");
      for (let steps = 0; steps < 60 && document.activeElement !== lock; steps++) await user.tab();
      expect(lock).toHaveFocus();
      await user.keyboard(" ");
      expect(button("Unlock Audio 1")).toHaveFocus();
      expect(play).not.toHaveBeenCalled();
    });

    it("clears the selection with Esc", async () => {
      mockBackend({ ...JOINED, zooms: [AREA_ZOOM] } as unknown as Value);
      render(<RecordingEditor />);
      await loadSequence();
      await user.click(clipOptions()[0]);
      expect(clipOptions()[0]).toHaveAttribute("aria-selected", "true");
      await user.keyboard("{Escape}");
      expect(screen.queryByRole("option", { selected: true })).not.toBeInTheDocument();
      await user.click(screen.getByTestId("zoom-segment"));
      expect(screen.getByRole("slider", { name: "Zoom scale" })).toBeInTheDocument();
      await user.keyboard("{Escape}");
      expect(screen.queryByRole("slider", { name: "Zoom scale" })).not.toBeInTheDocument();
    });

    it.each(["zoom-segment", "caption-cue"])("gives the arrow keys and Delete back after Esc lets go of a %s", async (id) => {
      const backend = mockBackend({ version: CAPTIONS_VERSION, zooms: [AREA_ZOOM], captions: { burnIn: true, cues: [{ id: "q", startMs: 5000, endMs: 7000, text: "Hello" }] } } as unknown as Value);
      render(<RecordingEditor />);
      await loadVideo();
      await user.click(screen.getByTestId(id));
      await user.keyboard("{Escape}");
      const before = screen.getByLabelText("Time").textContent;
      await user.keyboard("{ArrowRight}{Delete}");
      expect(screen.getByLabelText("Time").textContent).not.toBe(before);
      expect(screen.getByTestId(id)).toBeInTheDocument();
      expect(saved(backend)).toEqual([]);
    });

    it.each([
      { name: "volume", open: () => tap(screen.getByRole("option", { name: /at 0:04.0, linked$/ }), 0), slider: "Clip volume", to: "40", shown: "40%" },
      { name: "zoom scale", open: () => tap(screen.getByTestId("zoom-segment"), 0), slider: "Zoom scale", to: "3", shown: "3×" },
    ])("puts the saved $name back when Esc interrupts its slider", async ({ open, slider, to, shown }) => {
      const backend = mockBackend({ ...JOINED, zooms: [AREA_ZOOM] } as unknown as Value);
      render(<RecordingEditor />);
      await loadSequence();
      open();
      const control = screen.getByRole("slider", { name: slider });
      const before = control.getAttribute("value");
      act(() => control.focus());
      fireEvent.change(control, { target: { value: to } });
      expect(screen.getByText(shown, { selector: "output" })).toBeInTheDocument();
      await user.keyboard("{Escape}");
      open();
      expect(screen.getByRole("slider", { name: slider })).toHaveAttribute("value", before);
      expect(screen.queryByText(shown)).not.toBeInTheDocument();
      expect(saved(backend)).toEqual([]);
    });

    it("moves a clicked trim handle with the arrows", async () => {
      const backend = mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      const handle = screen.getByRole("slider", { name: "Trim start" });
      await user.click(handle);
      expect(handle).toHaveFocus();
      await user.keyboard("{ArrowRight}");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, trim: { startMs: 100, endMs: 12_000 } }));
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:00.00 /");
    });

    it("plays with Space after a click on the timeline, and deletes the chosen clip, whichever button was clicked last", async () => {
      const { play } = fakePlayback();
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      await press("Lock Audio 1");
      await press("Unlock Audio 1");
      await press("Lock Audio 1");
      const undoButton = button("Undo");
      await user.click(undoButton);
      expect(undoButton).toHaveFocus();
      const count = saved(backend).length;
      const track = placeTimeline(1000, 26);
      await user.pointer([{ keys: "[MouseLeft]", target: track, coords: { clientX: 100 } }]);
      await user.keyboard(" ");
      expect(play).toHaveBeenCalledTimes(1);
      expect(saved(backend)).toHaveLength(count);

      await user.pointer([{ keys: "[MouseLeft]", target: clipOptions()[1] }]);
      await press("Play");
      await user.keyboard("{Delete}");
      await waitFor(() => expect(clipOptions()).toHaveLength(0));
    });

    it("shows Play again when the player refuses to start", async () => {
      const { play } = fakePlayback();
      let refuse: (err: Error) => void = () => undefined;
      play.mockReturnValue(new Promise<void>((_, reject) => (refuse = reject)));
      mockBackend();
      render(<RecordingEditor />);
      const video = await loadVideo();
      await press("Play");
      fireEvent.play(video);
      expect(button("Pause")).toBeInTheDocument();
      await act(async () => refuse(new Error("no decoder")));
      expect(button("Play")).toBeInTheDocument();
    });
  });

  it("keeps zooms on their recording's time through a split and a gap, and exports without the cut", async () => {
    const zoom = { id: "z1", startMs: 7000, endMs: 8000, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } };
    const backend = mockBackend({ version: 1, zooms: [zoom] });
    render(<RecordingEditor />);
    await loadVideo();
    seekTo(20, 120);
    fireEvent.keyDown(document.body, { key: "s" });
    await waitFor(() => expect(clipOptions()).toHaveLength(2));
    const joinedTrack = placeTimeline(120, 26);
    tap(joinedTrack, 40);
    fireEvent.keyDown(document.body, { key: "s" });
    await waitFor(() => expect(clipOptions()).toHaveLength(3));
    tap(clipOptions()[1], 0);
    fireEvent.keyDown(document.body, { key: "Delete" });
    await waitFor(() =>
      expect(lastSaved(backend)).toEqual({
        version: 2,
        clips: [
          { id: "own", source: OWN, startMs: 0, endMs: 2000 },
          { id: expect.any(String), source: OWN, startMs: 4000, endMs: 12_000 },
        ],
        zooms: [zoom],
      }),
    );
    expect(saved(backend)).toHaveLength(3);
    await press("Export");
    const { plan } = await exportCall(backend);
    const entries = (plan as { clips: { startMs: number; endMs: number; zooms: unknown[] }[] }).clips;
    expect(entries.map((clip) => [clip.startMs, clip.endMs])).toEqual([
      [0, 2000],
      [4000, 12_000],
    ]);
    expect(entries[1].zooms).toEqual([zoom]);
  });

  describe("Remove background noise", () => {
    const toggle = () => button("Remove background noise");
    const KEPT = { separateMicrophone: true };

    it("saves the toggle, undoably, and sends it with the export", async () => {
      const backend = mockBackend(null, null, ["microphone", "system"], KEPT);
      render(<RecordingEditor />);
      await loadVideo();
      expect(toggle()).toBeEnabled();
      expect(toggle()).toHaveAttribute("aria-pressed", "false");
      expect(toggle()).toHaveAttribute("title", "Remove noise on export");

      await user.click(toggle());
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, removeNoise: true }));
      expect(toggle()).toHaveAttribute("aria-pressed", "true");

      undoKeys();
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
      expect(toggle()).toHaveAttribute("aria-pressed", "false");
      fireEvent.keyDown(document.body, { key: "Z", ctrlKey: true, shiftKey: true });
      await waitFor(() => expect(toggle()).toHaveAttribute("aria-pressed", "true"));

      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.removeNoise).toBe(true);
    });

    it("follows how the opened recording was made until it is changed", async () => {
      const backend = mockBackend(null, null, ["microphone"], { ...KEPT, removeNoise: true });
      render(<RecordingEditor />);
      await loadVideo();
      expect(toggle()).toHaveAttribute("aria-pressed", "true");

      await user.click(toggle());
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, removeNoise: false }));
      expect(toggle()).toHaveAttribute("aria-pressed", "false");
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.removeNoise).toBe(false);
    });

    it("opens with the saved choice over the recording's own", async () => {
      mockBackend({ version: 1, removeNoise: false }, null, ["microphone"], { ...KEPT, removeNoise: true });
      render(<RecordingEditor />);
      await loadVideo();
      expect(toggle()).toHaveAttribute("aria-pressed", "false");
    });

    it("is off for a recording that does not keep its microphone apart", async () => {
      const backend = mockBackend(null, null, ["mixed"]);
      render(<RecordingEditor />);
      await loadVideo();
      expect(toggle()).toBeDisabled();
      expect(toggle()).toHaveAttribute("aria-pressed", "false");
      expect(toggle()).toHaveAttribute("title", "No separate microphone sound to clean");
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.removeNoise).toBe(false);
    });

    it("can be turned on when a joined clip keeps its microphone apart", async () => {
      separate = [OTHER];
      const backend = mockBackend({
        version: 2,
        clips: [
          { id: "a", source: OWN, startMs: 1000, endMs: 5000 },
          { id: "b", source: OTHER, startMs: 0, endMs: 6000 },
        ],
      });
      render(<RecordingEditor />);
      await waitFor(() => expect(toggle()).toBeEnabled());
      await user.click(toggle());
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ version: 2, removeNoise: true }));
    });
  });

  describe("zooming the timeline", () => {
    const zoomOf = () => screen.getByTestId("timeline-content").dataset.zoom;

    it("zooms with the buttons around the playhead, or the middle of the view without it, and Fit shows it all", async () => {
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      const zoomIn = button("Zoom in");
      const zoomOut = button("Zoom out");
      const fit = button("Fit");
      expect(zoomOut).toBeDisabled();
      expect(fit).toBeDisabled();
      const scroller = layOutTimeline();
      seekTo(50, 100);

      await user.click(zoomIn);
      expect(zoomOf()).toBe("2");
      expect(scroller.scrollLeft).toBe(50);
      await user.click(zoomIn);
      expect(zoomOf()).toBe("4");
      expect(scroller.scrollLeft).toBe(150);
      await user.click(zoomOut);
      expect(zoomOf()).toBe("2");
      expect(scroller.scrollLeft).toBe(50);

      await user.click(fit);
      expect(zoomOf()).toBe("1");
      expect(scroller.scrollLeft).toBe(0);
      expect(fit).toBeDisabled();

      seekTo(0, 100);
      await user.click(zoomIn);
      scroller.scrollLeft = 100;
      await user.click(zoomIn);
      expect(scroller.scrollLeft).toBe(250);
    });

    it("lines Audio 1 up with its picture when zoomed, and drags it at that scale", async () => {
      const backend = mockBackend(withTracks([{ id: "a", source: OWN, startMs: 0, endMs: 12_000 }], [{ id: "s", source: OWN, startMs: 0, endMs: 6000, atMs: 3000 }]), null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      layOutTimeline();
      await press("Zoom in");
      expect(zoomOf()).toBe("2");
      const content = screen.getByTestId("timeline-content");
      const lane = screen.getByRole("listbox", { name: "Audio track Audio 1" });
      expect(content).toContainElement(lane);
      expect(content).toContainElement(screen.getByTestId("trim-strip"));
      const sound = screen.getByRole("option", { name: `${OWN}, 0:06.0 at 0:03.0` });
      expect(sound.style.left).toBe("25%");
      expect(sound.style.width).toBe("50%");
      placeAt(lane, 200, 26, -30);
      drag(sound, 20, 30);
      await waitFor(() => expect(savedTracks(backend)[1].clips[0].atMs).toBe(3600));
    });

    it("zooms with Ctrl or Cmd + wheel at the pointer, and leaves a plain wheel alone", async () => {
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      const scroller = layOutTimeline();
      fireEvent.wheel(scroller, { deltaY: -100, clientX: HEAD_WIDTH + SIDE_PAD + 25 });
      expect(zoomOf()).toBe("1");
      fireEvent.wheel(scroller, { deltaY: -100, clientX: HEAD_WIDTH + SIDE_PAD + 25, ctrlKey: true });
      expect(zoomOf()).toBe("2");
      expect(scroller.scrollLeft).toBe(25);
      fireEvent.wheel(scroller, { deltaY: -100, clientX: HEAD_WIDTH + SIDE_PAD + 25, metaKey: true });
      expect(zoomOf()).toBe("4");
      expect(scroller.scrollLeft).toBe(75);
      fireEvent.wheel(scroller, { deltaY: 100, clientX: HEAD_WIDTH + SIDE_PAD + 25, ctrlKey: true });
      expect(zoomOf()).toBe("2");
      expect(scroller.scrollLeft).toBe(25);
    });

    it("adds small wheel moves up to one zoom step, as a trackpad sends them", async () => {
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      const scroller = layOutTimeline();
      fireEvent.wheel(scroller, { deltaY: -10, clientX: HEAD_WIDTH + SIDE_PAD + 25, ctrlKey: true });
      expect(zoomOf()).toBe("1");
      for (let i = 0; i < 9; i++) fireEvent.wheel(scroller, { deltaY: -10, clientX: HEAD_WIDTH + SIDE_PAD + 25, ctrlKey: true });
      expect(zoomOf()).toBe("2");
      fireEvent.wheel(scroller, { deltaY: -3, deltaMode: 1, clientX: HEAD_WIDTH + SIDE_PAD + 25, metaKey: true });
      expect(zoomOf()).toBe("2");
      fireEvent.wheel(scroller, { deltaY: -4, deltaMode: 1, clientX: HEAD_WIDTH + SIDE_PAD + 25, metaKey: true });
      expect(zoomOf()).toBe("4");
      fireEvent.wheel(scroller, { deltaY: 90, clientX: HEAD_WIDTH + SIDE_PAD + 25, ctrlKey: true });
      expect(zoomOf()).toBe("4");
      fireEvent.wheel(scroller, { deltaY: 10, clientX: HEAD_WIDTH + SIDE_PAD + 25, ctrlKey: true });
      expect(zoomOf()).toBe("2");
    });

    it("seeks, trims and drags zooms at the pointer while zoomed", async () => {
      const backend = mockBackend({ version: 1, zooms: [AREA_ZOOM] });
      render(<RecordingEditor />);
      await loadVideo();
      layOutTimeline();
      await press("Zoom in");
      const track = placeTimeline(200, 26, -50);
      tap(track, 100);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:09.00 / 0:12.00");

      const end = screen.getByRole("slider", { name: "Trim end" });
      drag(end, 150, 125);
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, trim: { startMs: 0, endMs: 10_500 }, zooms: [AREA_ZOOM] }));

      placeAt(screen.getByTestId("zoom-track"), 200, 26, -50);
      const segment = screen.getByTestId("zoom-segment");
      drag(segment, 0, 40);
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, trim: { startMs: 0, endMs: 10_500 }, zooms: [{ ...AREA_ZOOM, startMs: 4400, endMs: 6400 }] }));

      const edge = screen.getByTestId("zoom-edge-end");
      drag(edge, 70, 100);
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, trim: { startMs: 0, endMs: 10_500 }, zooms: [{ ...AREA_ZOOM, startMs: 4400, endMs: 9000 }] }));
    });

    it("follows the playhead while playing, but not under a scrub or a trim", async () => {
      mockBackend();
      const runFrames = holdFrames();
      fakePlayback();
      render(<RecordingEditor />);
      const video = await loadVideo();
      const scroller = layOutTimeline();
      await press("Zoom in");
      await press("Zoom in");
      const track = screen.getByTestId("trim-strip");
      vi.spyOn(track, "getBoundingClientRect").mockImplementation(() => {
        const left = 12 - scroller.scrollLeft;
        return { left, top: 0, x: left, y: 0, width: 400, height: 40, right: left + 400, bottom: 40, toJSON: () => ({}) } as DOMRect;
      });
      await press("Play");
      fireEvent.play(video);
      expect(button("Pause")).toBeInTheDocument();

      playTo(video, 1.5);
      runFrames();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:01.50 / 0:12.00");
      expect(scroller.scrollLeft).toBe(0);

      fireEvent.pointerDown(track, { clientX: 107 });
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:02.85 / 0:12.00");
      fireEvent.pointerMove(track, { clientX: 111 });
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:02.97 / 0:12.00");
      fireEvent.pointerUp(track, { clientX: 111 });
      expect(scroller.scrollLeft).toBe(0);

      const start = screen.getByRole("slider", { name: "Trim start" });
      fireEvent.pointerDown(start, { clientX: 0 });
      fireEvent.pointerMove(start, { clientX: 108 });
      expect(start).toHaveAttribute("aria-valuenow", "2880");
      fireEvent.pointerMove(start, { clientX: 109 });
      expect(start).toHaveAttribute("aria-valuenow", "2910");
      fireEvent.pointerUp(start, { clientX: 109 });
      expect(scroller.scrollLeft).toBe(0);

      playTo(video, 3.5);
      runFrames();
      expect(scroller.scrollLeft).toBe(107);

      fireEvent.pointerDown(screen.getByTestId("zoom-track"), { clientX: 50 });
      fireEvent.pointerUp(document.body, { clientX: 50 });
      playTo(video, 6);
      runFrames();
      expect(scroller.scrollLeft).toBe(190);

      fireEvent.pointerDown(track, { clientX: 150 });
      fireEvent.blur(window);
      playTo(video, 8.5);
      runFrames();
      expect(scroller.scrollLeft).toBe(273);
    });

    it("keeps a clip edge under the pointer at the zoom limit", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      const scroller = layOutTimeline();
      const zoomIn = button("Zoom in");
      for (let i = 0; i < 6; i++) await user.click(zoomIn);
      expect(zoomIn).toBeDisabled();
      expect(Number(zoomOf())).toBeCloseTo(40);
      scroller.scrollLeft = 1550;
      placeAt(screen.getByRole("listbox", { name: "Clips" }), 4000, 26, -1550);
      const edge = screen.getByRole("option", { name: `${OWN}, 0:04.0` }).querySelector(".clip-edge.end") as HTMLElement;
      fireEvent.pointerDown(edge, { clientX: 50 });
      fireEvent.pointerMove(edge, { clientX: 10 });
      expect(Number(zoomOf())).toBeCloseTo(39.6);
      expect(scroller.scrollLeft).toBe(1550);
      const first = screen.getByRole("option", { name: `${OWN}, 0:03.9` });
      expect((parseFloat(first.style.width) / 100) * 3960 - 1550).toBeCloseTo(10);
      fireEvent.pointerUp(edge, { clientX: 10 });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [{ ...JOINED.clips[0], endMs: 4900 }, JOINED.clips[1]] }));
      expect(scroller.scrollLeft).toBe(1550);
    });

    it("comes back to the chosen zoom after a drag shortens the sequence past fitting", async () => {
      mockBackend({ version: 2, clips: [{ id: "a", source: OWN, startMs: 0, endMs: 8000 }, JOINED.clips[1]] });
      render(<RecordingEditor />);
      await loadSequence();
      layOutTimeline();
      await press("Zoom in");
      expect(zoomOf()).toBe("2");
      placeAt(screen.getByRole("listbox", { name: "Clips" }), 200, 26, 0);
      const edge = screen.getByRole("option", { name: `${OWN}, 0:08.0` }).querySelector(".clip-edge.end") as HTMLElement;
      const at = (8000 / 14_000) * 200;
      fireEvent.pointerDown(edge, { clientX: at });
      fireEvent.pointerMove(edge, { clientX: at - 110 });
      expect(screen.getByRole("option", { name: `${OWN}, 0:00.5` })).toBeInTheDocument();
      expect(zoomOf()).toBe("1");
      fireEvent.pointerMove(edge, { clientX: at });
      fireEvent.pointerUp(edge, { clientX: at });
      expect(screen.getByRole("option", { name: `${OWN}, 0:08.0` })).toBeInTheDocument();
      expect(Number(zoomOf())).toBeCloseTo(2);
    });

    it("draws a dragged clip at the pointer and a line where it will land", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      placeAt(screen.getByRole("listbox", { name: "Clips" }), 1000, 26);
      const [first, second] = clipOptions();
      fireEvent.pointerDown(second, { clientX: 700 });
      fireEvent.pointerMove(second, { clientX: 701 });
      expect(second).not.toHaveAttribute("data-dragged");
      fireEvent.pointerMove(second, { clientX: 600 });
      expect(second).toHaveAttribute("data-dragged", "true");
      expect(second.style.transform).toBe("translateX(-100px)");
      expect(screen.queryByTestId("clip-lands")).not.toBeInTheDocument();
      fireEvent.pointerMove(second, { clientX: 100 });
      expect(second.style.transform).toBe("translateX(-400px)");
      expect(screen.getByTestId("clip-lands").style.left).toBe("0%");
      fireEvent.pointerUp(second, { clientX: 100 });
      expect(screen.queryByTestId("clip-lands")).not.toBeInTheDocument();
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[1], JOINED.clips[0]] }));
      fireEvent.pointerDown(first, { clientX: 700 });
      expect(screen.queryByTestId("clip-lands")).not.toBeInTheDocument();
    });

    it("trims and reorders clips at the pointer while zoomed, one undo step each", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence(2);
      const scroller = layOutTimeline();
      await press("Zoom in");
      await press("Zoom in");
      expect(zoomOf()).toBe("4");
      scroller.scrollLeft = 100;
      const row = screen.getByRole("listbox", { name: "Clips" });
      placeAt(row, 400, 26, -100);
      const edge = screen.getByRole("option", { name: `${OTHER}, 0:06.0` }).querySelector(".clip-edge.end") as HTMLElement;
      fireEvent.pointerDown(edge, { clientX: 300 });
      fireEvent.pointerMove(edge, { clientX: 280 });
      fireEvent.pointerMove(edge, { clientX: 260 });
      fireEvent.pointerUp(edge, { clientX: 260 });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[0], { ...JOINED.clips[1], endMs: 5000 }] }));
      expect(Number(zoomOf())).toBeCloseTo(3.6);
      expect(scroller.scrollLeft).toBe(100);
      const second = screen.getByRole("option", { name: `${OTHER}, 0:05.0` });
      expect(parseFloat(second.style.left) + parseFloat(second.style.width)).toBeCloseTo(100);

      placeAt(screen.getByRole("listbox", { name: "Clips" }), 360, 26, -100);
      const first = screen.getByRole("option", { name: `${OWN}, 0:04.0` });
      drag(first, 10, 250);
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [{ ...JOINED.clips[1], endMs: 5000 }, JOINED.clips[0]] }));
      expect(saved(backend)).toHaveLength(2);

      const undo = button("Undo");
      await user.click(undo);
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[0], { ...JOINED.clips[1], endMs: 5000 }] }));
      await user.click(undo);
      await waitFor(() => expect(lastSaved(backend)).toEqual(JOINED));
    });

    it("keeps the playhead in view through a gap", async () => {
      const clips: Value[] = [
        { id: "a", source: OWN, startMs: 8000, endMs: 12_000 },
        { id: "g", gapMs: 4000 },
        { id: "b", source: OWN, startMs: 0, endMs: 2000 },
      ];
      mockBackend({ version: 3, clips });
      const runFrames = holdFrames();
      let now = 0;
      vi.spyOn(performance, "now").mockImplementation(() => now);
      fakePlayback();
      render(<RecordingEditor />);
      const video = await loadSequence(3);
      const scroller = layOutTimeline();
      await press("Zoom in");
      await press("Zoom in");
      expect(scroller.scrollLeft).toBe(0);
      await press("Play");
      fireEvent.play(video);
      playTo(video, 12);
      Object.defineProperty(video, "paused", { configurable: true, value: true });
      runFrames();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:04.00 / 0:10.00");
      expect(scroller.scrollLeft).toBe(150);
      now = 1000;
      runFrames();
      expect(scroller.scrollLeft).toBe(150);
      now = 2500;
      runFrames();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:06.50 / 0:10.00");
      expect(scroller.scrollLeft).toBe(250);
    });

    it("keeps a clip edge under the pointer, and the waveform to the track in view, as a drag shortens a sequence scrolled to its end", async () => {
      sourceAudio = { [OTHER]: ["mixed"] };
      const backend = mockBackend(JOINED, null, ["mixed"]);
      render(<RecordingEditor />);
      await loadSequence();
      const scroller = layOutTimeline();
      let offset = 0;
      const contentWidth = () => {
        const hold = screen.queryByTestId("timeline-hold");
        return Math.max(Number(zoomOf()) * 100 + VIEW - 100, hold ? parseFloat(hold.style.width) : 0);
      };
      Object.defineProperty(scroller, "scrollLeft", {
        configurable: true,
        get: () => (offset = Math.min(offset, Math.max(0, contentWidth() - VIEW))),
        set: (value: number) => {
          offset = Math.max(0, value);
        },
      });
      const lane = screen.getByRole("group", { name: "Mixed sound waveform" });
      const canvas = () => lane.querySelector("canvas") as HTMLCanvasElement;
      await waitFor(() => expect(lane).toHaveAttribute("data-state", "ready"));
      await press("Zoom in");
      await press("Zoom in");
      expect(zoomOf()).toBe("4");
      scroller.scrollLeft = 1000;
      expect(scroller.scrollLeft).toBe(300);
      fireEvent.scroll(scroller);
      expect(canvas().style.width).toBe(`${100 + SIDE_PAD}px`);
      placeAt(screen.getByRole("listbox", { name: "Clips" }), 400, 26, -300);
      const edge = screen.getByRole("option", { name: `${OTHER}, 0:06.0` }).querySelector(".clip-edge.end") as HTMLElement;
      fireEvent.pointerDown(edge, { clientX: 100 });
      fireEvent.pointerMove(edge, { clientX: 50 });
      expect(Number(zoomOf())).toBeCloseTo(3.5);
      expect(scroller.scrollLeft).toBe(300);
      const second = screen.getByRole("option", { name: new RegExp(`^${OTHER}, 0:04`) });
      expect(((parseFloat(second.style.left) + parseFloat(second.style.width)) / 100) * 350 - scroller.scrollLeft).toBeCloseTo(50);
      await waitFor(() => expect(canvas().style.width).toBe(`${50 + SIDE_PAD}px`));
      expect(canvas()).toHaveAttribute("data-bars", "33");
      fireEvent.pointerUp(edge, { clientX: 50 });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[0], { ...JOINED.clips[1], endMs: 4750 }] }));
      expect(screen.queryByTestId("timeline-hold")).not.toBeInTheDocument();
      expect(scroller.scrollLeft).toBe(250);
      await waitFor(() => expect(canvas().style.width).toBe(`${100 + SIDE_PAD}px`));
      expect(canvas()).toHaveAttribute("data-bars", "58");
    });

    it("keeps the chosen scale and the scroll offset when the view is resized", async () => {
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      const scroller = layOutTimeline();
      await press("Zoom in");
      await press("Zoom in");
      expect(zoomOf()).toBe("4");
      scroller.scrollLeft = 100;
      Object.defineProperty(scroller, "clientWidth", { configurable: true, value: VIEW + 100 });
      fireEvent.scroll(scroller);
      expect(zoomOf()).toBe("2");
      expect(scroller.scrollLeft).toBe(100);
      Object.defineProperty(scroller, "clientWidth", { configurable: true, value: VIEW });
      fireEvent.scroll(scroller);
      expect(zoomOf()).toBe("4");
      expect(scroller.scrollLeft).toBe(100);
    });

    it("keeps the chosen scale and the scroll offset when a Suggest edits preview changes the length", async () => {
      heard = { sound: "microphone", pauses: [{ startMs: 3000, endMs: 6000 }], canClean: true, pointer: null };
      mockBackend(null, null, ["microphone"], { separateMicrophone: true });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Suggest edits");
      const preview = await screen.findByRole("button", { name: "Preview" });
      const scroller = layOutTimeline();
      await press("Zoom in");
      await press("Zoom in");
      expect(zoomOf()).toBe("4");
      scroller.scrollLeft = 100;
      await user.click(preview);
      expect(screen.getByText("2 clips, 0:09.5")).toBeInTheDocument();
      expect(Number(zoomOf())).toBeCloseTo((4 * 9.5) / 12);
      expect(scroller.scrollLeft).toBe(100);
      await press("Stop preview");
      expect(zoomOf()).toBe("4");
      expect(scroller.scrollLeft).toBe(100);
    });
  });

  describe("joining recordings", () => {
    it("adds a recording from the recordings folder after the clip under the playhead, and undoes it", async () => {
      const backend = mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      picked = OTHER_PATH;
      await addRecording();
      await waitFor(() =>
        expect(lastSaved(backend)).toEqual({
          version: 2,
          clips: [
            { id: "own", source: OWN, startMs: 0, endMs: 12_000 },
            { id: expect.any(String), source: OTHER, startMs: 0, endMs: 6000 },
          ],
        }),
      );
      expect(clipOptions()).toHaveLength(2);
      expect(screen.getByText("2 clips, 0:18.0")).toBeInTheDocument();
      expect(screen.queryByRole("slider", { name: "Trim start" })).not.toBeInTheDocument();

      undoKeys();
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
      expect(clipOptions()).toHaveLength(0);
    });

    describe("while it is still being read", () => {
      async function startAdding(edits: Value | null = null, joined = false) {
        let read: (meta: { durationMs: number; width: number; height: number }) => void = () => undefined;
        vi.mocked(probeVideo).mockReturnValueOnce(new Promise((resolve) => (read = resolve)));
        const backend = mockBackend(edits);
        render(<RecordingEditor />);
        if (joined) await loadSequence(2);
        else await loadVideo();
        picked = OTHER_PATH;
        await addRecording();
        await waitFor(() => expect(vi.mocked(probeVideo)).toHaveBeenLastCalledWith(OTHER_PATH));
        return { backend, finish: () => act(async () => read({ durationMs: 6000, width: 720, height: 720 })) };
      }
      const added = { id: expect.any(String), source: OTHER, startMs: 0, endMs: 6000 };
      const own = { id: "own", source: OWN, startMs: 0, endMs: 12_000 };

      it("keeps an unsettled backdrop change, the recording and the panel moved to", async () => {
        const { backend, finish } = await startAdding();
        await press("Backdrop");
        await press("Custom gradient");
        fireEvent.change(screen.getByLabelText("Gradient start colour"), { target: { value: "#123456" } });
        await finish();
        await waitFor(() => expect(clipOptions()).toHaveLength(2));
        expect(lastSaved(backend)).toMatchObject({ clips: [own, added], backdrop: { gradient: { from: "#123456" } } });
        expect(screen.getByRole("dialog", { name: "Backdrop" })).toBeInTheDocument();

        undoKeys();
        await waitFor(() => expect(clipOptions()).toHaveLength(0));
        expect(lastSaved(backend)).toMatchObject({ backdrop: { gradient: { from: "#123456" } } });
      });

      it("keeps a caption still being typed", async () => {
        const { backend, finish } = await startAdding({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [{ id: "q", startMs: 2500, endMs: 3500, text: "Hello" }] } } as unknown as Value);
        fireEvent.pointerDown(screen.getByTestId("caption-cue"));
        fireEvent.pointerUp(screen.getByTestId("caption-cue"));
        fireEvent.change(await screen.findByRole("textbox", { name: "Caption text" }), { target: { value: "Hello there" } });
        await finish();
        await waitFor(() => expect(clipOptions()).toHaveLength(2));
        expect(lastSaved(backend)).toMatchObject({ clips: [own, added], captions: { cues: [{ text: "Hello there" }] } });
      });

      it("waits for a drag on the timeline to end, and keeps both", async () => {
        const { backend, finish } = await startAdding(JOINED, true);
        placeAt(screen.getByRole("listbox", { name: "Clips" }), 100, 40);
        const edge = screen.getByRole("option", { name: `${OWN}, 0:04.0` }).querySelector(".clip-edge.end") as HTMLElement;
        fireEvent.pointerDown(edge, { clientX: 40 });
        fireEvent.pointerMove(edge, { clientX: 30, buttons: 1 });
        await finish();
        expect(saved(backend)).toEqual([]);
        fireEvent.pointerUp(edge, { clientX: 30 });
        await waitFor(() => expect(clipOptions()).toHaveLength(3));
        expect(lastSaved(backend)).toMatchObject({ clips: [{ id: "a", endMs: 4000 }, added, { id: "b" }] });
        expect(saved(backend)).toHaveLength(2);
      });

      it("keeps both when the window loses focus during a drag that then ends without moving", async () => {
        const { backend, finish } = await startAdding(JOINED, true);
        placeAt(screen.getByRole("listbox", { name: "Clips" }), 100, 40);
        const edge = screen.getByRole("option", { name: `${OWN}, 0:04.0` }).querySelector(".clip-edge.end") as HTMLElement;
        fireEvent.pointerDown(edge, { clientX: 40 });
        fireEvent.pointerMove(edge, { clientX: 30, buttons: 1 });
        fireEvent.blur(window);
        await finish();
        expect(saved(backend)).toEqual([]);
        fireEvent.pointerUp(edge, { clientX: 30 });
        await waitFor(() => expect(clipOptions()).toHaveLength(3));
        expect((lastSaved(backend) as { clips: { endMs: number }[] }).clips[0].endMs).toBeLessThan(5000);
      });

      it("waits for a trim held by the keyboard, and keeps both", async () => {
        const { backend, finish } = await startAdding();
        const handle = screen.getByRole("slider", { name: "Trim start" });
        act(() => handle.focus());
        fireEvent.keyDown(handle, { key: "ArrowRight", code: "ArrowRight", shiftKey: true });
        await finish();
        expect(saved(backend)).toEqual([]);
        fireEvent.keyUp(handle, { key: "ArrowRight", code: "ArrowRight", shiftKey: true });
        await waitFor(() => expect(clipOptions()).toHaveLength(2));
        expect(lastSaved(backend)).toMatchObject({ clips: [{ ...own, startMs: 1000 }, added] });
        undoKeys();
        await waitFor(() => expect(lastSaved(backend)).toMatchObject({ trim: { startMs: 1000 } }));
        expect(clipOptions()).toHaveLength(0);
      });

      it("waits for a volume or a zoom scale held by the keyboard, and keeps both", async () => {
        const edits = withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }]) as unknown as Record<string, unknown>;
        const { backend, finish } = await startAdding({ ...edits, zooms: [AREA_ZOOM] } as unknown as Value, true);
        tap(screen.getByTestId("zoom-segment"), 0);
        const scale = screen.getByRole("slider", { name: "Zoom scale" });
        fireEvent.keyDown(scale, { key: "ArrowRight", code: "ArrowRight" });
        fireEvent.change(scale, { target: { value: "3" } });
        await finish();
        expect(saved(backend)).toEqual([]);
        fireEvent.blur(scale);
        await waitFor(() => expect(clipOptions()).toHaveLength(3));
        expect(lastSaved(backend)).toMatchObject({ zooms: [{ scale: 3 }] });
      });
    });

    it("says why a recording cannot be added, and changes nothing when none is chosen", async () => {
      const backend = mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      const add = addRecording;
      await add();
      await waitFor(() => expect(backend.calls.some(({ cmd }) => cmd === "plugin:dialog|open")).toBe(true));
      expect(screen.getByRole("status")).toBeEmptyDOMElement();

      picked = "/home/me/Downloads/Other take.mp4";
      await add();
      await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Could not add Other take.mp4: Only recordings in the recordings folder can be added."));
      vi.mocked(probeVideo).mockRejectedValueOnce(new Error("the recording cannot be played"));
      picked = OTHER_PATH;
      await add();
      await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Could not add Other take.mp4: the recording cannot be played"));
      refused = { "plugin:dialog|open": "no portal" };
      await add();
      await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Could not choose a recording: no portal"));
      expect(saved(backend)).toEqual([]);
      expect(backend.calls.some((call) => call.cmd === "recording_source")).toBe(false);
    });

    it("reopens and exports a join of same-named files from different months", async () => {
      const own = `2026-03/${OTHER}`;
      const other = `2026-04/${OTHER}`;
      const backend = mockBackend(null, null, [], {}, own);
      const view = render(<RecordingEditor />);
      await loadVideo(own);
      picked = `${RECORDINGS}/${other}`;
      await addRecording();
      const joined = await waitFor(() => {
        const edits = lastSaved(backend);
        expect(edits).toMatchObject({ version: 4, clips: [{ source: own }, { source: other }] });
        return edits;
      });
      expect(backend.calls.find(({ cmd }) => cmd === "plugin:dialog|open")?.payload).toMatchObject({ options: { defaultPath: RECORDINGS } });
      view.unmount();

      const reopened = mockBackend(joined as Value, null, [], {}, own);
      render(<RecordingEditor />);
      const ownVideo = await previewVideo(own);
      setVideoMetadata(ownVideo, 12, 1920, 1080);
      fireEvent.loadedMetadata(ownVideo);
      const otherVideo = await previewVideo(other);
      setVideoMetadata(otherVideo, 6, 720, 720);
      fireEvent.loadedMetadata(otherVideo);
      expect(otherVideo.getAttribute("src")).toBe(`grab-it-video://localhost/${encodeURIComponent(picked)}`);

      await press("Suggest edits");
      await waitFor(() => expect(reopened.calls.filter(({ cmd }) => cmd === "recording_pauses").map(({ payload }) => payload)).toEqual([
        { fileName: own, noiseDb: -40 },
        { fileName: other, noiseDb: -40 },
      ]));
      await press("Export");
      const { plan } = await exportCall(reopened);
      expect(plan.clips).toMatchObject([{ source: own, sourceWidth: 1920 }, { source: other, sourceWidth: 720 }]);
    });

    it("reopens a joined sequence and reorders it with Alt and the arrow keys, undoably", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      expect(clipOptions().map((option) => option.getAttribute("aria-label"))).toEqual([`${OWN}, 0:04.0`, `${OTHER}, 0:06.0`]);
      expect(clipOptions().map((option) => option.getAttribute("aria-description"))).toEqual(["at 0:00.0", "at 0:04.0"]);
      tap(screen.getByRole("option", { name: `${OTHER}, 0:06.0` }), 0);
      fireEvent.keyDown(document.body, { key: "ArrowLeft", altKey: true });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[1], JOINED.clips[0]] }));
      expect(clipOptions()[0]).toHaveAttribute("aria-label", `${OTHER}, 0:06.0`);

      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual(JOINED));
    });

    it("deletes a clip and closes up, with the button or the keys, but never the last", async () => {
      const third = { id: "c", source: OWN, startMs: 6000, endMs: 8000 };
      const backend = mockBackend({ ...JOINED, clips: [...JOINED.clips, third] });
      render(<RecordingEditor />);
      await loadSequence(3);
      tap(clipOptions()[0], 0);
      await press("Delete");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[1], third] }));
      expect(screen.getByText("2 clips, 0:08.0")).toBeInTheDocument();
      tap(clipOptions()[1], 0);
      fireEvent.keyDown(document.body, { key: "Backspace" });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[1]] }));
      tap(clipOptions()[0], 0);
      fireEvent.keyDown(document.body, { key: "Delete" });
      expect(clipOptions()).toHaveLength(1);
      expect(saved(backend)).toHaveLength(2);
    });

    it("exports each clip fitted in the opened recording's box with its own zooms, and a gap as its length", async () => {
      const zoom = { id: "z2", source: OTHER, startMs: 1000, endMs: 3000, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } };
      const backend = mockBackend({ version: 3, clips: [JOINED.clips[0], { id: "g", gapMs: 1500 }, JOINED.clips[1]], zooms: [zoom] });
      render(<RecordingEditor />);
      await loadSequence(3);
      expect(screen.getByRole("option", { name: "Gap, 0:01.5" })).toBeInTheDocument();
      await showVideo(OTHER);
      await waitFor(() => expect(button("Export")).toBeEnabled());
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan).toEqual({
        clips: [
          { source: OWN, startMs: 1000, endMs: 5000, sourceWidth: 1920, sourceHeight: 1080, x: 0, y: 0, width: 1920, height: 1080, zooms: [] },
          { gapMs: 1500 },
          { source: OTHER, startMs: 0, endMs: 6000, sourceWidth: 720, sourceHeight: 720, x: 420, y: 0, width: 1080, height: 1080, zooms: [{ id: "z2", startMs: 1000, endMs: 3000, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } }] },
        ],
        width: 1920,
        height: 1080,
        x: 0,
        y: 0,
        videoWidth: 1920,
        videoHeight: 1080,
        backdropBytes: 0,
        removeNoise: false,
      });
    });

    it("plays on into the next clip when the first runs to its recording's end", async () => {
      const clips = [
        { id: "a", source: OWN, startMs: 8000, endMs: 12_000 },
        { id: "b", source: OWN, startMs: 0, endMs: 2000 },
      ];
      mockBackend({ version: 2, clips });
      const runFrames = holdFrames();
      const { play } = fakePlayback();
      render(<RecordingEditor />);
      const video = await loadSequence();
      await press("Play");
      fireEvent.play(video);
      playTo(video, 11.98);
      Object.defineProperty(video, "ended", { configurable: true, value: true });
      Object.defineProperty(video, "paused", { configurable: true, value: true });
      fireEvent.pause(video);
      fireEvent.ended(video);
      expect(button("Pause")).toBeInTheDocument();
      runFrames();
      expect(video.currentTime).toBe(0);
      expect(play).toHaveBeenCalledTimes(2);
      expect(button("Pause")).toBeInTheDocument();
    });

    it("waits for the next clip's recording to load, then plays it, unless paused meanwhile", async () => {
      const { play } = fakePlayback();
      const runFrames = holdFrames();
      mockBackend(JOINED);
      render(<RecordingEditor />);
      const first = await loadSequence();
      const second = await previewVideo(OTHER);
      const handOver = async () => {
        await press("Play");
        fireEvent.play(first);
        playTo(first, 5);
        runFrames();
        expect(second).toBeVisible();
        expect(screen.getByLabelText("Time")).toHaveTextContent("0:04.00 / 0:10.00");
      };
      await handOver();
      const played = play.mock.calls.length;
      fireEvent.pause(first);
      expect(button("Pause")).toBeInTheDocument();
      await press("Pause");
      await showVideo(OTHER);
      expect(play).toHaveBeenCalledTimes(played);
      expect(second.currentTime).toBe(0);
      expect(button("Play")).toBeInTheDocument();
      await press("Play");
      expect(play.mock.contexts[play.mock.contexts.length - 1]).toBe(second);
    });

    it("gives a zoom in two clips of one recording to the first only, in the preview and the export", async () => {
      const zoom = { id: "z3", startMs: 2500, endMs: 3500, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } };
      const backend = mockBackend({
        version: 2,
        clips: [
          { id: "a", source: OWN, startMs: 1000, endMs: 5000 },
          { id: "c", source: OWN, startMs: 2000, endMs: 6000 },
        ],
        zooms: [zoom],
      });
      render(<RecordingEditor />);
      await loadSequence();
      expect(screen.getAllByTestId("zoom-segment")).toHaveLength(1);
      await waitFor(() => expect(button("Export")).toBeEnabled());
      await press("Export");
      const { plan } = await exportCall(backend);
      expect((plan as { clips: { zooms: unknown[] }[] }).clips.map((clip) => clip.zooms)).toEqual([[zoom], []]);
    });

    it("keeps a dragged zoom inside its clip, and clear of another zoom that a cut hides part of", async () => {
      const zoom = { ...AREA_ZOOM, startMs: 1000, endMs: 3000 };
      const crossing = { ...AREA_ZOOM, id: "z2", startMs: 4000, endMs: 7000 };
      const later = { ...AREA_ZOOM, id: "z3", startMs: 8000, endMs: 9000 };
      const backend = mockBackend({
        version: 2,
        clips: [
          { id: "a", source: OWN, startMs: 0, endMs: 3500 },
          { id: "b", source: OWN, startMs: 3500, endMs: 5000 },
          { id: "c", source: OWN, startMs: 5000, endMs: 12_000 },
        ],
        zooms: [zoom, crossing, later],
      });
      render(<RecordingEditor />);
      await loadSequence(3);
      const track = screen.getByTestId("zoom-track");
      placeAt(track, 1200, 26);
      const segments = screen.getAllByTestId("zoom-segment");
      drag(segments[0], 200, 330);
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ ...zoom, startMs: 1500, endMs: 3500 }, crossing, later] }));
      drag(segments[2], 850, 650);
      expect(saved(backend)).toHaveLength(1);
      drag(segments[2], 850, 800);
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ id: "z1" }, crossing, { ...later, startMs: 7500, endMs: 8500 }] }));
    });

    it.each([
      { name: "before its clip", span: [500, 3000], key: "ArrowRight", moved: [600, 3100] },
      { name: "almost wholly before its clip", span: [500, 1300], key: "ArrowRight", moved: [600, 1400] },
      { name: "past its clip", span: [4800, 6000], key: "ArrowLeft", moved: [4700, 5900] },
    ])("nudges a zoom that starts or ends $name without shortening or deleting it", async ({ span, key, moved }) => {
      const zoom = { ...AREA_ZOOM, startMs: span[0], endMs: span[1] };
      const backend = mockBackend({ ...JOINED, zooms: [zoom] } as unknown as Value);
      render(<RecordingEditor />);
      await loadSequence();
      fireEvent.keyDown(screen.getByTestId("zoom-segment"), { key });
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ ...zoom, startMs: moved[0], endMs: moved[1] }] }));
    });

    it("keeps the hidden end of a zoom whose other edge is dragged", async () => {
      const zoom = { ...AREA_ZOOM, startMs: 500, endMs: 3000 };
      const backend = mockBackend({ ...JOINED, zooms: [zoom] } as unknown as Value);
      render(<RecordingEditor />);
      await loadSequence();
      placeAt(screen.getByTestId("zoom-track"), 100, 26);
      drag(screen.getByTestId("zoom-edge-end"), 20, 30);
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ ...zoom, endMs: 4000 }] }));
      drag(screen.getByTestId("zoom-edge-start"), 0, 10);
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ ...zoom, startMs: 2000, endMs: 4000 }] }));
    });

    it("adds a zoom in the last half second before a cut, but not on a copy whose zoom would show on the first", async () => {
      const backend = mockBackend({
        version: 2,
        clips: [
          { id: "a", source: OWN, startMs: 0, endMs: 5000 },
          { id: "copy", source: OWN, startMs: 0, endMs: 5000 },
        ],
      });
      render(<RecordingEditor />);
      await loadSequence();
      await waitFor(() => expect(button("Zoom")).toBeEnabled());
      seekTo(700, 1000);
      expect(button("Zoom")).toBeDisabled();
      const track = screen.getByTestId("zoom-track");
      placeAt(track, 1000, 26);
      fireEvent.doubleClick(track, { clientX: 700 });
      expect(screen.getByText("There is no room for a zoom there.")).toBeInTheDocument();
      expect(saved(backend)).toEqual([]);
      seekTo(480, 1000);
      await press("Zoom");
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ startMs: 4500, endMs: 5000 }] }));
    });

    it("eases a zoom that crosses a cut out at the cut, in the preview and the export alike", async () => {
      const crossing = { ...AREA_ZOOM, startMs: 3000, endMs: 7000 };
      const backend = mockBackend({ version: 2, clips: [{ id: "a", source: OWN, startMs: 1000, endMs: 5000 }, { id: "b", source: OWN, startMs: 6000, endMs: 10_000 }], zooms: [crossing] });
      render(<RecordingEditor />);
      const video = await loadSequence();
      seekTo(385, 800);
      expect(video.style.transform).toBe(viewTransform(viewAt([{ ...crossing, endMs: 5000 } as Zoom], 4850, null)));
      expect(video.style.transform).not.toContain("scale(2)");
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.clips[0].zooms).toEqual([{ ...crossing, endMs: 5000 }]);
      expect(plan.clips[1].zooms).toEqual([]);
      expect(saved(backend)).toEqual([]);
    });

    it("on Linux reuses both loaded players across repeated seeks and drops one when its source leaves", async () => {
      vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)");
      const { play, pause } = fakePlayback();
      mockBackend(JOINED);
      render(<StrictMode><RecordingEditor /></StrictMode>);
      const first = await loadSequence();
      const second = await previewVideo(OTHER);
      expect(first.src).not.toBe(second.src);
      expect(second).not.toBeVisible();
      expect(second.hasAttribute("crossorigin")).toBe(false);
      expect(second.currentTime).toBe(JOINED.clips[1].startMs / 1000);

      const track = placeTimeline(100, 26);
      const seekTo = (clientX: number) => {
        fireEvent.pointerDown(track, { clientX });
        fireEvent.pointerUp(track, { clientX });
      };
      seekTo(60);
      setVideoMetadata(second, 6, 720, 720);
      fireEvent.canPlay(second);
      expect(second.currentTime).toBe(2);
      await press("Play");
      fireEvent.play(second);
      Object.defineProperty(second, "paused", { configurable: true, value: false });

      for (const offset of [0, 1, 2]) {
        seekTo(10 + offset);
        expect(first).toBeVisible();
        expect(second).not.toBeVisible();
        expect(first.currentTime).toBeCloseTo(2 + offset / 10);
        expect(play.mock.instances[play.mock.instances.length - 1]).toBe(first);
        expect(pause.mock.instances[pause.mock.instances.length - 1]).toBe(second);
        expect(second.muted).toBe(true);
        expect(first.muted).toBe(false);
        fireEvent.timeUpdate(second);
        fireEvent.pause(second);
        fireEvent.ended(second);
        expect(button("Pause")).toBeInTheDocument();
        seekTo(60 + offset);
        expect(second).toBeVisible();
        expect(first).not.toBeVisible();
        expect(second.currentTime).toBeCloseTo(2 + offset / 10);
        expect(play.mock.instances[play.mock.instances.length - 1]).toBe(second);
        expect(first.muted).toBe(true);
        expect(second.muted).toBe(false);
      }
      expect(screen.getByTestId("recording-stage").querySelectorAll("video")).toHaveLength(2);
      tap(screen.getByRole("option", { name: `${OTHER}, 0:06.0` }), 0);
      fireEvent.keyDown(document.body, { key: "Delete" });
      expect(second).not.toBeInTheDocument();
      expect(first).toBeVisible();
    });

    it("duplicates the selected clip right after itself, with the button and Ctrl+D, one undo step each", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      tap(screen.getByRole("option", { name: `${OTHER}, 0:06.0` }), 0);
      await press("Duplicate");
      const copy = { ...JOINED.clips[1], id: expect.any(String) };
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [...JOINED.clips, copy] }));
      expect(clipOptions()).toHaveLength(3);
      fireEvent.keyDown(document.body, { key: "в", code: "KeyD", ctrlKey: true });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [...JOINED.clips, copy, copy] }));
      expect(saved(backend)).toHaveLength(2);

      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [...JOINED.clips, copy] }));
      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual(JOINED));
    });

    it("duplicates a clip whose sound was unlinked without bringing the sound back", async () => {
      const sound = [{ id: "s", source: OWN, startMs: 1000, endMs: 5000, atMs: 0 }];
      const backend = mockBackend(withTracks(JOINED.clips, sound), null, ["mixed"]);
      render(<RecordingEditor />);
      await loadSequence();
      tap(clipOptions()[0], 0);
      await press("Duplicate");
      await waitFor(() => expect(savedTracks(backend)[0].clips).toHaveLength(3));
      expect(savedTracks(backend)[1].clips).toEqual(sound);
    });

    it("leaves a gap with Shift+Delete and the button, and Delete closes it", async () => {
      const zoom = { id: "z2", source: OTHER, startMs: 1000, endMs: 3000, scale: 2, focus: { kind: "area", x: 0.5, y: 0.5 } };
      const backend = mockBackend({ ...JOINED, zooms: [zoom] });
      render(<RecordingEditor />);
      await loadSequence();
      tap(screen.getByRole("option", { name: `${OWN}, 0:04.0` }), 0);
      fireEvent.keyDown(document.body, { key: "Delete", shiftKey: true });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 3, clips: [{ id: expect.any(String), gapMs: 4000 }, JOINED.clips[1]], zooms: [zoom] }));
      const gap = screen.getByRole("option", { name: "Gap, 0:04.0" });
      expect(gap).toHaveAttribute("aria-selected", "true");
      expect(screen.getByText("2 clips, 0:10.0")).toBeInTheDocument();
      tap(screen.getByRole("option", { name: `${OTHER}, 0:06.0` }), 0);
      expect(button("Leave gap")).toBeDisabled();
      expect(button("Delete")).toBeDisabled();
      fireEvent.keyDown(document.body, { key: "Delete", shiftKey: true });
      expect(saved(backend)).toHaveLength(1);

      tap(screen.getByRole("option", { name: "Gap, 0:04.0" }), 0);
      expect(screen.queryByRole("button", { name: "Duplicate" })).not.toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "Delete" });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 2, clips: [JOINED.clips[1]], zooms: [zoom] }));

      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 3, clips: [{ id: expect.any(String), gapMs: 4000 }, JOINED.clips[1]], zooms: [zoom] }));
      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ ...JOINED, zooms: [zoom] }));
    });

    it("merges a gap moved next to another, keeping it selected and the playhead on it", async () => {
      const third = { id: "c", source: OWN, startMs: 6000, endMs: 8000 };
      const backend = mockBackend({ version: 3, clips: [JOINED.clips[0], { id: "g1", gapMs: 1000 }, JOINED.clips[1], { id: "g2", gapMs: 500 }, third] });
      render(<RecordingEditor />);
      await loadSequence(5);
      tap(screen.getByRole("option", { name: "Gap, 0:00.5" }), 0);
      fireEvent.keyDown(document.body, { key: "ArrowLeft", altKey: true });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 3, clips: [JOINED.clips[0], { id: "g1", gapMs: 1500 }, JOINED.clips[1], third] }));
      expect(screen.getByRole("option", { name: "Gap, 0:01.5" })).toHaveAttribute("aria-selected", "true");
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:04.00 / 0:13.50");
    });

    it("shows a recording's sound on Audio 1, linked to its picture, and unlinks it", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      expect(screen.getByRole("listbox", { name: "Audio track Audio 1" })).toBeInTheDocument();
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:04.0, linked` });
      expect(sound).toHaveAttribute("data-linked", "true");
      expect(screen.getByRole("option", { name: `${OTHER}, 0:06.0` })).toHaveAttribute("data-linked", "true");
      expect(screen.queryByRole("button", { name: "Unlink" })).not.toBeInTheDocument();
      tap(sound, 0);
      await press("Unlink");
      await savedWithTracks(backend);
      const tracks = savedTracks(backend);
      expect(tracks.map((track) => track.id)).toEqual(["video-1", "audio-1"]);
      expect(tracks[1].clips).toEqual([{ id: "b-sound", source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }]);
      expect(screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:04.0` })).not.toHaveAttribute("data-linked");
    });

    it("adds, removes and undoes tracks from the Track menu, saving them with the tracks", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      await user.click(screen.getByText("Track"));
      await user.click(screen.getByRole("menuitem", { name: "Add video track" }));
      await savedWithTracks(backend);
      const tracks = savedTracks(backend);
      expect(tracks.map((track) => track.name)).toEqual(["Video 2", "Video 1", "Audio 1"]);
      expect(screen.getByRole("listbox", { name: "Video track Video 2" })).toBeInTheDocument();
      await press("Remove Video 2");
      await waitFor(() => expect(lastSaved(backend)).toEqual(JOINED));
      await press("Undo");
      await waitFor(() => expect(screen.getByRole("listbox", { name: "Video track Video 2" })).toBeInTheDocument());
      await user.click(screen.getByText("Track"));
      await user.click(screen.getByRole("menuitem", { name: "Add audio track" }));
      await waitFor(() => expect(savedTracks(backend).map((track) => track.name)).toEqual(["Video 2", "Video 1", "Audio 1", "Audio 2"]));
      expect(screen.queryByRole("button", { name: "Remove Audio 1" })).not.toBeInTheDocument();
    });

    it("refuses a drop over another clip on the track, leaving the clip where it was", async () => {
      const over = (id: string, atMs: number) => ({ id, source: OTHER, startMs: 0, endMs: 2000, atMs });
      const backend = mockBackend(withOverlay([over("c", 1000), over("d", 5000)], JOINED.clips));
      render(<RecordingEditor />);
      await loadSequence();
      expect(screen.queryByRole("button", { name: "Remove Video 2" })).not.toBeInTheDocument();
      placeAt(screen.getByRole("listbox", { name: "Video track Video 2" }), 100, 20);
      const clip = screen.getByRole("option", { name: `${OTHER}, 0:02.0 at 0:01.0` });
      drag(clip, 10, 45);
      expect(screen.getByRole("alert")).toHaveTextContent("It would overlap another clip on that track.");
      expect(saved(backend)).toEqual([]);
      expect(clip).toHaveAttribute("aria-label", `${OTHER}, 0:02.0 at 0:01.0`);
    });

    it("keeps a locked track's clips from being selected, or changed through their links", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      await press("Lock Audio 1");
      await savedWithTracks(backend);
      const count = saved(backend).length;
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:04.0, linked` });
      tap(sound, 0);
      expect(sound).toHaveAttribute("aria-selected", "false");
      expect(sound).toHaveAttribute("aria-disabled", "true");

      tap(screen.getByRole("option", { name: `${OTHER}, 0:06.0` }), 0);
      fireEvent.keyDown(document.body, { key: "ArrowLeft", altKey: true });
      expect(await screen.findByText(/linked clips on a locked track/)).toBeInTheDocument();
      await press("Unlink");
      expect(screen.getByRole("alert")).toHaveTextContent(/lock/i);
      expect(sound).toHaveAttribute("data-linked", "true");
      expect(saved(backend)).toHaveLength(count);
    });

    it("places a recording on the chosen video track at the playhead, its sound linked on a new audio track", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      await user.click(screen.getByText("Track"));
      await user.click(screen.getByRole("menuitem", { name: "Add video track" }));
      const add = button("Recording");
      await waitFor(() => expect(add).toHaveAttribute("title", "Add a recording to Video 2"));
      await user.click(screen.getByText("Video 2"));
      expect(add).toHaveAttribute("title", "Add a recording");
      await user.click(screen.getByText("Video 2"));
      expect(add).toHaveAttribute("title", "Add a recording to Video 2");
      seekTo(20, 100);
      picked = OTHER_PATH;
      await addRecording();
      await waitFor(() => expect(savedTracks(backend)).toHaveLength(4));
      const tracks = savedTracks(backend);
      expect(tracks.map((each) => each.name)).toEqual(["Video 2", "Video 1", "Audio 1", "Audio 2"]);
      const [placed] = tracks[0].clips;
      expect(placed).toMatchObject({ source: OTHER, startMs: 0, endMs: 6000, atMs: 2000 });
      expect(tracks[3].clips).toEqual([expect.objectContaining({ source: OTHER, atMs: 2000, link: placed.link })]);
      expect(clipOptions()).toHaveLength(2);
    });

    it("plays, scrubs and splits a second recording laid over one recording, past its end", async () => {
      const backend = mockBackend(withOverlay([{ id: "c", source: OTHER, startMs: 0, endMs: 3000, atMs: 3000 }], [{ id: "own", source: OWN, startMs: 0, endMs: 4000 }]));
      render(<RecordingEditor />);
      const first = await loadSequence(1);
      const second = await previewVideo(OTHER);
      await waitFor(() => expect(screen.getByLabelText("Time")).toHaveTextContent("/ 0:06.00"));
      seekTo(10, 60);
      expect(first).toBeVisible();
      seekTo(35, 60);
      await waitFor(() => expect(second).toBeVisible());
      second.currentTime = 0.5;
      fireEvent.timeUpdate(second);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:03.50 / 0:06.00");
      expect(second).toBeVisible();
      seekTo(50, 60);
      await waitFor(() => expect(second).toBeVisible());
      const split = button("Split");
      expect(split).toBeEnabled();
      await user.click(split);
      await waitFor(() =>
        expect(savedTracks(backend)[0].clips.map((clip) => [clip.startMs, clip.atMs])).toEqual([
          [0, 3000],
          [2000, 5000],
        ]),
      );
    });

    it("keeps the playhead's place in a trimmed recording when an overlay comes and goes", async () => {
      const backend = mockBackend(withOverlay([], [{ id: "own", source: OWN, startMs: 2000, endMs: 8000 }]));
      render(<RecordingEditor />);
      const video = await loadVideo();
      seekTo(50, 120);
      await waitFor(() => expect(screen.getByLabelText("Time")).toHaveTextContent("0:03.00 / 0:06.00"));
      await user.click(screen.getByText("Video 2"));
      picked = OTHER_PATH;
      await addRecording();
      await waitFor(() => expect(savedTracks(backend)[0].clips).toEqual([expect.objectContaining({ source: OTHER, atMs: 3000 })]));
      await waitFor(() => expect(screen.getByLabelText("Time")).toHaveTextContent("0:03.00 /"));

      await press("Undo");
      await waitFor(() => expect(screen.getByLabelText("Time")).toHaveTextContent("0:03.00 / 0:06.00"));
      expect(video.currentTime).toBe(5);
    });

    it("re-seeks a paused same-source overlay after its placement moves", async () => {
      mockBackend(withOverlay([{ id: "c", source: OWN, startMs: 8000, endMs: 10_000, atMs: 1000 }], [{ id: "a", source: OWN, startMs: 0, endMs: 10_000 }]));
      render(<RecordingEditor />);
      const video = await showVideo(OWN);
      const timeline = placeTimeline(1000, 20);
      tap(timeline, 200);
      expect(video.currentTime).toBe(9);
      const row = screen.getByRole("listbox", { name: "Video track Video 2" });
      placeAt(row, 1000, 20);
      const clip = within(row).getByRole("option");
      drag(clip, 100, 400);
      expect(video.currentTime).toBe(2);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:02.00 / 0:10.00");
    });

    it("clears locked selections, prevents Video 1 gestures, and keeps a refused join visible", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      const video = await loadSequence();
      const clip = clipOptions()[0];
      tap(clip, 0);
      expect(clip).toHaveAttribute("aria-selected", "true");
      await press("Lock Video 1");
      tap(clip, 0);
      drag(clip, 1, 100);
      fireEvent.keyDown(document.body, { key: "ArrowRight", altKey: true });
      expect(clip).toHaveAttribute("aria-disabled", "true");
      expect(clip).toHaveAttribute("aria-selected", "false");
      expect(clip.querySelector(".clip-edge")).toBeNull();
      picked = `${RECORDINGS}/Quiet take.mp4`;
      const before = video.currentTime;
      await addRecording();
      await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Video 1 is locked"));
      expect(saved(backend)).toHaveLength(1);
      expect(video.currentTime).toBe(before);
      await press("Undo");
      tap(clip, 0);
      expect(clip).toHaveAttribute("aria-selected", "true");
      await press("Redo");
      expect(clip).toHaveAttribute("aria-selected", "false");
    });

    it("places a silent recording on Video 2 without creating audio, then deletes it and removes the row", async () => {
      silent = [OTHER];
      const backend = mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      await user.click(screen.getByText("Track"));
      await user.click(screen.getByRole("menuitem", { name: "Add video track" }));
      picked = OTHER_PATH;
      await addRecording();
      const row = screen.getByRole("listbox", { name: "Video track Video 2" });
      const clip = await within(row).findByRole("option");
      expect(clip).toHaveAttribute("aria-selected", "true");
      expect(clip).not.toHaveAttribute("data-linked");
      expect(within(screen.getByRole("listbox", { name: "Audio track Audio 1" })).queryByRole("option")).toBeNull();
      await press("Lock Video 2");
      expect(clip).toHaveAttribute("aria-selected", "false");
      expect(screen.queryByRole("button", { name: "Delete track clip" })).toBeNull();
      await press("Unlock Video 2");
      fireEvent.pointerDown(clip);
      fireEvent.pointerUp(clip);
      fireEvent.keyDown(document.body, { key: "Delete" });
      expect(within(row).queryByRole("option")).toBeNull();
      await press("Remove Video 2");
      expect(row).not.toBeInTheDocument();
      expect(lastSaved(backend)).toEqual({ version: 1 });
    });

    it("adds and resizes captions in trimmed Video 1 time despite an overlay", async () => {
      const backend = mockBackend(withOverlay([{ id: "c", source: OWN, startMs: 8000, endMs: 12_000, atMs: 1000 }], [{ id: "a", source: OWN, startMs: 3000, endMs: 7000 }]));
      render(<RecordingEditor />);
      await showVideo(OWN);
      const row = screen.getByTestId("caption-track");
      placeAt(row, 500, 20);
      fireEvent.doubleClick(row, { clientX: 150 });
      const cues = () => (lastSaved(backend) as { captions: { cues: unknown[] } }).captions.cues;
      expect(cues()).toEqual([expect.objectContaining({ startMs: 4500, endMs: 6500 })]);
      const edge = screen.getByTestId("caption-edge-end");
      drag(edge, 350, 390);
      expect(cues()).toEqual([expect.objectContaining({ startMs: 4500, endMs: 6900 })]);
      fireEvent.doubleClick(row, { clientX: 450 });
      expect(screen.getByRole("alert")).toHaveTextContent("Captions go on clips on Video 1");
    });

    it("does not add a zoom to an overlay copy when an earlier piece would own it", async () => {
      const backend = mockBackend(withOverlay([{ id: "c", source: OWN, startMs: 0, endMs: 4000, atMs: 4000 }], [{ id: "a", source: OWN, startMs: 0, endMs: 4000 }]));
      render(<RecordingEditor />);
      await showVideo(OWN);
      const timeline = placeTimeline(800, 20);
      tap(timeline, 450);
      const zoom = button("Zoom");
      expect(zoom).toBeDisabled();
      const row = screen.getByTestId("zoom-track");
      placeAt(row, 800, 20);
      fireEvent.doubleClick(row, { clientX: 450 });
      expect(saved(backend)).toHaveLength(0);

      tap(timeline, 50);
      await user.click(zoom);
      expect(lastSaved(backend)).toMatchObject({ zooms: [{ startMs: 500, endMs: 2500 }] });
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.clips[0]).toMatchObject({ zooms: [{ startMs: 500, endMs: 2500 }] });
      expect(plan.clips[1]).toMatchObject({ zooms: [] });
    });

    it("keeps a resized zoom on its overlay copy during the drag and after release", async () => {
      const backend = mockBackend({ version: TRACKS_VERSION,
        zooms: [{ ...AREA_ZOOM, startMs: 4500, endMs: 6500 }],
        tracks: [
          { id: "video-2", name: "Video 2", kind: "video", clips: [{ id: "c", source: OWN, startMs: 3000, endMs: 8000, atMs: 4000 }] },
          { id: "video-1", name: "Video 1", kind: "video", clips: [{ id: "a", source: OWN, startMs: 0, endMs: 4000 }] },
        ],
      });
      render(<RecordingEditor />);
      await showVideo(OWN);
      const row = screen.getByTestId("zoom-track");
      placeAt(row, 900, 20);
      const edge = screen.getByTestId("zoom-edge-start");
      const segment = screen.getByTestId("zoom-segment");
      const original = segment.style.left;
      fireEvent.pointerDown(edge, { clientX: 550 });
      fireEvent.pointerMove(row, { clientX: 450 });
      expect(segment.style.left).toBe(original);
      fireEvent.pointerUp(row, { clientX: 450 });
      expect(saved(backend)).toHaveLength(0);

      fireEvent.pointerDown(edge, { clientX: 550 });
      fireEvent.pointerMove(row, { clientX: 520 });
      fireEvent.pointerUp(row, { clientX: 520 });
      expect(lastSaved(backend)).toMatchObject({ zooms: [{ startMs: 4200, endMs: 6500 }] });
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.clips[0]).toMatchObject({ zooms: [] });
      expect(plan.clips[1]).toMatchObject({ zooms: [{ startMs: 4200, endMs: 6500 }] });
    });

    it("adds and exports a zoom on an overlay-only tail in its source time", async () => {
      const backend = mockBackend(withOverlay([{ id: "c", source: OTHER, startMs: 1000, endMs: 6000, atMs: 4000 }], [JOINED.clips[0]]));
      render(<RecordingEditor />);
      await showVideo(OWN);
      await showVideo(OTHER);
      const timeline = placeTimeline(900, 20);
      tap(timeline, 600);
      await press("Zoom");
      expect(lastSaved(backend)).toMatchObject({ zooms: [{ source: OTHER, startMs: 3000, endMs: 5000 }] });
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.clips[1]).toMatchObject({ source: OTHER, zooms: [{ startMs: 3000, endMs: 5000 }] });
    });

    it("shows the edited zoom span before committing it on an overlay", async () => {
      const backend = mockBackend({ version: TRACKS_VERSION,
        zooms: [{ ...AREA_ZOOM, startMs: 2000, endMs: 3000, focus: { kind: "cursor" } }],
        tracks: [
          { id: "video-2", name: "Video 2", kind: "video", clips: [
            { id: "c", source: OWN, startMs: 1000, endMs: 5000, atMs: 4000 },
            { id: "d", source: OWN, startMs: 6000, endMs: 8000, atMs: 8000 },
          ] },
          { id: "video-1", name: "Video 1", kind: "video", clips: [{ id: "a", source: OWN, startMs: 0, endMs: 1000 }] },
        ],
      });
      render(<RecordingEditor />);
      const video = await showVideo(OWN);
      const row = screen.getByTestId("zoom-track");
      const timeline = screen.getByTestId("timeline-ruler");
      placeAt(row, 1000, 20);
      placeAt(timeline, 1000, 20);
      const edge = screen.getByTestId("zoom-edge-end");
      fireEvent.pointerDown(edge, { button: 0, clientX: 600 });
      fireEvent.pointerMove(row, { clientX: 750 });
      tap(timeline, 675);
      expect(video.style.transform).toContain("scale(2)");
      expect(saved(backend)).toHaveLength(0);
      fireEvent.pointerMove(row, { clientX: 900 });
      fireEvent.pointerUp(row, { clientX: 900 });
      expect(lastSaved(backend)).toMatchObject({ zooms: [{ startMs: 2000, endMs: 5000 }] });
    });

    it("shows the highest video track's clip at each change, with only its own recording's zooms", async () => {
      mockBackend({
        version: TRACKS_VERSION,
        zooms: [{ ...AREA_ZOOM, startMs: 2000, endMs: 4500 }],
        tracks: [
          { id: "video-2", name: "Video 2", kind: "video", clips: [{ id: "c", source: OTHER, startMs: 0, endMs: 2000, atMs: 1000 }] },
          { id: "video-1", name: "Video 1", kind: "video", clips: JOINED.clips },
          { id: "audio-1", name: "Audio 1", kind: "audio", clips: [] },
        ],
      });
      render(<RecordingEditor />);
      const first = await loadSequence();
      const second = await previewVideo(OTHER);
      seekTo(15, 100);
      await waitFor(() => expect(second).toBeVisible());
      expect(first).not.toBeVisible();
      expect(second.style.transform).toBe("none");
      seekTo(32.5, 100);
      await waitFor(() => expect(first).toBeVisible());
      expect(second).not.toBeVisible();
      expect(first.style.transform).toContain("scale(2)");
    });

    it("puts the picture after a ripple delete where the shifted overlay now is", async () => {
      mockBackend(withOverlay([{ id: "c", source: OWN, startMs: 8000, endMs: 10_000, atMs: 4000 }], JOINED.clips));
      render(<RecordingEditor />);
      const first = await loadSequence();
      tap(screen.getByRole("option", { name: `${OWN}, 0:04.0` }), 0);
      fireEvent.keyDown(document.body, { key: "Delete" });
      await waitFor(() => expect(clipOptions()).toHaveLength(1));
      expect(first.currentTime).toBe(8);
    });

    it("lets a sound clip move up to the end of an overlay running past Video 1", async () => {
      const backend = mockBackend(withOverlay([{ id: "c", source: OTHER, startMs: 0, endMs: 4000, atMs: 8000 }], JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 1000, atMs: 0 }]));
      render(<RecordingEditor />);
      await loadSequence();
      await waitFor(() => expect(screen.getByLabelText("Time")).toHaveTextContent("/ 0:12.0"));
      placeAt(screen.getByRole("listbox", { name: "Audio track Audio 1" }), 120, 20);
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:01.0 at 0:00.0` });
      fireEvent.pointerDown(sound, { clientX: 0 });
      fireEvent.pointerMove(sound, { clientX: 105, shiftKey: true });
      fireEvent.pointerUp(sound, { clientX: 105 });
      await waitFor(() => expect(savedTracks(backend)[2].clips[0].atMs).toBe(10_500));
    });

    it("moves a clip dropped on another video track there", async () => {
      const backend = mockBackend({
        version: TRACKS_VERSION,
        tracks: [
          { id: "video-3", name: "Video 3", kind: "video", clips: [] },
          { id: "video-2", name: "Video 2", kind: "video", clips: [{ id: "c", source: OTHER, startMs: 0, endMs: 2000, atMs: 1000 }] },
          { id: "video-1", name: "Video 1", kind: "video", clips: JOINED.clips },
          { id: "audio-1", name: "Audio 1", kind: "audio", clips: [] },
        ],
      });
      render(<RecordingEditor />);
      await loadSequence();
      const rowOf = (name: string) => screen.getByRole("listbox", { name: `Video track ${name}` }).closest(".track-row") as HTMLElement;
      vi.spyOn(rowOf("Video 3"), "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, x: 0, y: 0, width: 100, height: 20, right: 100, bottom: 20, toJSON: () => ({}) } as DOMRect);
      vi.spyOn(rowOf("Video 2"), "getBoundingClientRect").mockReturnValue({ left: 0, top: 20, x: 0, y: 20, width: 100, height: 20, right: 100, bottom: 40, toJSON: () => ({}) } as DOMRect);
      placeAt(screen.getByRole("listbox", { name: "Video track Video 2" }), 100, 20);
      const clip = screen.getByRole("option", { name: `${OTHER}, 0:02.0 at 0:01.0` });
      fireEvent.pointerDown(clip, { clientX: 10, clientY: 30 });
      fireEvent.pointerMove(clip, { clientX: 20, clientY: 10 });
      fireEvent.pointerUp(clip, { clientX: 20, clientY: 10 });
      await waitFor(() => expect(savedTracks(backend)[0]).toMatchObject({ id: "video-3", clips: [{ id: "c", atMs: 2000 }] }));
      expect(savedTracks(backend)[1].clips).toEqual([]);
    });

    it("adds a clip to the selection with Shift-click and links them, or says why it cannot", async () => {
      const backend = mockBackend(withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }]));
      render(<RecordingEditor />);
      await loadSequence();
      const picture = screen.getByRole("option", { name: `${OTHER}, 0:06.0` });
      const first = screen.getByRole("option", { name: `${OWN}, 0:04.0` });
      tap(picture, 0);
      expect(screen.queryByRole("button", { name: "Link" })).not.toBeInTheDocument();
      fireEvent.pointerDown(first, { clientX: 0, shiftKey: true });
      fireEvent.pointerUp(first, { clientX: 0, shiftKey: true });
      await press("Link");
      expect(screen.getByRole("alert")).toHaveTextContent("Link needs two or more clips");
      expect(saved(backend)).toEqual([]);

      tap(picture, 0);
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:04.0` });
      fireEvent.pointerDown(sound, { clientX: 0, shiftKey: true });
      fireEvent.pointerUp(sound, { clientX: 0, shiftKey: true });
      expect(sound).toHaveAttribute("aria-selected", "true");
      await press("Link");
      await waitFor(() => expect(lastSaved(backend)).toEqual(JOINED));
    });

    it("keeps one recording's trim when its sound is unlinked, and plays the sound in step", async () => {
      const backend = mockBackend({ version: 1, trim: { startMs: 1000, endMs: 5000 } }, null, ["microphone"]);
      render(<RecordingEditor />);
      await previewVideo(OWN).then((video) => {
        setVideoMetadata(video, 12, 1920, 1080);
        fireEvent.loadedMetadata(video);
      });
      const sound = await screen.findByRole("option", { name: `${OWN}, 0:04.0 at 0:00.0, linked` });
      tap(sound, 0);
      await press("Unlink");
      await savedWithTracks(backend);
      expect(screen.getByRole("slider", { name: "Trim start" })).toHaveAttribute("aria-valuenow", "1000");
      expect(screen.getByRole("slider", { name: "Trim end" })).toHaveAttribute("aria-valuenow", "5000");
      expect(screen.getByText("Clip 0:04.0")).toBeInTheDocument();
      const unlinked = screen.getByRole("option", { name: `${OWN}, 0:04.0 at 0:00.0` });
      expect(unlinked.style.left).toBe(`${(1000 / 12_000) * 100}%`);
      const placed = vi.spyOn(HTMLMediaElement.prototype, "currentTime", "set");
      seekTo(300, 1200);
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 50));
      });
      const audioTimes = placed.mock.calls.filter((_, index) => placed.mock.contexts[index] instanceof HTMLAudioElement).map(([time]) => time);
      expect(audioTimes[audioTimes.length - 1]).toBeCloseTo(3, 2);
    });

    it("links one recording's sound back to its picture", async () => {
      const backend = mockBackend(null, null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      const select = (name: string) => {
        const sound = screen.getByRole("option", { name });
        tap(sound, 0);
      };
      select(`${OWN}, 0:12.0 at 0:00.0, linked`);
      await press("Unlink");
      await savedWithTracks(backend);
      select(`${OWN}, 0:12.0 at 0:00.0`);
      expect(button("Link")).toBeEnabled();
      await press("Link");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
      expect(screen.getByRole("option", { name: `${OWN}, 0:12.0 at 0:00.0, linked` })).toBeInTheDocument();
    });

    it("keeps one recording's unlinked sound on its own time when the trim start moves", async () => {
      const backend = mockBackend(null, null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      const linked = screen.getByRole("option", { name: `${OWN}, 0:12.0 at 0:00.0, linked` });
      tap(linked, 0);
      await press("Unlink");
      placeAt(screen.getByRole("listbox", { name: "Audio track Audio 1" }), 1200, 22);
      const sound = screen.getByRole("option", { name: `${OWN}, 0:12.0 at 0:00.0` });
      drag(sound, 100, 150);
      await screen.findByRole("option", { name: `${OWN}, 0:12.0 at 0:00.5` });
      const start = screen.getByRole("slider", { name: "Trim start" });
      fireEvent.keyDown(start, { key: "ArrowRight", shiftKey: true });
      fireEvent.keyUp(start, { key: "ArrowRight", shiftKey: true });
      await waitFor(() => expect(screen.getByRole("slider", { name: "Trim start" })).toHaveAttribute("aria-valuenow", "1000"));
      const tracks = savedTracks(backend);
      expect(tracks[0].clips[0]).toMatchObject({ startMs: 1000, endMs: 12_000 });
      expect(tracks[1].clips[0]).toMatchObject({ startMs: 500, endMs: 12_000, atMs: 0 });
      fireEvent.keyDown(start, { key: "ArrowLeft", shiftKey: true });
      fireEvent.keyUp(start, { key: "ArrowLeft", shiftKey: true });
      await waitFor(() => expect(savedTracks(backend)[1].clips[0]).toEqual({ id: expect.any(String), source: OWN, startMs: 0, endMs: 12_000, atMs: 500 }));
    });

    it("drags a trimmed start back out when unlinked sound follows the linked sound", async () => {
      const backend = mockBackend(withTracks([{ id: "a", source: OWN, startMs: 3000, endMs: 6000, link: "L" }], [
        { id: "s", source: OWN, startMs: 3000, endMs: 6000, atMs: 0, link: "L" },
        { id: "t", source: OWN, startMs: 6000, endMs: 9000, atMs: 3000 },
      ]));
      render(<RecordingEditor />);
      await loadVideo();
      placeTimeline(120, 26);
      drag(screen.getByRole("slider", { name: "Trim start" }), 30, 10);
      await waitFor(() => expect(savedTracks(backend)[0].clips).toMatchObject([{ startMs: 1000, endMs: 6000 }]));
      expect(savedTracks(backend)[1].clips).toMatchObject([{ id: "s", startMs: 1000, endMs: 6000, atMs: 0 }, { id: "t", startMs: 6000, endMs: 9000, atMs: 5000 }]);
      const count = saved(backend).length;
      drag(screen.getByRole("slider", { name: "Trim end" }), 60, 80);
      expect(await screen.findByRole("alert")).toHaveTextContent("linked sound over another clip");
      expect(saved(backend)).toHaveLength(count);
    });

    it("drags a trimmed start back out when unlinked sound follows the linked sound", async () => {
      const backend = mockBackend(withTracks([{ id: "a", source: OWN, startMs: 3000, endMs: 6000, link: "L" }], [
        { id: "s", source: OWN, startMs: 3000, endMs: 6000, atMs: 0, link: "L" },
        { id: "t", source: OWN, startMs: 6000, endMs: 9000, atMs: 3000 },
      ]));
      render(<RecordingEditor />);
      await loadVideo();
      placeTimeline(120, 26);
      drag(screen.getByRole("slider", { name: "Trim start" }), 30, 10);
      await waitFor(() => expect(savedTracks(backend)[0].clips).toMatchObject([{ startMs: 1000, endMs: 6000 }]));
      expect(savedTracks(backend)[1].clips).toMatchObject([{ id: "s", startMs: 1000, endMs: 6000, atMs: 0 }, { id: "t", startMs: 6000, endMs: 9000, atMs: 5000 }]);
      const count = saved(backend).length;
      drag(screen.getByRole("slider", { name: "Trim end" }), 60, 80);
      expect(await screen.findByRole("alert")).toHaveTextContent("linked sound over another clip");
      expect(saved(backend)).toHaveLength(count);
    });

    it("draws sound running past the last picture no wider than the timeline", async () => {
      mockBackend(withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 6000 }]));
      render(<RecordingEditor />);
      await loadSequence();
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:06.0` });
      expect(sound.style.left).toBe("60%");
      expect(sound.style.width).toBe("40%");
    });

    it("keeps sound starting past the timeline's end selectable, and drags stop short of the end", async () => {
      const backend = mockBackend(withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 12_000 }]));
      render(<RecordingEditor />);
      await loadSequence();
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:12.0` });
      expect(sound).toHaveAttribute("data-past-end", "true");
      expect(sound.style.width).toBe("6px");
      placeAt(screen.getByRole("listbox", { name: "Audio track Audio 1" }), 1000, 22);
      fireEvent.pointerDown(sound, { clientX: 1000 });
      expect(sound).toHaveAttribute("aria-selected", "true");
      fireEvent.pointerMove(sound, { clientX: 1100 });
      fireEvent.pointerUp(sound, { clientX: 1100 });
      await waitFor(() => expect(savedTracks(backend)[1].clips[0].atMs).toBe(9900));
      expect(screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:09.9` })).not.toHaveAttribute("data-past-end");
    });

    it("stops a drag where one trimmed recording's output ends, as it is saved", async () => {
      const backend = mockBackend(
        withTracks([{ id: "own", source: OWN, startMs: 0, endMs: 8000 }], [{ id: "s", source: OWN, startMs: 0, endMs: 8000, atMs: 0 }]),
        null,
        ["microphone"],
      );
      render(<RecordingEditor />);
      await loadVideo();
      placeAt(screen.getByRole("listbox", { name: "Audio track Audio 1" }), 1200, 22);
      const sound = screen.getByRole("option", { name: `${OWN}, 0:08.0 at 0:00.0` });
      fireEvent.pointerDown(sound, { clientX: 0 });
      fireEvent.pointerMove(sound, { clientX: 1150 });
      expect(screen.getByRole("option", { name: `${OWN}, 0:08.0 at 0:07.9` })).toBeInTheDocument();
      fireEvent.pointerUp(sound, { clientX: 1150 });
      await waitFor(() => expect(savedTracks(backend)[1].clips[0].atMs).toBe(7900));
      expect(screen.getByRole("option", { name: `${OWN}, 0:08.0 at 0:07.9` })).toBeInTheDocument();
    });

    it("drags unlinked sound in time, plays it apart from the muted video, and exports it there", async () => {
      const backend = mockBackend(withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }]));
      render(<RecordingEditor />);
      const video = await loadSequence();
      expect(video.muted).toBe(true);
      expect(document.querySelector('audio[data-clip="s"]')).toBeNull();
      await showVideo(OTHER);
      expect(document.querySelector('audio[data-clip="s"]')).not.toBeNull();
      placeAt(screen.getByRole("listbox", { name: "Audio track Audio 1" }), 1000, 22);
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:04.0` });
      drag(sound, 400, 450);
      await waitFor(() => expect(screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:04.5` })).toBeInTheDocument());
      await waitFor(() => expect(button("Export")).toBeEnabled());
      await press("Export");
      const { plan } = await exportCall(backend);
      expect((plan as { audio: unknown }).audio).toEqual([{ source: OTHER, startMs: 0, endMs: 6000, atMs: 4500 }]);
    });

    const GAP = { id: "g", gapMs: 1000 };

    it("adds a silent recording to a timeline on tracks without giving it sound", async () => {
      const quiet = "Quiet take.mp4";
      silent = [quiet];
      const backend = mockBackend(withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }], "Voice"));
      render(<RecordingEditor />);
      await loadSequence();
      picked = `${RECORDINGS}/${quiet}`;
      await addRecording();
      await waitFor(() => expect(savedTracks(backend)[0]?.clips.some((clip) => clip.source === quiet)).toBe(true));
      const tracks = savedTracks(backend);
      expect(tracks[0].clips.find((clip) => clip.source === quiet)).not.toHaveProperty("link");
      const sounds = tracks.filter((track) => track.kind === "audio").flatMap((track) => track.clips);
      expect(sounds.map((clip) => clip.source)).toEqual([OTHER]);
    });

    it("splits only a selected sound clip, leaving the playhead where it is", async () => {
      mockBackend(withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 3000, atMs: 0 }]));
      render(<RecordingEditor />);
      await loadSequence();
      seekTo(200, 1000);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:02.00 / 0:10.00");
      const sound = screen.getByRole("option", { name: `${OTHER}, 0:03.0 at 0:00.0` });
      tap(sound, 0);
      fireEvent.keyDown(document.body, { key: "s" });
      const row = screen.getByRole("listbox", { name: "Audio track Audio 1" });
      await waitFor(() => expect(within(row).getAllByRole("option")).toHaveLength(2));
      expect(clipOptions()).toHaveLength(2);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:02.00 / 0:10.00");
    });

    it("closes a gap with the sound after it", async () => {
      const backend = mockBackend(withTracks([JOINED.clips[0], GAP, JOINED.clips[1]], [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 5000 }]));
      render(<RecordingEditor />);
      await loadSequence(3);
      tap(screen.getByRole("option", { name: "Gap, 0:01.0" }), 0);
      await press("Delete");
      await waitFor(() => expect(saved(backend)).toHaveLength(1));
      const tracks = savedTracks(backend);
      expect(tracks[1].clips[0].atMs).toBe(4000);
      expect(tracks[0].clips).toHaveLength(2);
    });

    it("closes a gap that unlinked sound lies over, leaving the sound where it is", async () => {
      const backend = mockBackend(withTracks([JOINED.clips[0], GAP, JOINED.clips[1]], [{ id: "s", source: OTHER, startMs: 0, endMs: 2000, atMs: 3500 }]));
      render(<RecordingEditor />);
      await loadSequence(3);
      tap(screen.getByRole("option", { name: "Gap, 0:01.0" }), 0);
      await press("Delete");
      await waitFor(() => expect(savedTracks(backend)[0].clips).toHaveLength(2));
      expect(savedTracks(backend)[1].clips[0].atMs).toBe(3500);
    });

    it("keeps sound playing over a gap, as the export mixes it", async () => {
      const { play } = fakePlayback();
      mockBackend(withTracks([JOINED.clips[0], GAP, JOINED.clips[1]], [{ id: "s", source: OTHER, startMs: 0, endMs: 2000, atMs: 3500 }]));
      render(<RecordingEditor />);
      await loadSequence(3);
      await showVideo(OTHER);
      seekTo(450, 1100);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:04.50 / 0:11.00");
      await press("Play");
      const audio = document.querySelector('audio[data-clip="s"]') as HTMLAudioElement;
      await waitFor(() => expect(play.mock.contexts).toContain(audio));
    });

    it("renames a track with Enter, cancels with Esc, and keeps a saved lock", async () => {
      const locked = withTracks(JOINED.clips, [{ id: "s", source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }]) as { tracks: Record<string, unknown>[] };
      locked.tracks[1].locked = true;
      const backend = mockBackend(locked as unknown as Value);
      render(<RecordingEditor />);
      await loadSequence();
      await user.dblClick(screen.getByText("Audio 1"));
      const field = screen.getByRole("textbox", { name: "Rename Audio 1" });
      await user.clear(field);
      await user.type(field, "Voice");
      fireEvent.keyDown(field, { key: "Enter", keyCode: 229 });
      fireEvent.keyDown(field, { key: "Escape", keyCode: 229 });
      expect(field).toHaveValue("Voice");
      expect(field).toBeInTheDocument();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(savedTracks(backend)[1].name).toBe("Voice"));
      expect(savedTracks(backend)[1].locked).toBe(true);

      await user.dblClick(screen.getByText("Voice"));
      await user.type(screen.getByRole("textbox", { name: "Rename Voice" }), " over{Escape}");
      expect(screen.getByText("Voice")).toBeInTheDocument();
      expect(saved(backend)).toHaveLength(1);

      await user.dblClick(screen.getByText("Video 1"));
      const main = screen.getByRole("textbox", { name: "Rename Video 1" });
      await user.clear(main);
      await user.type(main, "Main picture{Enter}");
      expect(lastSaved(backend)).toMatchObject({ tracks: [{ id: "video-1", name: "Main picture", clips: JOINED.clips }, expect.anything()] });
      expect(button("Lock Main picture")).toBeInTheDocument();
      expect(button("Unlock Voice")).toHaveAttribute("aria-pressed", "true");
    });

    const SOUND_OVER_GAP = withTracks([JOINED.clips[0], { id: "gap", gapMs: 6000 }], [{ id: "other-sound", source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }]);

    it("reopens a recording used only for sound and exports it with noise removal", async () => {
      separate = [OTHER];
      const backend = mockBackend(SOUND_OVER_GAP);
      render(<RecordingEditor />);
      await loadSequence();
      await waitFor(() => expect(document.querySelector('audio[data-clip="other-sound"]')).toHaveAttribute("src"));
      expect(backend.calls).toContainEqual(expect.objectContaining({ cmd: "recording_source", payload: { fileName: OTHER } }));
      expect(screen.getByTestId("recording-stage").querySelector(`video[data-source="${OTHER}"]`)).toBeNull();

      await press("Remove background noise");
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan.removeNoise).toBe(true);
      expect(plan.audio).toEqual([{ source: OTHER, startMs: 0, endMs: 6000, atMs: 4000 }]);
    });

    it("marks a missing recording on Video 2, and its sound", async () => {
      gone = [OTHER];
      mockBackend(withOverlay([{ id: "v", source: OTHER, startMs: 0, endMs: 2000, atMs: 1000, link: "L" }], [{ id: "a", source: OWN, startMs: 0, endMs: 8000 }], [{ id: "s", source: OTHER, startMs: 0, endMs: 2000, atMs: 1000, link: "L" }]));
      render(<RecordingEditor />);
      await showVideo(OWN);
      const marked = await screen.findAllByRole("option", { name: `${OTHER} (missing), 0:02.0 at 0:01.0, linked` });
      expect(marked).toHaveLength(2);
      for (const clip of marked) {
        expect(clip).toHaveAttribute("data-missing", "true");
        expect(clip).toHaveTextContent("Missing: Other take");
      }
    });

    it("marks a missing recording on Video 2, and its sound", async () => {
      gone = [OTHER];
      mockBackend(withOverlay([{ id: "v", source: OTHER, startMs: 0, endMs: 2000, atMs: 1000, link: "L" }], [{ id: "a", source: OWN, startMs: 0, endMs: 8000 }], [{ id: "s", source: OTHER, startMs: 0, endMs: 2000, atMs: 1000, link: "L" }]));
      render(<RecordingEditor />);
      await showVideo(OWN);
      const marked = await screen.findAllByRole("option", { name: `${OTHER} (missing), 0:02.0 at 0:01.0, linked` });
      expect(marked).toHaveLength(2);
      for (const clip of marked) {
        expect(clip).toHaveAttribute("data-missing", "true");
        expect(clip).toHaveTextContent("Missing: Other take");
      }
    });

    it("holds Export back when a recording used only for sound is missing", async () => {
      gone = [OTHER];
      mockBackend(SOUND_OVER_GAP);
      render(<RecordingEditor />);
      await loadSequence();
      const exportButton = button("Export");
      await waitFor(() => expect(exportButton).toHaveAttribute("title", `${OTHER} is missing`));
      expect(exportButton).toBeDisabled();
    });

    it("splits audio under a Video 1 gap", async () => {
      const backend = mockBackend(SOUND_OVER_GAP);
      render(<RecordingEditor />);
      await loadSequence();
      const timeline = placeTimeline(1000, 20);
      tap(timeline, 700);
      expect(screen.getByTestId("recording-fit")).toHaveAttribute("data-gap", "true");
      expect(button("Split")).toBeEnabled();
      fireEvent.keyDown(document.body, { key: "s" });
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({
        tracks: [
          { clips: [{ id: "a", startMs: 1000, endMs: 5000 }, { id: "gap", gapMs: 6000 }] },
          { clips: [{ startMs: 0, endMs: 3000, atMs: 4000 }, { startMs: 3000, endMs: 6000, atMs: 7000 }] },
        ],
      }));
    });

    it("splits the clip under the playhead when another clip is selected", async () => {
      const backend = mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      tap(screen.getByRole("option", { name: `${OWN}, 0:04.0` }), 0);
      seekTo(700, 1000);
      fireEvent.keyDown(document.body, { key: "s" });
      await waitFor(() => expect(clipOptions()).toHaveLength(3));
      const edits = lastSaved(backend) as { clips: { source: string; startMs: number; endMs: number }[] };
      expect(edits.clips.map((clip) => [clip.source, clip.startMs, clip.endMs])).toEqual([
        [OWN, 1000, 5000],
        [OTHER, 0, 3000],
        [OTHER, 3000, 6000],
      ]);
      expect(within(screen.getByRole("listbox", { name: "Audio track Audio 1" })).getAllByRole("option")).toHaveLength(2);
    });

    it("plays a gap as a black box on the frame clock, then the next clip", async () => {
      const clips: Value[] = [
        { id: "a", source: OWN, startMs: 8000, endMs: 12_000 },
        { id: "g", gapMs: 1000 },
        { id: "b", source: OWN, startMs: 0, endMs: 2000 },
      ];
      mockBackend({ version: 3, clips });
      const runFrames = holdFrames();
      let now = 0;
      vi.spyOn(performance, "now").mockImplementation(() => now);
      const { play, pause } = fakePlayback();
      render(<RecordingEditor />);
      const video = await loadSequence(3);
      await press("Play");
      fireEvent.play(video);
      playTo(video, 12);
      Object.defineProperty(video, "paused", { configurable: true, value: true });
      runFrames();
      expect(screen.getByTestId("recording-fit")).toHaveAttribute("data-gap", "true");
      expect(pause).toHaveBeenCalled();
      fireEvent.pause(video);
      expect(button("Pause")).toBeInTheDocument();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:04.00 / 0:07.00");
      now = 500;
      runFrames();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:04.50 / 0:07.00");
      expect(play).toHaveBeenCalledTimes(1);
      now = 1100;
      runFrames();
      expect(screen.getByTestId("recording-fit")).not.toHaveAttribute("data-gap");
      expect(video.currentTime).toBe(0);
      expect(play).toHaveBeenCalledTimes(2);
    });

    it("marks a recording that is gone and holds Export back", async () => {
      gone = [OTHER];
      mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      await waitFor(() => expect(screen.getByRole("option", { name: `${OTHER} (missing), 0:06.0` })).toBeInTheDocument());
      expect(button("Export")).toBeDisabled();
    });
  });

  describe("Suggest edits", () => {
    const PAUSE = { startMs: 3000, endMs: 6000 };
    async function openSuggestions(pauses: { startMs: number; endMs: number }[] = [PAUSE], edits: Value | null = null) {
      heard = { sound: "microphone", pauses, canClean: true, pointer: null };
      const backend = mockBackend(edits, null, ["microphone"], { separateMicrophone: true });
      const { unmount } = render(<RecordingEditor />);
      const video = await loadVideo();
      await press("Suggest edits");
      return { backend, video, unmount };
    }

    const ownTracks = (linked: boolean, name = "Audio 1", locked = false): Value => ({
      version: TRACKS_VERSION,
      tracks: [
        { id: "video-1", name: "Video 1", kind: "video", clips: [{ id: "own", source: OWN, startMs: 0, endMs: 12_000, ...(linked ? { link: "L" } : {}) }] },
        { id: "audio-1", name, kind: "audio", locked, clips: [{ id: "own-sound", source: OWN, startMs: 0, endMs: 12_000, atMs: 0, ...(linked ? { link: "L" } : {}) }] },
      ],
    });

    it("proposes a cut at a pause, and recomputes it at once as the tuning changes, without listening again", async () => {
      const { backend } = await openSuggestions();
      const list = await screen.findByRole("list", { name: "Proposed cuts" });
      expect(within(list).getByRole("checkbox")).toHaveAccessibleName("Cut 0:03.2–0:05.7, Quiet pause with the pointer still");
      expect(list).toHaveTextContent("0:03.2–0:05.72.5 sPreview");
      const slider = (name: string) => screen.getByRole("slider", { name });
      expect(slider("Threshold")).toBeEnabled();
      expect(slider("Threshold")).toHaveValue("-40");
      const minimum = slider("Minimum cut");
      const padding = slider("Keep padding");
      expect(minimum).toHaveValue("1200");
      expect(padding).toHaveValue("250");
      expect(screen.getByText("0.25 s")).toBeInTheDocument();

      fireEvent.change(padding, { target: { value: "500" } });
      expect(button("Listen around 0:03.5–0:05.5")).toBeInTheDocument();
      expect(button("Apply 1 cut (0:02.0)")).toBeInTheDocument();
      fireEvent.change(minimum, { target: { value: "2500" } });
      expect(screen.getByText("No pauses long enough to cut were found.")).toBeInTheDocument();
      expect(list).not.toBeInTheDocument();
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      expect(screen.getByText("2.5 s")).toBeInTheDocument();
      expect(backend.calls.filter((call) => call.cmd === "recording_pauses").map((call) => call.payload)).toEqual([{ fileName: OWN, noiseDb: -40 }]);

      await press("Close");
      await press("Suggest edits");
      expect(await screen.findByRole("button", { name: "Listen around 0:03.2–0:05.7" })).toBeInTheDocument();
      expect(slider("Keep padding")).toHaveValue("250");
    });

    it("applies the chosen cuts in one undo step, and reopens them", async () => {
      const { backend, unmount } = await openSuggestions([PAUSE, { startMs: 8000, endMs: 10_000 }]);
      const boxes = await screen.findAllByRole("checkbox");
      expect(boxes).toHaveLength(2);
      await user.click(boxes[1]);
      await press("Apply 1 cut (0:02.5)");
      await waitFor(() => expect(saved(backend)).toHaveLength(1));
      const edits = lastSaved(backend) as { version: number; clips: { startMs: number; endMs: number }[] };
      expect(edits.version).toBe(2);
      expect(edits.clips.map((clip) => [clip.startMs, clip.endMs])).toEqual([
        [0, 3250],
        [5750, 12_000],
      ]);
      expect(screen.getByText("2 clips, 0:09.5")).toBeInTheDocument();
      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
      expect(button("Undo")).toBeDisabled();
      unmount();

      mockBackend(edits as unknown as Value, null, ["microphone"], { separateMicrophone: true });
      render(<RecordingEditor />);
      await showVideo(OWN);
      await screen.findByText("2 clips, 0:09.5");
    });

    it("plays the original and cleaned sound around a cut", async () => {
      vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:audition");
      vi.spyOn(URL, "revokeObjectURL").mockReturnValue(undefined);
      const { backend } = await openSuggestions();
      await user.click(await screen.findByRole("button", { name: "Cleaned" }));
      await waitFor(() => expect(backend.calls.filter((call) => call.cmd === "recording_audition")).toHaveLength(1));
      expect(backend.calls.find((call) => call.cmd === "recording_audition")?.payload).toEqual({ fileName: OWN, startMs: 1250, endMs: 7750, cleaned: true });
      expect(await screen.findByLabelText("Cleaned audio")).toHaveAttribute("src", "blob:audition");
      await press("Original");
      expect(await screen.findByLabelText("Original audio")).toBeInTheDocument();
      await press("Stop");
      expect(screen.queryByLabelText("Original audio")).not.toBeInTheDocument();
    });

    it("previews the cuts, or one of them, on the linked sound too", async () => {
      fakePlayback();
      await openSuggestions([PAUSE], ownTracks(true, "Voice"));
      const row = screen.getByRole("listbox", { name: "Audio track Voice" });
      expect(within(row).getAllByRole("option")).toHaveLength(1);
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      await waitFor(() => expect(within(row).getAllByRole("option")).toHaveLength(2));
      expect(document.querySelectorAll("audio[data-clip]")).toHaveLength(2);
      await press("Stop preview");
      await waitFor(() => expect(within(row).getAllByRole("option")).toHaveLength(1));

      await press("Preview 0:03.2–0:05.7");
      await waitFor(() => expect(within(row).getAllByRole("option")).toHaveLength(2));
      expect(screen.getByText("Previewing one cut.")).toBeInTheDocument();
    });

    it("says when the cut it previews would be skipped, and plays it uncut", async () => {
      fakePlayback();
      const runFrames = holdFrames();
      const { video } = await openSuggestions([PAUSE], ownTracks(false));
      await user.click(await screen.findByRole("button", { name: "Preview 0:03.2–0:05.7" }));
      const skipped = "Previewing one cut, which is skipped: it overlaps a clip not linked to its picture.";
      expect(await screen.findByText(skipped)).toBeInTheDocument();
      expect(within(screen.getByRole("listbox", { name: "Audio track Audio 1" })).getAllByRole("option")).toHaveLength(1);
      fireEvent.play(video);
      playTo(video, 5.5);
      runFrames();
      runFrames();
      expect(screen.getByText(skipped)).toBeInTheDocument();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:05.50 / 0:12.00");
      playTo(video, 7.8);
      runFrames();
      runFrames();
      expect(screen.queryByText(skipped)).not.toBeInTheDocument();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:07.75 / 0:12.00");
    });

    it.each([
      { sound: "not linked to its picture", edits: () => ownTracks(false), said: "1 skipped: it overlaps an unlinked clip.", alone: "it overlaps a clip not linked to its picture." },
      { sound: "on a locked track", edits: () => ownTracks(true, "Audio 1", true), said: "1 skipped: it would change a locked track.", alone: "it would change a clip on a locked track." },
    ])("says a cut over sound $sound is skipped", async ({ edits, said, alone }) => {
      fakePlayback();
      await openSuggestions([PAUSE], edits());
      expect(await screen.findByText(said)).toBeInTheDocument();
      const list = within(screen.getByRole("list", { name: "Proposed cuts" }));
      expect(list.getByText("Skipped")).toBeInTheDocument();
      expect(list.getByRole("checkbox")).not.toBeChecked();
      expect(list.getByRole("checkbox")).toBeDisabled();
      expect(button("Apply 0 cuts (0:00.0)")).toBeDisabled();
      await press("Preview 0:03.2–0:05.7");
      expect(screen.getByText(`Previewing one cut, which is skipped: ${alone}`)).toBeInTheDocument();
    });

    it("offers only the original for mixed sound", async () => {
      heard = { sound: "mixed", pauses: [PAUSE], canClean: false, pointer: null };
      mockBackend(null, null, ["mixed"]);
      render(<RecordingEditor />);
      await loadVideo();
      await press("Suggest edits");
      expect(await screen.findByRole("button", { name: "Cleaned" })).toBeDisabled();
      expect(button("Original")).toBeEnabled();
      expect(button("Cleaned")).toHaveAttribute("title", "Mixed sound can’t be cleaned");
    });

    it("follows the pointer in a silent demonstration", async () => {
      const points: [number, number][] = Array.from({ length: 720 }, (_, index) => (index >= 120 && index < 420 ? [0.5, 0.5] : [(index % 2) * 0.5, 0.2]));
      heard = { sound: "silent", pauses: [], canClean: false, pointer: { fps: 60, points } };
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      await press("Suggest edits");
      const list = await screen.findByRole("list", { name: "Proposed cuts" });
      expect(within(list).getByRole("checkbox")).toHaveAccessibleName(/Pointer idle/);
      expect(screen.getByText("Silent recording: cuts follow the pointer.")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Original" })).not.toBeInTheDocument();
      expect(screen.getByRole("slider", { name: "Threshold" })).toBeDisabled();
      expect(screen.getByRole("slider", { name: "Minimum cut" })).toBeEnabled();
    });

    it("previews the chosen cuts, refusing any other edit, until stopped", async () => {
      const { pause } = fakePlayback();
      const { backend, video } = await openSuggestions();
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      expect(screen.getByText("2 clips, 0:09.5")).toBeInTheDocument();
      expect(button("Listen around 0:03.2–0:05.7")).toHaveTextContent(/^0:03\.2–0:05\.7$/);
      expect(screen.getByRole("group", { name: "Listen around 0:03.2–0:05.7" })).toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "s" });
      expect(screen.getByText("Stop the preview or apply the suggested cuts before editing.")).toBeInTheDocument();
      expect(button("Export")).toBeDisabled();

      await press("Play");
      fireEvent.play(video);
      pause.mockClear();
      await press("Stop preview");
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(pause).toHaveBeenCalled();
      expect(button("Play")).toBeInTheDocument();
      expect(saved(backend)).toEqual([]);
    });

    it("stays on the picture being previewed when the cuts are applied", async () => {
      const { backend, video } = await openSuggestions();
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      placeAt(screen.getByTestId("timeline-ruler"), 95, 26);
      tap(screen.getByTestId("timeline-ruler"), 50);
      expect(video.currentTime).toBe(7.5);
      await press("Apply 1 cut (0:02.5)");
      expect(saved(backend)).toHaveLength(1);
      expect(video.currentTime).toBe(7.5);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:05.00 / 0:09.50");
      expect(screen.queryByRole("complementary", { name: "Suggested edits" })).not.toBeInTheDocument();
    });

    it("saves captions that finish transcribing during a preview", async () => {
      holdTranscribe = [OWN];
      const { backend } = await openSuggestions();
      await press("Captions");
      await press("Transcribe");
      await waitFor(() => expect(heldTranscribe[OWN]).toBeDefined());
      await press("Suggest edits");
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      await act(async () => heldTranscribe[OWN].resolve({ version: 1, model: "whisper-base", language: "en", segments: [{ startMs: 500, endMs: 1500, text: "Hello", words: [{ text: "Hello", startMs: 500, endMs: 1500 }] }] }));
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([expect.objectContaining({ text: "Hello" })]));
      expect(button("Stop preview")).toBeInTheDocument();
    });

    it("ends a preview with Esc from anywhere in the window, then closes the panel with Esc or Close", async () => {
      fakePlayback();
      const { backend } = await openSuggestions();
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      await press("Play");
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Stop preview" })).not.toBeInTheDocument();
      expect(screen.getByRole("list", { name: "Proposed cuts" })).toBeInTheDocument();

      const panel = screen.getByRole("region", { name: "Suggested edits" });
      await press("Preview");
      fireEvent.keyDown(panel, { key: "Escape" });
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(panel).toBeInTheDocument();
      fireEvent.keyDown(panel, { key: "Escape" });
      expect(panel).not.toBeInTheDocument();

      await press("Suggest edits");
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      expect(screen.getByText("2 clips, 0:09.5")).toBeInTheDocument();
      await press("Close");
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(saved(backend)).toEqual([]);
    });

    it("ends a preview on Undo, changing none of the edits made before it", async () => {
      heard = { sound: "microphone", pauses: [PAUSE], canClean: true, pointer: null };
      const backend = mockBackend(null, null, ["microphone"], { separateMicrophone: true });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Remove background noise");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, removeNoise: true }));
      await press("Suggest edits");
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      await press("Undo");
      expect(saved(backend)).toEqual([{ version: 1, removeNoise: true }]);
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Stop preview" })).not.toBeInTheDocument();
      expect(button("Preview")).toBeInTheDocument();
      expect(screen.queryByText(/Previewing/)).not.toBeInTheDocument();

      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
      await press("Preview");
      expect(button("Redo")).toBeDisabled();
      undoKeys();
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(saved(backend)).toHaveLength(2);
      expect(button("Redo")).toBeEnabled();
    });

    it("lets go of an audition when another cut is chosen, even one still being prepared", async () => {
      vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:audition");
      vi.spyOn(URL, "revokeObjectURL").mockReturnValue(undefined);
      const { backend } = await openSuggestions([PAUSE, { startMs: 8000, endMs: 10_000 }]);
      await user.click(await screen.findByRole("button", { name: "Original" }));
      expect(await screen.findByLabelText("Original audio")).toBeInTheDocument();
      await press("Listen around 0:08.2–0:09.7");
      expect(screen.queryByLabelText("Original audio")).not.toBeInTheDocument();
      expect(backend.calls.filter((call) => call.cmd === "recording_audition")).toHaveLength(1);

      let release: (bytes: ArrayBuffer) => void = () => undefined;
      auditioned = () => new Promise<ArrayBuffer>((resolve) => (release = resolve));
      await press("Listen around 0:03.2–0:05.7");
      await press("Original");
      await screen.findByText("Preparing…");
      await press("Listen around 0:08.2–0:09.7");
      expect(screen.queryByText("Preparing…")).not.toBeInTheDocument();
      await act(async () => release(new ArrayBuffer(4)));
      expect(screen.queryByLabelText("Original audio")).not.toBeInTheDocument();
      expect(button("Original")).toBeEnabled();

      auditioned = () => Promise.reject("ffmpeg stopped");
      await press("Original");
      expect(await screen.findByRole("alert")).toHaveTextContent("ffmpeg stopped");
      await press("Listen around 0:03.2–0:05.7");
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });

    it("says why it could not listen", async () => {
      heard = "ffmpeg is not ready yet";
      mockBackend(null, null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      await press("Suggest edits");
      expect(await screen.findByRole("alert")).toHaveTextContent("ffmpeg is not ready yet");
    });

    const thresholds = (backend: Backend) => backend.calls.filter((call) => call.cmd === "recording_pauses").map((call) => (call.payload as { noiseDb: number }).noiseDb);

    it("listens again at a new Threshold once let go, and drops a late answer for one let go of", async () => {
      const answers: Record<number, (pauses: RecordingPauses) => void> = {};
      heard = (noiseDb) =>
        noiseDb === -40 ? { sound: "microphone", pauses: [PAUSE], canClean: true, pointer: null } : new Promise<RecordingPauses>((resolve) => (answers[noiseDb] = resolve));
      const backend = mockBackend(null, null, ["microphone"], { separateMicrophone: true });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Suggest edits");
      await screen.findByRole("button", { name: "Listen around 0:03.2–0:05.7" });
      const threshold = screen.getByRole("slider", { name: "Threshold" });

      fireEvent.change(threshold, { target: { value: "-50" } });
      expect(screen.getByText("-50 dB")).toBeInTheDocument();
      expect(thresholds(backend)).toEqual([-40]);
      fireEvent.pointerUp(threshold);
      await waitFor(() => expect(thresholds(backend)).toEqual([-40, -50]));
      expect(screen.getByText("Listening for pauses…")).toBeInTheDocument();
      expect(screen.queryByRole("list", { name: "Proposed cuts" })).not.toBeInTheDocument();

      fireEvent.change(threshold, { target: { value: "-30" } });
      fireEvent.keyUp(threshold, { key: "ArrowRight" });
      await waitFor(() => expect(thresholds(backend)).toEqual([-40, -50, -30]));
      await act(async () => answers[-50]({ sound: "microphone", pauses: [PAUSE], canClean: true, pointer: null }));
      expect(screen.getByText("Listening for pauses…")).toBeInTheDocument();
      await act(async () => answers[-30]({ sound: "microphone", pauses: [{ startMs: 8000, endMs: 10_000 }], canClean: true, pointer: null }));
      expect(button("Listen around 0:08.2–0:09.7")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Listen around 0:03.2–0:05.7" })).not.toBeInTheDocument();
      expect(screen.queryByText("Listening for pauses…")).not.toBeInTheDocument();

      fireEvent.change(threshold, { target: { value: "-40" } });
      fireEvent.pointerUp(threshold);
      expect(await screen.findByRole("button", { name: "Listen around 0:03.2–0:05.7" })).toBeInTheDocument();
      fireEvent.change(threshold, { target: { value: "-50" } });
      fireEvent.pointerUp(threshold);
      await waitFor(() => expect(thresholds(backend)).toEqual([-40, -50, -30, -50]));
    });

    it("previews one cut alone, from 2 s before it to 2 s after, then stops", async () => {
      const runFrames = holdFrames();
      const { play, pause } = fakePlayback();
      const { backend, video } = await openSuggestions([PAUSE, { startMs: 8000, endMs: 10_000 }]);
      await user.click(await screen.findByRole("button", { name: "Preview 0:03.2–0:05.7" }));

      expect(screen.getByText("2 clips, 0:09.5")).toBeInTheDocument();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:01.25 / 0:09.50");
      expect(video.currentTime).toBe(1.25);
      expect(play).toHaveBeenCalled();
      expect(button("Stop preview of 0:03.2–0:05.7")).toBeInTheDocument();
      expect(screen.getByText("Previewing one cut.")).toBeInTheDocument();

      fireEvent.play(video);
      playTo(video, 3.25);
      runFrames();
      expect(video.currentTime).toBe(5.75);
      playTo(video, 7.8);
      runFrames();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:05.30 / 0:09.50");
      runFrames();
      expect(pause).toHaveBeenCalled();
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:07.75 / 0:12.00");
      expect(button("Preview 0:03.2–0:05.7")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Stop preview" })).not.toBeInTheDocument();
      expect(saved(backend)).toEqual([]);
    });

    it("stops a cut's own preview from its row, and playback with it", async () => {
      const { pause } = fakePlayback();
      const { video } = await openSuggestions();
      await user.click(await screen.findByRole("button", { name: "Preview 0:03.2–0:05.7" }));
      expect(screen.getByText("2 clips, 0:09.5")).toBeInTheDocument();
      fireEvent.play(video);
      expect(button("Pause")).toBeInTheDocument();
      pause.mockClear();
      await press("Stop preview of 0:03.2–0:05.7");
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(button("Preview 0:03.2–0:05.7")).toBeInTheDocument();
      expect(pause).toHaveBeenCalled();
      expect(button("Play")).toBeInTheDocument();
    });

    it("hatches the proposals on the clip track, ticked or not, and finds a row from its stretch", async () => {
      heard = { sound: "microphone", pauses: [PAUSE, { startMs: 8000, endMs: 10_000 }], canClean: true, pointer: null };
      mockBackend(null, null, ["microphone"], { separateMicrophone: true });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Suggest edits");
      const first = await screen.findByRole("button", { name: "Proposed cut 0:03.2–0:05.7" });
      expect(first).toHaveAttribute("data-chosen", "true");
      expect(first).toHaveAttribute("data-focus", "true");
      expect(first.style.left).toBe(`${(3250 / 12_000) * 100}%`);
      expect(first.style.width).toBe(`${(2500 / 12_000) * 100}%`);
      expect(screen.getByTestId("trim-strip")).toContainElement(first);

      const list = screen.getByRole("list", { name: "Proposed cuts" });
      await user.click(within(list).getAllByRole("checkbox")[1]);
      const second = button("Proposed cut 0:08.2–0:09.7, not ticked");
      expect(second).toHaveAttribute("data-chosen", "false");
      await user.click(second);
      expect(within(list).getAllByRole("listitem")[1]).toHaveAttribute("data-focus", "true");
      expect(screen.getByRole("group", { name: "Listen around 0:08.2–0:09.7" })).toBeInTheDocument();
      expect(second).toHaveAttribute("data-focus", "true");
      expect(first).not.toHaveAttribute("data-focus");

      await press("Preview");
      expect(screen.queryByRole("button", { name: /^Proposed cut/ })).not.toBeInTheDocument();
      await press("Stop preview");
      expect(button("Proposed cut 0:03.2–0:05.7")).toBeInTheDocument();
      await press("Close");
      expect(screen.queryByRole("button", { name: /^Proposed cut/ })).not.toBeInTheDocument();
    });

    it("ends a cut's own preview when the sequence runs out before 2 s after the cut", async () => {
      const runFrames = holdFrames();
      fakePlayback();
      const { video } = await openSuggestions([{ startMs: 8000, endMs: 11_300 }]);
      await user.click(await screen.findByRole("button", { name: "Preview 0:08.2–0:11.0" }));
      expect(screen.getByText("2 clips, 0:09.2")).toBeInTheDocument();
      fireEvent.play(video);
      playTo(video, 8.3);
      runFrames();
      expect(video.currentTime).toBe(11.05);
      playTo(video, 12);
      runFrames();
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Stop preview" })).not.toBeInTheDocument();
      expect(button("Export")).toBeEnabled();
    });

    it("trims a lone clip under the hatches", async () => {
      const { backend } = await openSuggestions();
      await screen.findByRole("button", { name: "Proposed cut 0:03.2–0:05.7" });
      placeTimeline(120, 48);
      drag(screen.getByRole("slider", { name: "Trim start" }), 0, 10);
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1, trim: { startMs: 1000, endMs: 12_000 } }));
      const moved = await screen.findByRole("button", { name: "Proposed cut 0:02.2–0:04.7" });
      expect(moved.style.left).toBe(`${(3250 / 12_000) * 100}%`);
    });

    it("previews an edge cut of a lone clip, kept with no padding, in the recording's own time", async () => {
      const runFrames = holdFrames();
      const { play } = fakePlayback();
      const { video } = await openSuggestions([{ startMs: 0, endMs: 2000 }]);
      fireEvent.change(await screen.findByRole("slider", { name: "Keep padding" }), { target: { value: "0" } });
      await press("Preview 0:00.0–0:02.0");
      expect(screen.getByText("Clip 0:10.0")).toBeInTheDocument();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:00.00 / 0:10.00");
      expect(video.currentTime).toBe(2);
      expect(play).toHaveBeenCalled();
      fireEvent.play(video);
      playTo(video, 4.1);
      runFrames();
      runFrames();
      expect(screen.getByText("Clip 0:12.0")).toBeInTheDocument();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:04.00 / 0:12.00");
    });

    it("ends a cut's own preview on the clip it was proposed on, even a duplicated one", async () => {
      heard = { sound: "microphone", pauses: [{ startMs: 2000, endMs: 4000 }], canClean: true, pointer: null };
      const runFrames = holdFrames();
      fakePlayback();
      const clips = [
        { id: "a", source: OWN, startMs: 0, endMs: 6000 },
        { id: "b", source: OWN, startMs: 0, endMs: 6000 },
      ];
      mockBackend({ version: 2, clips });
      render(<RecordingEditor />);
      const video = await loadSequence(2);
      await press("Suggest edits");
      await screen.findByRole("list", { name: "Proposed cuts" });
      const previews = screen.getAllByRole("button", { name: /^Preview 0:0[28]\.2–0:0[39]\.7$/ });
      expect(previews).toHaveLength(2);
      await user.click(previews[1]);
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:06.25 / 0:10.50");
      fireEvent.play(video);
      playTo(video, 2.3);
      runFrames();
      expect(video.currentTime).toBe(3.75);
      playTo(video, 5.8);
      runFrames();
      runFrames();
      expect(screen.getByLabelText("Time")).toHaveTextContent("0:11.75 / 0:12.00");
      expect(screen.queryByRole("button", { name: "Stop preview" })).not.toBeInTheDocument();
    });

    it("does not set another recording playing when a preview stops", async () => {
      heard = { sound: "microphone", pauses: [PAUSE], canClean: true, pointer: null };
      const { play } = fakePlayback();
      mockBackend(JOINED, null, ["microphone"], { separateMicrophone: true });
      render(<RecordingEditor />);
      const first = await loadSequence(2);
      const second = await previewVideo(OTHER);
      await press("Suggest edits");
      await user.click(await screen.findByRole("button", { name: "Preview" }));
      expect(screen.getByLabelText("Time")).toHaveTextContent("/ 0:08.2");
      seekTo(37, 100);
      setVideoMetadata(second, 6, 720, 720);
      fireEvent.canPlay(second);
      await press("Play");
      fireEvent.play(second);
      const played = play.mock.calls.length;
      await press("Stop preview");
      fireEvent.canPlay(first);
      expect(play.mock.calls.length).toBe(played);
      expect(button("Play")).toBeInTheDocument();
    });
  });

  describe("waveform lanes", () => {
    const lanes = () => screen.queryAllByRole("group", { name: / waveform$/ }).map((lane) => lane.getAttribute("aria-label"));
    const lane = (name: string) => screen.getByRole("group", { name: `${name} waveform` });
    const waveformCalls = (backend: Backend) => backend.calls.filter((call) => call.cmd === "recording_waveform").map((call) => call.payload);
    it("draws a lane for each source kept apart, from the opened recording's own sound", async () => {
      stubCanvas([]);
      const backend = mockBackend(null, null, ["microphone", "system"]);
      render(<RecordingEditor />);
      await loadVideo();
      layOutTimeline();
      expect(lanes()).toEqual(["Microphone waveform", "System sound waveform"]);
      expect(screen.getByText("Microphone · System sound")).toBeInTheDocument();
      expect(screen.queryByText("Mixed sound")).not.toBeInTheDocument();
      await waitFor(() => expect(lane("System sound")).toHaveAttribute("data-state", "ready"));
      expect(lane("Microphone")).toHaveAttribute("data-state", "ready");
      expect(waveformCalls(backend)).toEqual(
        expect.arrayContaining([
          { fileName: OWN, audio: 0 },
          { fileName: OWN, audio: 1 },
        ]),
      );
      expect(waveformCalls(backend)).toHaveLength(2);
      expect(lane("Microphone").querySelector("canvas")).toHaveAttribute("data-bars", "50");
    });

    const SHIFTED = [{ id: "s", source: OWN, startMs: 0, endMs: 6000, atMs: 6000 }];

    it.each([
      { sound: "unlinked, shifted sound at its place on Audio 1, not its picture's", edits: withTracks([{ id: "a", source: OWN, startMs: 0, endMs: 12_000 }], SHIFTED) },
      { sound: "the sound over an overlay-only tail past Video 1", edits: withOverlay([{ id: "v", source: OWN, startMs: 6000, endMs: 12_000, atMs: 6000 }], [{ id: "a", source: OWN, startMs: 0, endMs: 6000 }], SHIFTED) },
    ])("draws $sound", async ({ edits }) => {
      stubCanvas([]);
      mockBackend(edits, null, ["microphone"]);
      render(<RecordingEditor />);
      await showVideo(OWN);
      layOutTimeline();
      await waitFor(() => expect(lane("Microphone")).toHaveAttribute("data-state", "ready"));
      expect(lane("Microphone").querySelector("canvas")).toHaveAttribute("data-bars", "25");
    });

    it("redraws a lane only when what it shows changes, not as the playhead moves", async () => {
      stubCanvas([]);
      mockBackend(null, null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      layOutTimeline();
      await waitFor(() => expect(lane("Microphone")).toHaveAttribute("data-state", "ready"));
      const canvas = lane("Microphone").querySelector("canvas") as HTMLCanvasElement;
      const draws = () => vi.mocked(HTMLCanvasElement.prototype.getContext).mock.contexts.filter((context) => context === canvas).length;
      await waitFor(() => expect(draws()).toBeGreaterThan(0));
      const before = draws();
      seekTo(50, 100);
      await waitFor(() => expect(screen.getByLabelText("Time")).toHaveTextContent(/^0:06/));
      expect(draws()).toBe(before);
      fireEvent.keyDown(screen.getByRole("separator", { name: "Waveform height" }), { key: "ArrowDown" });
      expect(draws()).toBe(before + 1);
    });

    it("draws over all the track the timeline shows when zoomed, the side padding's share included", async () => {
      mockBackend(null, null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      const scroller = layOutTimeline();
      const canvas = () => lane("Microphone").querySelector("canvas") as HTMLCanvasElement;
      await waitFor(() => expect(lane("Microphone")).toHaveAttribute("data-state", "ready"));
      expect(canvas().style.width).toBe("100px");
      await press("Zoom in");
      expect(screen.getByTestId("timeline-content").dataset.zoom).toBe("2");
      await waitFor(() => expect(canvas().style.width).toBe(`${100 + SIDE_PAD}px`));
      expect(canvas()).toHaveAttribute("data-bars", "58");
      scroller.scrollLeft = 50;
      fireEvent.scroll(scroller);
      await waitFor(() => expect(canvas().style.width).toBe(`${100 + SIDE_PAD * 2}px`));
      expect(canvas()).toHaveAttribute("data-bars", "66");
      scroller.scrollLeft = 100;
      fireEvent.scroll(scroller);
      await waitFor(() => expect(canvas().style.width).toBe(`${100 + SIDE_PAD}px`));
      expect(canvas()).toHaveAttribute("data-bars", "58");
    });

    it("names mixed sound on its lane and in the status bar, with why it can only be edited together", async () => {
      mockBackend(null, null, ["mixed"]);
      render(<RecordingEditor />);
      await loadVideo();
      expect(lanes()).toEqual(["Mixed sound waveform"]);
      const why = "Microphone and system sound in one track";
      expect(within(lane("Mixed sound")).getByText("Mixed sound")).toHaveAttribute("title", why);
      expect(within(screen.getByRole("contentinfo")).getByText("Mixed sound")).toHaveAttribute("title", why);
    });

    it("draws nothing for a silent recording, nor names any sound", async () => {
      const backend = mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      expect(lanes()).toEqual([]);
      expect(screen.queryByRole("separator", { name: "Waveform height" })).not.toBeInTheDocument();
      expect(waveformCalls(backend)).toEqual([]);
      expect(screen.queryByText(/Microphone|System sound|Mixed sound/)).not.toBeInTheDocument();
    });

    it("draws each clip of a joined sequence from its own recording, and leaves the gap empty", async () => {
      stubCanvas([]);
      sourceAudio = { [OTHER]: ["mixed"] };
      const backend = mockBackend(
        {
          version: 3,
          clips: [
            { id: "a", source: OWN, startMs: 1000, endMs: 5000 },
            { id: "g", gapMs: 1500 },
            { id: "b", source: OTHER, startMs: 0, endMs: 6000 },
          ],
        },
        null,
        ["microphone"],
      );
      render(<RecordingEditor />);
      await previewVideo(OWN);
      await waitFor(() => expect(lanes()).toEqual(["Microphone waveform", "Mixed sound waveform"]));
      layOutTimeline();
      await waitFor(() => expect(lane("Mixed sound")).toHaveAttribute("data-state", "ready"));
      await waitFor(() => expect(lane("Microphone")).toHaveAttribute("data-state", "ready"));
      expect(waveformCalls(backend)).toEqual(
        expect.arrayContaining([
          { fileName: OWN, audio: 0 },
          { fileName: OTHER, audio: 0 },
        ]),
      );
      expect(lane("Microphone").querySelector("canvas")).toHaveAttribute("data-bars", "18");
      expect(lane("Mixed sound").querySelector("canvas")).toHaveAttribute("data-bars", "27");
    });

    it("shows a placeholder until the peaks arrive", async () => {
      let release: (peaks: ArrayBuffer) => void = () => undefined;
      waveform = () => new Promise((resolve) => (release = resolve));
      mockBackend(null, null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      await waitFor(() => expect(lane("Microphone")).toHaveAttribute("data-state", "loading"));
      expect(within(lane("Microphone")).getByText("Reading sound…")).toBeInTheDocument();
      await act(async () => release(PEAKS()));
      await waitFor(() => expect(lane("Microphone")).toHaveAttribute("data-state", "ready"));
      expect(within(lane("Microphone")).queryByText("Reading sound…")).not.toBeInTheDocument();
    });

    it("says why a waveform is unavailable, and asks for it again once ffmpeg is ready", async () => {
      let ready = false;
      waveform = () => (ready ? PEAKS() : Promise.reject("ffmpeg is not ready yet; see Settings → Recording, then try again"));
      const backend = mockBackend(null, null, ["microphone"]);
      render(<RecordingEditor />);
      await loadVideo();
      const status = await within(lane("Microphone")).findByText("Waveform unavailable");
      expect(status).toHaveAttribute("title", expect.stringContaining("ffmpeg is not ready yet"));
      expect(lane("Microphone")).toHaveAttribute("data-state", "failed");
      expect(status.closest(".waveform-view")).not.toBeNull();

      ready = true;
      await act(async () => emit("ffmpeg-status", { state: "ready", path: "/usr/bin/ffmpeg", encoder: "libx264" }));
      await waitFor(() => expect(lane("Microphone")).toHaveAttribute("data-state", "ready"));
      expect(screen.queryByText("Waveform unavailable")).not.toBeInTheDocument();
      expect(waveformCalls(backend)).toHaveLength(2);
    });

    it("changes every lane's height by dragging or with the arrow keys", async () => {
      mockBackend(null, null, ["microphone", "system"]);
      render(<RecordingEditor />);
      await loadVideo();
      const separator = screen.getByRole("separator", { name: "Waveform height" });
      const heights = () => [lane("Microphone").style.height, lane("System sound").style.height];
      expect(separator).toHaveAttribute("aria-valuenow", "32");
      expect(heights()).toEqual(["32px", "32px"]);
      fireEvent.keyDown(separator, { key: "ArrowDown" });
      expect(heights()).toEqual(["40px", "40px"]);
      for (let i = 0; i < 5; i++) fireEvent.keyDown(separator, { key: "ArrowUp" });
      expect(separator).toHaveAttribute("aria-valuenow", "24");
      fireEvent.keyDown(separator, { key: "End" });
      expect(separator).toHaveAttribute("aria-valuenow", "120");
      fireEvent.pointerDown(separator, { clientY: 200, pointerId: 1 });
      fireEvent.pointerMove(separator, { clientY: 170, pointerId: 1 });
      fireEvent.pointerUp(separator, { clientY: 170, pointerId: 1 });
      expect(heights()).toEqual(["90px", "90px"]);
      fireEvent.pointerMove(separator, { clientY: 100, pointerId: 1 });
      expect(separator).toHaveAttribute("aria-valuenow", "90");
    });
  });

  describe("Captions", () => {
    const said = (text: string, startMs: number, endMs: number): Transcript => {
      const words = text.split(" ");
      const step = (endMs - startMs) / words.length;
      return {
        version: 1,
        model: "whisper-base",
        language: "en",
        segments: [{ startMs, endMs, text, words: words.map((word, index) => ({ text: word, startMs: startMs + index * step, endMs: startMs + (index + 1) * step })) }],
      };
    };
    const TWICE = [
      { id: "a", source: OWN, startMs: 1000, endMs: 5000 },
      { id: "c", source: OWN, startMs: 2000, endMs: 6000 },
    ];
    const HELLO = { id: "q", startMs: 2500, endMs: 3500, text: "Hello" };

    it("transcribes every recording in a joined sequence into tagged cues, and asks before replacing them", async () => {
      spoken = { [OWN]: said("Hello there", 1500, 3000), [OTHER]: said("Second take", 500, 2000) };
      const backend = mockBackend({ version: 2, clips: JOINED.clips });
      render(<RecordingEditor />);
      await loadSequence();
      await press("Captions");
      const panel = screen.getByRole("dialog", { name: "Captions" });
      await waitFor(() => expect(panel).toHaveTextContent("downloads the speech model once, 290 MB"));
      await press("Transcribe");
      await waitFor(() =>
        expect(lastSaved(backend)).toEqual({
          version: CAPTIONS_VERSION,
          clips: JOINED.clips,
          captions: {
            burnIn: true,
            cues: [
              { id: expect.any(String), source: OTHER, startMs: 500, endMs: 2000, text: "Second take", spoken: { startMs: 500, endMs: 2000, text: "Second take" } },
              { id: expect.any(String), startMs: 1500, endMs: 3000, text: "Hello there", spoken: { startMs: 1500, endMs: 3000, text: "Hello there" } },
            ],
          },
        }),
      );
      expect(backend.calls.filter(({ cmd }) => cmd === "recording_transcribe").map(({ payload }) => payload)).toEqual([{ source: OWN }, { source: OTHER }]);
      expect(screen.getAllByTestId("caption-cue").map((cue) => cue.getAttribute("aria-label"))).toEqual([
        "Caption “Hello there”, 0:00.5 to 0:02.0",
        "Caption “Second take”, 0:04.5 to 0:06.0",
      ]);

      await press("Transcribe");
      expect(screen.getByRole("dialog", { name: "Captions" })).toHaveTextContent("Replace the 2 captions");
      await press("Keep them");
      expect(backend.calls.filter(({ cmd }) => cmd === "recording_transcribe")).toHaveLength(2);
      await press("Transcribe");
      spoken = { [OWN]: said("Hello again", 1500, 3000) };
      await press("Replace captions");
      await waitFor(() => expect(backend.calls.filter(({ cmd }) => cmd === "recording_transcribe")).toHaveLength(4));
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([{ id: expect.any(String), startMs: 1500, endMs: 3000, text: "Hello again", spoken: { startMs: 1500, endMs: 3000, text: "Hello again" } }]));
    });

    it("shows progress, and on Cancel keeps the captions of the recordings already transcribed", async () => {
      spoken = { [OWN]: said("Hello there", 1500, 3000) };
      holdTranscribe = [OTHER];
      const backend = mockBackend({ version: 2, clips: JOINED.clips });
      render(<RecordingEditor />);
      await loadSequence();
      await press("Captions");
      await press("Transcribe");
      await waitFor(() => expect(heldTranscribe[OTHER]).toBeDefined());
      await act(() => emit("recording-transcribe-progress", { source: OTHER, stage: "download", done: 25, total: 100 }));
      expect(screen.getByRole("dialog", { name: "Captions" })).toHaveTextContent("Downloading the speech model… 25%");
      await act(() => emit("recording-transcribe-progress", { source: OTHER, stage: "transcribe", done: 500, total: 1000 }));
      expect(screen.getByRole("dialog", { name: "Captions" })).toHaveTextContent("Transcribing… 50%");
      expect(screen.getByRole("progressbar", { name: "Transcribe progress" })).toHaveAttribute("aria-valuenow", "50");

      refused = { recording_transcribe_cancel: "whisper is not answering" };
      await press("Cancel");
      expect(await screen.findByText("Could not cancel: whisper is not answering")).toBeInTheDocument();
      refused = {};
      await press("Cancel");
      expect(button("Cancelling…")).toBeDisabled();
      expect(backend.calls.some(({ cmd }) => cmd === "recording_transcribe_cancel")).toBe(true);
      await act(async () => heldTranscribe[OTHER].reject("Transcribing cancelled"));
      await waitFor(() => expect(screen.getByRole("dialog", { name: "Captions" })).toHaveTextContent("Transcribing cancelled"));
      expect(screen.queryByRole("progressbar", { name: "Transcribe progress" })).not.toBeInTheDocument();
      expect(lastSaved(backend)).toEqual({
        version: CAPTIONS_VERSION,
        clips: JOINED.clips,
        captions: { burnIn: true, cues: [{ id: expect.any(String), startMs: 1500, endMs: 3000, text: "Hello there", spoken: { startMs: 1500, endMs: 3000, text: "Hello there" } }] },
      });
    });

    it("stops before the next recording when Cancel is pressed between two", async () => {
      holdTranscribe = [OWN];
      const backend = mockBackend({ version: 2, clips: JOINED.clips });
      render(<RecordingEditor />);
      await loadSequence();
      await press("Captions");
      await press("Transcribe");
      await waitFor(() => expect(heldTranscribe[OWN]).toBeDefined());
      await press("Cancel");
      await act(async () => heldTranscribe[OWN].resolve(said("Hello there", 1500, 3000)));
      await waitFor(() => expect(screen.getByRole("dialog", { name: "Captions" })).toHaveTextContent("Transcribing cancelled"));
      expect(backend.calls.filter(({ cmd }) => cmd === "recording_transcribe").map(({ payload }) => payload)).toEqual([{ source: OWN }]);
      expect(savedCaptions(backend)).toEqual({ burnIn: true, cues: [{ id: expect.any(String), startMs: 1500, endMs: 3000, text: "Hello there", spoken: { startMs: 1500, endMs: 3000, text: "Hello there" } }] });
    });

    it("asks before replacing captions added while it transcribed, and keeps them when it is cancelled", async () => {
      holdTranscribe = [OWN, OTHER];
      const backend = mockBackend({ version: 2, clips: JOINED.clips });
      render(<RecordingEditor />);
      await loadSequence();
      const transcribeFirst = async () => {
        await press("Transcribe");
        await waitFor(() => expect(heldTranscribe[OWN]).toBeDefined());
      };
      const finish = async (source: string, text: string) => {
        await waitFor(() => expect(heldTranscribe[source]).toBeDefined());
        await act(async () => heldTranscribe[source].resolve(said(text, 1500, 3000)));
      };
      await press("Captions");
      await transcribeFirst();
      const track = screen.getByTestId("caption-track");
      placeAt(track, 1000, 26);
      fireEvent.pointerDown(document.body);
      fireEvent.doubleClick(track, { clientX: 100 });
      const field = screen.getByRole("textbox", { name: "Caption text" });
      fireEvent.change(field, { target: { value: "Mine" } });
      fireEvent.keyDown(field, { key: "Enter" });
      const mine = [{ id: expect.any(String), startMs: 2000, endMs: 4000, text: "Mine" }];
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual(mine));
      await finish(OWN, "Hello there");
      await finish(OTHER, "Second take");
      expect(await screen.findByRole("dialog", { name: "Captions" })).toHaveTextContent("Replace the 1 caption with new ones?");
      expect(savedCaptions(backend)?.cues).toEqual(mine);

      heldTranscribe = {};
      await press("Replace captions");
      fireEvent.change(field, { target: { value: "Mine too" } });
      await finish(OWN, "Hello there");
      await waitFor(() => expect(heldTranscribe[OTHER]).toBeDefined());
      await act(async () => heldTranscribe[OTHER].reject("Transcribing cancelled"));
      expect(await screen.findByText("Transcribing cancelled. The captions you changed meanwhile were kept.")).toBeInTheDocument();
      expect(savedCaptions(backend)?.cues).toEqual(mine);
      expect(field).toHaveValue("Mine too");
    });

    it("says why transcribing failed, replacing only the captions of the recordings it got through", async () => {
      spoken = { [OWN]: said("Hello there", 1500, 3000) };
      holdTranscribe = [OTHER];
      const mine = { id: "m", startMs: 3500, endMs: 4500, text: "Mine" };
      const theirs = { id: "t", source: OTHER, startMs: 500, endMs: 2000, text: "Theirs" };
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: JOINED.clips, captions: { burnIn: true, cues: [theirs, mine] } });
      render(<RecordingEditor />);
      await loadSequence();
      await press("Captions");
      await press("Transcribe");
      await press("Replace captions");
      await waitFor(() => expect(heldTranscribe[OTHER]).toBeDefined());
      await act(async () => heldTranscribe[OTHER].reject("the model is damaged"));
      expect(await screen.findByText("Could not transcribe: the model is damaged")).toBeInTheDocument();
      expect(savedCaptions(backend)?.cues).toEqual([theirs, { id: expect.any(String), startMs: 1500, endMs: 3000, text: "Hello there", spoken: { startMs: 1500, endMs: 3000, text: "Hello there" } }]);
      expect(button("Transcribe")).toBeEnabled();
    });

    it("reads a saved transcript instead of transcribing its recording again", async () => {
      transcripts = { [OWN]: said("Saved words", 1500, 3000) };
      spoken = { [OTHER]: said("Second take", 500, 2000) };
      const backend = mockBackend({ version: 2, clips: JOINED.clips });
      render(<RecordingEditor />);
      await loadSequence();
      await press("Captions");
      await press("Transcribe");
      await waitFor(() =>
        expect(savedCaptions(backend)).toEqual({
          burnIn: true,
          cues: [
            { id: expect.any(String), source: OTHER, startMs: 500, endMs: 2000, text: "Second take", spoken: { startMs: 500, endMs: 2000, text: "Second take" } },
            { id: expect.any(String), startMs: 1500, endMs: 3000, text: "Saved words", spoken: { startMs: 1500, endMs: 3000, text: "Saved words" } },
          ],
        }),
      );
      expect(backend.calls.filter(({ cmd }) => cmd === "recording_transcribe").map(({ payload }) => payload)).toEqual([{ source: OTHER }]);
    });

    it("moves and resizes a clipped showing without losing its hidden part", async () => {
      const cue = { id: "q", startMs: 1500, endMs: 3000, text: "Hello" };
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: TWICE, captions: { burnIn: true, cues: [cue] } });
      render(<RecordingEditor />);
      await loadSequence();
      const track = screen.getByTestId("caption-track");
      placeAt(track, 80, 26);
      const second = () => screen.getAllByTestId("caption-cue")[1];
      expect(second()).toHaveAttribute("aria-label", "Caption “Hello”, 0:04.0 to 0:05.0");
      const end = screen.getAllByTestId("caption-edge-end")[1];
      drag(end, 50, 52);
      await waitFor(() => expect(savedCaptions(backend)).toEqual({ burnIn: true, cues: [{ ...cue, endMs: 3200 }] }));

      act(() => second().focus());
      fireEvent.keyDown(second(), { key: "ArrowRight" });
      await waitFor(() => expect((savedCaptions(backend)!).cues[0].startMs).toBeGreaterThan(1500));
      const moved = (savedCaptions(backend)!).cues[0];
      expect(moved.endMs - moved.startMs).toBe(1700);
    });

    it("says when there is no sound to transcribe", async () => {
      const backend = mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      await press("Captions");
      expect(button("Save subtitles…")).toBeDisabled();
      await press("Transcribe");
      await waitFor(() => expect(screen.getByRole("dialog", { name: "Captions" })).toHaveTextContent("No sound to transcribe"));
      expect(saved(backend)).toEqual([]);
    });

    it("stops a moved or resized cue at its neighbours", async () => {
      const a = { id: "a", startMs: 1000, endMs: 2000, text: "One" };
      const b = { id: "b", startMs: 3000, endMs: 4000, text: "Two" };
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [a, b] } });
      render(<RecordingEditor />);
      await loadVideo();
      placeAt(screen.getByTestId("caption-track"), 120, 26);
      const startOfB = screen.getAllByTestId("caption-edge-start")[1];
      drag(startOfB, 30, 5);
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([a, { ...b, startMs: 2000 }]));

      const cueB = () => screen.getAllByTestId("caption-cue")[1];
      drag(cueB(), 30, 80);
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([a, { ...b, startMs: 7000, endMs: 9000 }]));

      const cueA = screen.getAllByTestId("caption-cue")[0];
      drag(cueA, 15, 100);
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([{ ...a, startMs: 6000, endMs: 7000 }, { ...b, startMs: 7000, endMs: 9000 }]));
    });

    it("moves, edits, deletes and adds cues on the caption row", async () => {
      const cue = { id: "q", startMs: 2000, endMs: 4000, text: "Hello" };
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [cue] } });
      render(<RecordingEditor />);
      await loadVideo();
      const track = screen.getByTestId("caption-track");
      placeAt(track, 120, 26);
      const segment = screen.getByTestId("caption-cue");
      drag(segment, 25, 45);
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [{ ...cue, startMs: 4000, endMs: 6000 }] } }));

      fireEvent.doubleClick(screen.getByTestId("caption-cue"));
      const field = screen.getByRole("textbox", { name: "Caption text" });
      expect(field).toHaveFocus();
      fireEvent.change(field, { target: { value: "Oops" } });
      fireEvent.keyDown(field, { key: "Escape" });
      expect(field).toHaveValue("Hello");
      expect(saved(backend)).toHaveLength(1);
      fireEvent.change(field, { target: { value: "Hello, world" } });
      fireEvent.keyDown(field, { key: "Enter" });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [{ ...cue, startMs: 4000, endMs: 6000, text: "Hello, world" }] } }));

      fireEvent.keyDown(screen.getByTestId("caption-cue"), { key: "Delete" });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
      expect(screen.queryByTestId("caption-cue")).not.toBeInTheDocument();

      fireEvent.doubleClick(track, { clientX: 30 });
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [{ id: expect.any(String), startMs: 3000, endMs: 5000, text: "" }] } }));
      const added = screen.getByRole("textbox", { name: "Caption text" });
      expect(added).toHaveValue("");
      expect(added).toHaveFocus();
      fireEvent.change(added, { target: { value: "New" } });
      fireEvent.blur(added);
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([{ id: expect.any(String), startMs: 3000, endMs: 5000, text: "New" }]));
      await press("Delete caption");
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: 1 }));
    });

    it.each([
      ["empty timeline", () => screen.getByTestId("caption-track")],
      ["a clip", () => clipOptions()[1]],
      ["a sound clip", () => screen.getByRole("option", { name: /at 0:04.0, linked$/ })],
    ])("keeps a caption correction when %s is clicked", async (_, target) => {
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: JOINED.clips, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadSequence();
      tap(screen.getByTestId("caption-cue"), 0);
      const field = screen.getByRole("textbox", { name: "Caption text" });
      await user.type(field, " there");
      await user.pointer([{ keys: "[MouseLeft]", target: target() }]);
      expect(screen.queryByRole("textbox", { name: "Caption text" })).not.toBeInTheDocument();
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([{ ...HELLO, text: "Hello there" }]));
      expect(saved(backend)).toHaveLength(1);
    });

    it("keeps the caption draft while a word is still being composed", async () => {
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadVideo();
      tap(screen.getByTestId("caption-cue"), 0);
      const field = screen.getByRole("textbox", { name: "Caption text" });
      act(() => field.focus());
      fireEvent.change(field, { target: { value: "日本" } });
      fireEvent.keyDown(field, { key: "Enter", keyCode: 229 });
      fireEvent.keyDown(field, { key: "Escape", keyCode: 229 });
      expect(field).toHaveValue("日本");
      expect(saved(backend)).toEqual([]);
      fireEvent.keyDown(field, { key: "Enter" });
      await waitFor(() => expect(savedCaptions(backend)?.cues).toEqual([{ ...HELLO, text: "日本" }]));
    });

    it("saves a caption still being typed before the window closes", async () => {
      mockWindows("recording-1");
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadVideo();
      tap(screen.getByTestId("caption-cue"), 0);
      await user.type(screen.getByRole("textbox", { name: "Caption text" }), " there");
      expect(saved(backend)).toEqual([]);
      await act(() => emit("tauri://close-requested"));
      const leaving = () => backend.calls.map(({ cmd }) => cmd).filter((cmd) => cmd === "recording_save_edits" || cmd === "plugin:window|destroy");
      await waitFor(() => expect(leaving()).toEqual(["recording_save_edits", "plugin:window|destroy"]));
      expect(savedCaptions(backend)?.cues).toEqual([{ ...HELLO, text: "Hello there" }]);
    });

    it("says why a caption cannot be added over a gap or in too short a space", async () => {
      const cue = { id: "x", startMs: 1200, endMs: 3000, text: "One" };
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: [JOINED.clips[0], { id: "g", gapMs: 1000 }], captions: { burnIn: true, cues: [cue] } });
      render(<RecordingEditor />);
      await loadSequence();
      const track = screen.getByTestId("caption-track");
      placeAt(track, 500, 26);
      fireEvent.doubleClick(track, { clientX: 450 });
      expect(screen.getByRole("alert")).toHaveTextContent("Captions go on clips, not gaps.");
      fireEvent.doubleClick(track, { clientX: 10 });
      expect(screen.getByRole("alert")).toHaveTextContent("There is no room for a caption there.");
      expect(saved(backend)).toEqual([]);
    });

    it("shows a cue in every copy of its clip and draws the playhead's cue on the preview", async () => {
      mockBackend({ version: CAPTIONS_VERSION, clips: TWICE, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadSequence();
      expect(screen.getAllByTestId("caption-cue").map((cue) => cue.getAttribute("aria-label"))).toEqual([
        "Caption “Hello”, 0:01.5 to 0:02.5",
        "Caption “Hello”, 0:04.5 to 0:05.5",
      ]);
      expect(screen.queryByTestId("caption-preview")).not.toBeInTheDocument();
      const timeline = placeTimeline(80, 26);
      tap(timeline, 50);
      await waitFor(() => expect(screen.getByTestId("caption-preview")).toHaveAttribute("aria-label", "Hello"));
      tap(timeline, 30);
      await waitFor(() => expect(screen.queryByTestId("caption-preview")).not.toBeInTheDocument());
    });

    it("burns each cue in for every clip it plays in, after the mask", async () => {
      stubCanvas([[1, 2, 3], [4, 5]]);
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: TWICE, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadSequence();
      await waitFor(() => expect(button("Export")).toBeEnabled());
      await press("Export");
      const { plan, body } = await exportCall(backend);
      const overlays = (plan as { overlays: { startMs: number; endMs: number; x: number; y: number; width: number; height: number; bytes: number }[] }).overlays;
      expect(overlays.map(({ startMs, endMs, bytes }) => ({ startMs, endMs, bytes }))).toEqual([
        { startMs: 1500, endMs: 2500, bytes: 3 },
        { startMs: 4500, endMs: 5500, bytes: 2 },
      ]);
      for (const overlay of overlays) {
        expect(overlay.x).toBeGreaterThanOrEqual(0);
        expect(overlay.y + overlay.height).toBeLessThanOrEqual(1080);
      }
      expect(body).toEqual([1, 2, 3, 4, 5]);
    });

    it("styles the captions from the popover and keeps the default style out of the sidecar", async () => {
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Captions");
      const look = screen.getByRole("group", { name: "Look" });
      expect(within(look).getByRole("button", { name: "Box" })).toHaveAttribute("aria-pressed", "true");
      await user.click(within(look).getByRole("button", { name: "Outline" }));
      await user.click(within(screen.getByRole("group", { name: "Position" })).getByRole("button", { name: "Top" }));
      await user.click(within(screen.getByRole("group", { name: "Size" })).getByRole("button", { name: "Large" }));
      await waitFor(() =>
        expect(lastSaved(backend)).toEqual({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [HELLO], style: { look: "outline", size: "large", position: "top" } } }),
      );
      expect(within(look).getByRole("button", { name: "Outline" })).toHaveAttribute("aria-pressed", "true");
      await user.click(within(look).getByRole("button", { name: "Box" }));
      await user.click(within(screen.getByRole("group", { name: "Position" })).getByRole("button", { name: "Bottom" }));
      await user.click(within(screen.getByRole("group", { name: "Size" })).getByRole("button", { name: "Medium" }));
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [HELLO] } }));
    });

    it("saves subtitles for every clip a cue plays in, in the sequence's time", async () => {
      subtitlesAt = "/out/talk.vtt";
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: TWICE, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadSequence();
      await press("Captions");
      await press("Save subtitles…");
      await waitFor(() => expect(screen.getByRole("dialog", { name: "Captions" })).toHaveTextContent("Saved talk.vtt"));
      expect(chooseExportFile).toHaveBeenLastCalledWith("Grab-it 2026-03-07 09-05-01.srt");
      expect(backend.calls.find((call) => call.cmd === "recording_save_subtitles")?.payload).toEqual({
        path: "/out/talk.vtt",
        cues: [
          { startMs: 1500, endMs: 2500, text: "Hello" },
          { startMs: 4500, endMs: 5500, text: "Hello" },
        ],
      });
    });

    it("leaves words cut out of the recording out of captions saved before their times were kept", async () => {
      subtitlesAt = "/out/talk.srt";
      const text = "My pin is 4821 thank you";
      transcripts = { [OWN]: said(text, 1000, 3000) };
      const cut = [
        { id: "a", source: OWN, startMs: 0, endMs: 1700 },
        { id: "b", source: OWN, startMs: 2200, endMs: 6500 },
      ];
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: cut, captions: { burnIn: true, cues: [{ id: "q", startMs: 1000, endMs: 3000, text }] } });
      render(<RecordingEditor />);
      await loadSequence();
      tap(placeTimeline(60, 26), 15);
      await waitFor(() => expect(screen.getByTestId("caption-preview")).toHaveAttribute("aria-label", "My pin is"));
      tap(placeTimeline(60, 26), 20);
      await waitFor(() => expect(screen.getByTestId("caption-preview")).toHaveAttribute("aria-label", "thank you"));
      await press("Captions");
      await press("Save subtitles…");
      await waitFor(() => expect(backend.calls.find((call) => call.cmd === "recording_save_subtitles")?.payload).toMatchObject({ cues: [{ text: "My pin is" }, { text: "thank you" }] }));
    });

    it("saves no subtitles when the file dialog is cancelled, and says when they could not be saved", async () => {
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Captions");
      const panel = screen.getByRole("dialog", { name: "Captions" });
      const save = button("Save subtitles…");
      await user.click(save);
      await waitFor(() => expect(chooseExportFile).toHaveBeenCalled());
      expect(backend.calls.some((call) => call.cmd === "recording_save_subtitles")).toBe(false);

      subtitlesAt = "/out/talk.srt";
      refused = { recording_save_subtitles: "Permission denied (os error 13)" };
      await user.click(save);
      await waitFor(() => expect(panel).toHaveTextContent("Could not save subtitles: Permission denied (os error 13)"));
      expect(panel).not.toHaveTextContent("Saved talk.srt");
    });

    it("sends no captions with Burn in captions off", async () => {
      const backend = mockBackend({ version: CAPTIONS_VERSION, captions: { burnIn: true, cues: [HELLO] } });
      render(<RecordingEditor />);
      await loadVideo();
      await press("Captions");
      await user.click(screen.getByRole("checkbox", { name: "Burn in captions" }));
      await waitFor(() => expect(lastSaved(backend)).toEqual({ version: CAPTIONS_VERSION, captions: { burnIn: false, cues: [HELLO] } }));
      await press("Export");
      const { plan } = await exportCall(backend);
      expect(plan).not.toHaveProperty("overlays");
    });
  });

  describe("moving the playhead from the keyboard", () => {
    const key = (name: string, init: KeyboardEventInit = {}, target: Element = document.body) => fireEvent.keyDown(target, { key: name, ...init });
    const time = () => screen.getByLabelText("Time").textContent;

    it("steps a frame, a second with Shift, and goes to the kept ends", async () => {
      mockBackend({ version: 1, trim: { startMs: 2000, endMs: 9000 } });
      render(<RecordingEditor />);
      const video = await loadVideo();
      key("ArrowRight");
      expect(video.currentTime).toBeCloseTo(2.017);
      key("ArrowRight");
      expect(video.currentTime).toBeCloseTo(2.034);
      key("ArrowLeft");
      expect(video.currentTime).toBeCloseTo(2.017);
      key("ArrowRight", { shiftKey: true });
      expect(video.currentTime).toBeCloseTo(3.017);
      key("ArrowLeft", { shiftKey: true });
      key("ArrowLeft", { shiftKey: true });
      expect(time()).toBe("0:00.00 / 0:07.00");
      key("End");
      expect(time()).toBe("0:07.00 / 0:07.00");
      key("Home");
      expect(video.currentTime).toBe(2);
    });

    it("pauses first, and leaves the arrows to a chosen zoom, a slider and a text field", async () => {
      const { pause } = fakePlayback();
      const backend = mockBackend({ version: 1, zooms: [AREA_ZOOM] });
      render(<RecordingEditor />);
      const video = await loadVideo();
      await press("Play");
      fireEvent.play(video);
      key("ArrowRight", { shiftKey: true });
      expect(pause).toHaveBeenCalled();
      expect(button("Play")).toBeInTheDocument();
      expect(time()).toBe("0:01.00 / 0:12.00");

      const segment = screen.getByTestId("zoom-segment");
      tap(segment, 0);
      key("ArrowRight", {}, segment);
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ startMs: 2100, endMs: 4100 }] }));
      key("End", {}, screen.getByRole("slider", { name: "Zoom scale" }));
      expect(time()).toBe("0:01.00 / 0:12.00");
    });

    it("steps through a joined sequence, across a cut", async () => {
      mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      for (let i = 0; i < 5; i++) key("ArrowRight", { shiftKey: true });
      expect(time()).toBe("0:05.00 / 0:10.00");
      key("End");
      expect(time()).toBe("0:10.00 / 0:10.00");
    });

    it("stops playback, so another recording it steps onto does not start by itself", async () => {
      const { play } = fakePlayback();
      mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      await press("Play");
      play.mockClear();
      key("End");
      expect(button("Play")).toBeInTheDocument();
      await showVideo(OTHER);
      expect(play).not.toHaveBeenCalled();
      expect(button("Play")).toBeInTheDocument();
      expect(time()).toBe("0:10.00 / 0:10.00");
    });
  });

  describe("the timeline's rows", () => {
    it("labels each piece with its time in the recording, and names recordings only when there are several", async () => {
      mockBackend({ version: 2, clips: [{ id: "a", source: OWN, startMs: 0, endMs: 4000 }, { id: "b", source: OWN, startMs: 6000, endMs: 7200 }] });
      const { unmount } = render(<RecordingEditor />);
      await loadSequence();
      expect(clipOptions().map((clip) => clip.textContent)).toEqual(["0:00–0:04", "0:06.0–0:07.2"]);
      unmount();
      mockBackend(JOINED);
      render(<RecordingEditor />);
      await loadSequence();
      expect(clipOptions().map((clip) => clip.textContent)).toEqual(["0:01–0:05 Grab-it 2026-03-07 09-05-01", "0:00–0:06 Other take"]);
    });

    it("marks the time along the ruler from the kept start", async () => {
      mockBackend({ version: 1, trim: { startMs: 2000, endMs: 9000 } });
      render(<RecordingEditor />);
      await loadVideo();
      const scroller = layOutTimeline();
      const labels = () => Array.from(screen.getByTestId("ruler-ticks").querySelectorAll<HTMLElement>("[data-major]")).map((tick) => [tick.textContent, tick.style.left]);
      expect(labels()).toEqual([["0:00", `${(2 / 12) * 100}%`]]);
      await press("Zoom in");
      await press("Zoom in");
      scroller.scrollLeft = 150;
      fireEvent.scroll(scroller);
      expect(labels()).toEqual([["0:00", `${(2 / 12) * 100}%`], ["0:05", `${(7 / 12) * 100}%`]]);
    });

    it("shows pictures of the recording along the strip, and goes without when they cannot be read", async () => {
      vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:film");
      let ready = false;
      filmstrip = () => (ready ? FILMSTRIP() : Promise.reject("ffmpeg is not ready yet"));
      mockBackend();
      render(<RecordingEditor />);
      await loadVideo();
      layOutTimeline();
      expect(screen.queryByTestId("clip-film")).not.toBeInTheDocument();
      ready = true;
      await act(async () => emit("ffmpeg-status", { state: "ready", path: "/usr/bin/ffmpeg", encoder: "libx264" }));
      const film = await screen.findByTestId("clip-film");
      const tile = film.querySelector("span") as HTMLElement;
      expect(tile.style.backgroundImage).toContain("blob:film");
      expect(film.querySelectorAll("span")).toHaveLength(2);
    });

    it("draws a dragged sound clip on the track under the pointer, and warns where it cannot go", async () => {
      const backend = mockBackend({
        version: TRACKS_VERSION,
        tracks: [
          { id: "video-1", name: "Video 1", kind: "video", clips: [{ id: "a", source: OWN, startMs: 0, endMs: 10_000 }] },
          { id: "audio-1", name: "Audio 1", kind: "audio", clips: [{ id: "s", source: OWN, startMs: 0, endMs: 3000, atMs: 0 }] },
          { id: "audio-2", name: "Audio 2", kind: "audio", clips: [{ id: "t", source: OWN, startMs: 0, endMs: 3000, atMs: 6000 }] },
        ],
      } as unknown as Value);
      render(<RecordingEditor />);
      await showVideo(OWN);
      const lane = (name: string) => screen.getByRole("listbox", { name: `Audio track ${name}` });
      const row = (name: string) => lane(name).closest(".track-row") as HTMLElement;
      placeAt(lane("Audio 1"), 1000, 26);
      placeAt(row("Audio 1"), 1200, 26, 0, 100);
      placeAt(row("Audio 2"), 1200, 26, 0, 130);
      const clip = screen.getByRole("option", { name: `${OWN}, 0:03.0 at 0:00.0` });
      fireEvent.pointerDown(clip, { clientX: 100, clientY: 110 });
      fireEvent.pointerMove(clip, { clientX: 700, clientY: 140 });
      expect(clip.style.transform).toBe("translateY(30px)");
      expect(clip).toHaveAttribute("data-moving", "refused");
      expect(row("Audio 2")).toHaveAttribute("data-drop", "refused");
      fireEvent.pointerMove(clip, { clientX: 300, clientY: 140 });
      expect(clip).toHaveAttribute("data-moving", "true");
      expect(row("Audio 2")).toHaveAttribute("data-drop", "true");
      expect(row("Audio 1")).not.toHaveAttribute("data-drop");
      fireEvent.pointerUp(clip, { clientX: 300, clientY: 140 });
      await waitFor(() => expect(savedTracks(backend)[2].clips.map(({ id, atMs }) => [id, atMs])).toEqual([["s", 2400], ["t", 6000]]));
      expect(row("Audio 2")).not.toHaveAttribute("data-drop");
    });
  });

  describe("reaching the timeline with Tab", () => {
    const THREE = [
      { id: "a", source: OWN, startMs: 0, endMs: 2000 },
      { id: "b", source: OWN, startMs: 3000, endMs: 6000 },
      { id: "c", source: OWN, startMs: 7000, endMs: 11_000 },
    ];
    const ZOOMS = [
      { ...AREA_ZOOM, id: "z1", startMs: 500, endMs: 1500 },
      { ...AREA_ZOOM, id: "z2", startMs: 3500, endMs: 4500 },
      { ...AREA_ZOOM, id: "z3", startMs: 8000, endMs: 9000 },
    ];
    const cueAt = (id: string, startMs: number) => ({ id, startMs, endMs: startMs + 1000, text: id });
    const open = async () => {
      const backend = mockBackend({ version: CAPTIONS_VERSION, clips: THREE, zooms: ZOOMS, captions: { burnIn: true, cues: [cueAt("one", 500), cueAt("two", 3500)] } } as unknown as Value, null, ["mixed"]);
      render(<RecordingEditor />);
      await loadSequence(3);
      return backend;
    };
    const soundClips = () => within(screen.getByRole("listbox", { name: "Audio track Audio 1" })).getAllByRole("option");
    const tabTo = async (item: HTMLElement, shift = false) => {
      for (let i = 0; i < 60 && document.activeElement !== item; i++) await user.tab({ shift });
      expect(item).toHaveFocus();
    };
    const chosen = () => [...screen.queryAllByRole("option", { selected: true }), ...document.querySelectorAll<HTMLElement>('[role="button"][aria-pressed="true"]')];

    it("leaves the selection and its controls alone until Enter chooses what has the focus", async () => {
      const backend = await open();
      await tabTo(soundClips()[0]);
      expect(chosen()).toEqual([]);
      await user.keyboard("{Enter}");
      expect(chosen()).toEqual([soundClips()[0]]);
      await tabTo(screen.getAllByTestId("caption-cue")[0], true);
      await tabTo(screen.getAllByTestId("zoom-segment")[1], true);
      expect(chosen()).toEqual([soundClips()[0]]);
      await user.keyboard("{Enter}");
      expect(chosen()).toEqual([screen.getAllByTestId("zoom-segment")[1]]);
      const scale = screen.getByRole("slider", { name: "Zoom scale" });
      await tabTo(scale, true);
      fireEvent.change(scale, { target: { value: "3" } });
      fireEvent.keyUp(scale);
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [ZOOMS[0], { ...ZOOMS[1], scale: 3 }, ZOOMS[2]] }));

      await tabTo(clipOptions()[1]);
      expect(chosen()).toEqual([screen.getAllByTestId("zoom-segment")[1]]);
      await user.keyboard("{Enter}");
      expect(chosen()).toEqual([clipOptions()[1]]);
      await tabTo(button("Mute Clip"), true);
      await user.keyboard("{Enter}");
      await waitFor(() => expect(savedTracks(backend)[1].clips.map((clip) => "muted" in clip)).toEqual([false, true, false]));

      await tabTo(screen.getAllByTestId("caption-cue")[1]);
      await user.keyboard("{Enter}");
      expect(screen.getByRole("textbox", { name: "Caption text" })).toHaveFocus();
      expect(screen.getByRole("textbox", { name: "Caption text" })).toHaveValue("two");
    });

    it("deletes, duplicates and moves the clip with the focus, not the one selected", async () => {
      const backend = await open();
      const order = () => (lastSaved(backend) as { clips: { startMs: number }[] }).clips.map((clip) => clip.startMs);
      tap(clipOptions()[2], 0);
      await tabTo(clipOptions()[0]);
      await user.keyboard("{Control>}d{/Control}");
      await waitFor(() => expect(order()).toEqual([0, 0, 3000, 7000]));
      await press("Undo");
      tap(clipOptions()[2], 0);
      await tabTo(clipOptions()[0]);
      await user.keyboard("{Alt>}{ArrowRight}{/Alt}");
      await waitFor(() => expect(order()).toEqual([3000, 0, 7000]));
      await press("Undo");
      tap(clipOptions()[2], 0);
      await tabTo(soundClips()[0]);
      await user.keyboard("{Delete}");
      await waitFor(() => expect(lastSaved(backend)).toMatchObject({ clips: [{ gapMs: 2000 }, THREE[1], THREE[2]] }));
    });

    it.each(["zoom-segment", "caption-cue"])("deletes only the %s with the focus while a clip is selected", async (id) => {
      const backend = await open();
      const count = screen.getAllByTestId(id).length;
      tap(clipOptions()[2], 0);
      await tabTo(screen.getAllByTestId(id)[0]);
      await user.keyboard("{Delete}");
      await waitFor(() => expect(screen.getAllByTestId(id)).toHaveLength(count - 1));
      expect(clipOptions()).toHaveLength(3);
      expect(saved(backend)).toHaveLength(1);
    });
  });

  describe("volume", () => {
    const soundPlan = async (backend: Backend) => {
      await press("Export");
      return (await exportCall(backend)).plan as { audio?: { atMs: number; gain?: number }[] };
    };

    it("turns one clip down, hears it in the preview as it is dragged, and exports it at that level", async () => {
      const backend = mockBackend(JOINED, null, ["mixed"]);
      const { container } = render(<RecordingEditor />);
      await loadSequence();
      await showVideo(OTHER);
      const second = () => screen.getByRole("option", { name: `${OTHER}, 0:06.0 at 0:04.0, linked` });
      tap(second(), 0);
      const slider = screen.getByRole("slider", { name: "Clip volume" });
      fireEvent.change(slider, { target: { value: "40" } });
      const volumes = () => Array.from(container.querySelectorAll("audio")).map((audio) => audio.volume);
      expect(volumes()).toEqual([1, 0.4]);
      expect(saved(backend)).toEqual([]);
      fireEvent.pointerUp(slider);
      await waitFor(() => expect((lastSaved(backend) as SavedTracks).version).toBe(7));
      expect(savedTracks(backend)[1].clips).toEqual([expect.not.objectContaining({ volume: expect.anything() }), expect.objectContaining({ volume: 40 })]);
      expect(second()).toHaveTextContent("40%");
      expect((await soundPlan(backend)).audio).toEqual([expect.not.objectContaining({ gain: expect.anything() }), expect.objectContaining({ atMs: 4000, gain: 0.4 })]);
    });

    it("mutes and sets a whole track from its name, and goes back to the older version when it is undone", async () => {
      const backend = mockBackend(JOINED, null, ["mixed"]);
      render(<RecordingEditor />);
      await loadSequence();
      await showVideo(OTHER);
      await press("Mute Audio 1");
      await waitFor(() => expect(savedTracks(backend)[1]).toMatchObject({ muted: true }));
      expect((await soundPlan(backend)).audio).toEqual([]);
      await act(async () => backend.exported?.resolve("/shots/recordings/out.mp4"));

      await press("Unmute Audio 1");
      await waitFor(() => expect(lastSaved(backend)).toEqual(JOINED));
      await user.click(screen.getByText("Audio 1"));
      const slider = screen.getByRole("slider", { name: "Audio 1 volume" });
      fireEvent.change(slider, { target: { value: "50" } });
      fireEvent.keyUp(slider);
      await waitFor(() => expect(savedTracks(backend)[1]).toMatchObject({ volume: 50 }));
      await user.click(screen.getByText("Audio 1"));
      expect(screen.queryByRole("slider", { name: "Audio 1 volume" })).not.toBeInTheDocument();
      await press("Undo");
      await waitFor(() => expect(lastSaved(backend)).toEqual(JOINED));
    });

    it("sets the sound of the clip chosen on Video 1, but not on a locked track", async () => {
      const backend = mockBackend(JOINED, null, ["mixed"]);
      render(<RecordingEditor />);
      await loadSequence();
      tap(screen.getByRole("option", { name: `${OWN}, 0:04.0` }), 0);
      await press("Mute Clip");
      await waitFor(() => expect(savedTracks(backend)[1].clips[0]).toMatchObject({ muted: true }));
      expect(screen.getByRole("option", { name: `${OWN}, 0:04.0 at 0:00.0, linked` })).toHaveTextContent("Muted");
      await press("Lock Audio 1");
      expect(screen.getByRole("slider", { name: "Clip volume" })).toBeDisabled();
    });
  });

  it("shows a refusal near the timeline for a while, and clears it at the next edit", async () => {
    mockBackend({ version: 1, zooms: [AREA_ZOOM] });
    render(<RecordingEditor />);
    await loadVideo();
    const track = screen.getByTestId("zoom-track");
    placeAt(track, 120, 26);
    fireEvent.doubleClick(track, { clientX: 30 });
    expect(screen.getByRole("alert")).toHaveTextContent("There is no room for a zoom there.");
    fireEvent.doubleClick(track, { clientX: 80 });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    vi.useFakeTimers();
    try {
      fireEvent.doubleClick(track, { clientX: 30 });
      expect(screen.getByRole("alert")).toBeInTheDocument();
      act(() => vi.advanceTimersByTime(5000));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("starts a new zoom on the pointer", async () => {
    const points: [number, number][] = Array.from({ length: 121 }, () => [0.7, 0.3]);
    const backend = mockBackend(null, { fps: 10, points });
    render(<RecordingEditor />);
    await loadVideo();
    await press("Zoom");
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ zooms: [{ focus: { kind: "area", x: 0.7, y: 0.3 } }] }));
  });

  it("adds a recording picked from the Library's list", async () => {
    choices = [{ id: 4, path: OTHER_PATH, source: OTHER, capturedAt: 0, durationMs: 6000, width: 720, height: 720, bytes: 10, editedAt: null, thumbStale: false }];
    const backend = mockBackend();
    render(<RecordingEditor />);
    await loadVideo();
    await press("Recording");
    await user.click(await screen.findByRole("button", { name: /^Add .*, recorded .*, 0:06 long$/ }));
    await waitFor(() => expect(lastSaved(backend)).toMatchObject({ clips: [{ source: OWN }, { source: OTHER, endMs: 6000 }] }));
    expect(screen.queryByRole("complementary", { name: "Add a recording" })).not.toBeInTheDocument();
  });
});
