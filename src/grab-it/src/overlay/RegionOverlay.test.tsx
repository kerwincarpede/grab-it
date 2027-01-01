import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit } from "@tauri-apps/api/event";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import RegionOverlay, { HINT_FADE_MS, HINT_NEAR } from "./RegionOverlay";
import { FOLD_MS } from "./ChooserToolbar";
import { CHOICE_EVENT, CONFIRM_EVENT, HOLD_EVENT, KEPT_EVENT, START_EVENT, type OverlayInfo } from "./api";
import type { Box } from "./geometry";
import {
  DEFAULT_AI_PREFERENCES,
  DEFAULT_APPEARANCE,
  DEFAULT_RECORDING,
  DEFAULT_RETENTION,
  SETTINGS_CHANGED_EVENT,
  type Camera,
  type RecordingSettings,
} from "../settings/api";
import type { Settings_Serialize } from "../app/bindings";
import { mockCommands, type CommandCall, type CommandHandlers } from "../test/mockCommands";
import { pass, fakeTimersInEachTest } from "../test/fakeTimers";
import { camera, fakeMedia, type FakeMedia } from "../webcam/testMedia";
import overlayStyles from "./overlay.css?inline";

fakeTimersInEachTest();

type Call = CommandCall;

const KNOWN_CAMERAS: Camera[] = [
  { id: "cam-front", name: "FaceTime HD Camera" },
  { id: "cam-usb", name: "Logitech C920" },
];

function overlayInfo(info: Partial<OverlayInfo> = {}): OverlayInfo {
  return {
    mode: "region",
    intent: "capture",
    allInOne: false,
    regionShortcut: false,
    choice: null,
    monitorWidth: 1000,
    monitorHeight: 800,
    imageWidth: 0,
    windows: [],
    listsWindows: true,
    topInset: null,
    lastRegion: null,
    pointerHere: true,
    barCentre: null,
    monitorName: "",
    scrollByHand: false,
    heldElsewhere: false,
    toolbarTick: false,
    copyToClipboard: true,
    ...info,
  };
}

const IN_RECORD: Partial<OverlayInfo> = { allInOne: true, choice: { intent: "record", mode: "region", delaySeconds: 0 } };
const IN_SCROLL: Partial<OverlayInfo> = { allInOne: true, choice: { intent: "scroll", mode: "region", delaySeconds: 0 } };

function settings(recording: RecordingSettings): Settings_Serialize {
  return {
    saveFolder: "/home/me/Pictures/Grab-it",
    saveLayout: { byMonth: false, includeAppName: false },
    hotkeys: { allInOne: "", region: "", window: "", screen: "", text: "", colour: "", library: "", steps: "", scroll: "", recordPause: "", recordStop: "", record: "" },
    editor: {},
    showInDock: true,
    appearance: DEFAULT_APPEARANCE,
    recording,
    retention: DEFAULT_RETENTION,
    permissions: { asked: true, resume: false },
    agentAccess: false,
    updateChannel: "stable",
    afterCapture: "quickAccess",
    copyToClipboard: true,
    regionToolbar: false,
    toolbarTick: false,
    copySound: true,
    copySoundVolume: 50,
    ai: DEFAULT_AI_PREFERENCES,
  };
}

function mockOverlay(
  info: Partial<OverlayInfo> = {},
  recording: Partial<RecordingSettings> = {},
  cameras: Camera[] = KNOWN_CAMERAS,
  extra: CommandHandlers = {},
): Call[] {
  return mockCommands(
    {
      overlay_show_toolbar: () => null,
      setup_level_start: () => {
        throw new Error("no microphone in tests");
      },
      setup_level_stop: () => undefined,
      setup_level: () => 0.5,
      recording_microphones: () => ({ microphones: [{ id: "usb", name: "USB Microphone", isDefault: false }], note: null }),
      overlay_info: () =>
        overlayInfo({
          monitorWidth: window.innerWidth * 2,
          monitorHeight: window.innerHeight * 2,
          windows: [{ id: 7, title: "Editor", appName: "code", x: 200, y: 200, width: 400, height: 300 }],
          ...info,
        }),
      overlay_image: () => new ArrayBuffer(8),
      get_settings: () => settings({ ...DEFAULT_RECORDING, audio: "microphone", ...recording }),
      effective_hotkeys: () => ({ allInOne: "Ctrl+Alt+PrintScreen", region: "Ctrl+Shift+2", screen: "Ctrl+Shift+3" }),
      recording_system_audio: () => true,
      known_cameras: () => cameras,
      remember_cameras: () => null,
      set_recording: ({ recording: sent }) => settings(sent as RecordingSettings),
      overlay_opaque: () => null,
      overlay_ready: () => null,
      record_bar_remember: () => null,
      overlay_finish: () => null,
      overlay_choose: () => null,
      overlay_hold: () => null,
      overlay_confirm_elsewhere: () => null,
      overlay_held_elsewhere: () => false,
      overlay_cancel: () => undefined,
      overlay_scroll_docs: () => undefined,
      remember_scroll_by_hand: () => null,
      ...extra,
    },
    { shouldMockEvents: true },
  );
}

const last = (calls: Call[]) => calls[calls.length - 1];

function openOptions(setup: HTMLElement) {
  const toggle = within(setup).getByRole("button", { name: "Recording options" });
  if (toggle.getAttribute("aria-expanded") !== "true") fireEvent.click(toggle);
}

function optionButton(setup: HTMLElement, name: string) {
  openOptions(setup);
  return within(setup).getByRole("button", { name });
}

const pieces = (root: HTMLElement, selector: string) =>
  [...root.querySelectorAll<HTMLElement>(selector)].map((piece) => piece.style.transform);

async function ready() {
  const overlay = screen.getByTestId("overlay");
  await waitFor(() => expect(overlay).toHaveAttribute("data-ready", "true"));
  return overlay;
}

async function openOverlay(...backend: Parameters<typeof mockOverlay>) {
  const calls = mockOverlay(...backend);
  const view = render(<RegionOverlay />);
  return { ...view, calls, overlay: await ready() };
}

type At = [x: number, y: number];

const point = (overlay: HTMLElement, [clientX, clientY]: At) => fireEvent.mouseMove(overlay, { clientX, clientY });
const release = (overlay: HTMLElement, [clientX, clientY]: At) =>
  fireEvent.mouseUp(overlay, { button: 0, clientX, clientY });

function pull(overlay: HTMLElement, from: At, to: At) {
  fireEvent.mouseDown(overlay, { button: 0, clientX: from[0], clientY: from[1] });
  point(overlay, to);
}

function drag(overlay: HTMLElement, from: At, to: At) {
  pull(overlay, from, to);
  release(overlay, to);
}

function click(overlay: HTMLElement, at: At) {
  point(overlay, at);
  drag(overlay, at, at);
}

const press = (key: string) =>
  fireEvent.keyDown(window, { key, code: /^\d$/.test(key) ? `Digit${key}` : key });

const finishes = (calls: Call[]) => calls.filter((call) => call.cmd === "overlay_finish");

async function frozenImage(container: HTMLElement, size = { width: 2000, height: 1600 }) {
  const image = await waitFor(() => {
    const found = container.querySelector("img");
    expect(found).not.toBeNull();
    return found as HTMLImageElement;
  });
  Object.defineProperty(image, "naturalWidth", { value: size.width });
  Object.defineProperty(image, "naturalHeight", { value: size.height });
  return image;
}

function resizeTo(width: number, height: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
}

describe("RegionOverlay", () => {
  beforeEach(() => resizeTo(1000, 800));

  it("captures the dragged region in CSS pixels with the viewport width", async () => {
    const { calls, overlay } = await openOverlay();

    pull(overlay, [300, 250], [100, 50]);
    expect(screen.getByTestId("overlay-selection")).toHaveTextContent("200 × 200");
    release(overlay, [100, 50]);

    await waitFor(() =>
      expect(last(calls)).toEqual({
        cmd: "overlay_finish",
        payload: {
          selection: {
            kind: "region",
            rect: { x: 100, y: 50, width: 200, height: 200 },
            viewportWidth: 1000,
          },
          choice: null,
        },
      }),
    );
  });

  it("follows a drag by moving pieces, with nothing resized or cut out", async () => {
    const { overlay } = await openOverlay();

    pull(overlay, [500, 400], [700, 500]);
    const dim = screen.getByTestId("overlay-dim");
    expect(pieces(dim, ".overlay-dim-piece")).toEqual([
      "translate(0px, 0px) scale(1000, 400)",
      "translate(0px, 500px) scale(1000, 300)",
      "translate(0px, 400px) scale(500, 100)",
      "translate(700px, 400px) scale(300, 100)",
    ]);
    expect(dim.querySelector(".overlay-dim-corner")).not.toBeInTheDocument();

    const frame = screen.getByTestId("overlay-selection");
    expect(frame).toHaveClass("overlay-frame");
    expect(frame.style.width).toBe("");
    expect(pieces(frame, ".overlay-frame-edge")).toEqual([
      "translate(499px, 399px) scale(202, 1)",
      "translate(499px, 500px) scale(202, 1)",
      "translate(499px, 400px) scale(1, 100)",
      "translate(700px, 400px) scale(1, 100)",
    ]);
    expect(pieces(frame, ".overlay-frame-tick")).toEqual([
      "translate(497px, 397px)",
      "translate(691px, 397px)",
      "translate(497px, 491px)",
      "translate(691px, 491px)",
    ]);
    expect(screen.getByTestId("overlay-size")).toHaveTextContent("200 × 100");
    expect(screen.getByTestId("overlay-size").style.transform).toBe(
      "translate(500px, 392px) translate(0, -100%)",
    );
  });

  it("outlines the window under the cursor and captures it on click", async () => {
    const { calls, overlay } = await openOverlay();

    point(overlay, [150, 150]);
    await waitFor(() =>
      expect(screen.getByTestId("overlay-selection")).toHaveTextContent("Editor"),
    );
    const outline = screen.getByTestId("overlay-selection");
    expect(outline).toHaveClass("overlay-window");
    expect(outline.style).toMatchObject({ left: "100px", top: "100px", width: "200px", height: "150px" });
    const dim = screen.getByTestId("overlay-dim");
    expect(pieces(dim, ".overlay-dim-piece")).toEqual([
      "translate(0px, 0px) scale(1000, 100)",
      "translate(0px, 250px) scale(1000, 550)",
      "translate(0px, 100px) scale(100, 150)",
      "translate(300px, 100px) scale(700, 150)",
    ]);
    expect(pieces(dim, ".overlay-dim-corner")).toEqual([
      "translate(100px, 100px)",
      "translate(290px, 100px)",
      "translate(100px, 240px)",
      "translate(290px, 240px)",
    ]);
    expect(document.querySelector(".overlay-backdrop")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-display")).not.toBeInTheDocument();
    fireEvent.mouseDown(overlay, { button: 0, clientX: 150, clientY: 150 });
    release(overlay, [151, 150]);

    await waitFor(() =>
      expect(last(calls)).toEqual({
        cmd: "overlay_finish",
        payload: { selection: { kind: "window", id: 7 }, choice: null },
      }),
    );
  });

  it("clears the tint and outlines the display while the pointer is over bare desktop", async () => {
    const { overlay } = await openOverlay();
    expect(screen.getByTestId("overlay-dim")).toBeInTheDocument();

    point(overlay, [900, 700]);
    await waitFor(() => expect(screen.queryByTestId("overlay-dim")).not.toBeInTheDocument());
    expect(screen.getByTestId("overlay-display")).toHaveClass("overlay-screen-frame");

    point(overlay, [150, 150]);
    await waitFor(() => expect(screen.getByTestId("overlay-dim")).toBeInTheDocument());
    expect(screen.queryByTestId("overlay-display")).not.toBeInTheDocument();

    point(overlay, [500, 400]);
    expect(screen.queryByTestId("overlay-dim")).not.toBeInTheDocument();
    pull(overlay, [500, 400], [700, 500]);
    expect(pieces(screen.getByTestId("overlay-dim"), ".overlay-dim-piece")).toHaveLength(4);
    expect(screen.queryByTestId("overlay-display")).not.toBeInTheDocument();
  });

  it.each([
    ["All-in-one", { allInOne: true }],
    ["Window", { mode: "window" }],
  ] as const)("keeps the tint over bare desktop in %s, where a click captures nothing", async (_name, options) => {
    const { calls, overlay } = await openOverlay(options);

    point(overlay, [900, 700]);
    const dim = screen.getByTestId("overlay-dim");
    expect(dim).toHaveClass("overlay-dim-fill");
    expect(dim).toBeEmptyDOMElement();
    expect(screen.queryByTestId("overlay-display")).not.toBeInTheDocument();

    click(overlay, [900, 700]);
    expect(finishes(calls)).toHaveLength(0);
  });

  it.each<[string, Partial<OverlayInfo>, boolean]>([
    ["from the shortcut", {}, false],
    ["with the toolbar shown by Tab", {}, true],
    [
      "with the toolbar on in Settings",
      { allInOne: true, regionShortcut: true, choice: { intent: "capture", mode: "region", delaySeconds: 0 } },
      false,
    ],
  ])("captures the whole display on a click on bare desktop %s", async (_name, info, tab) => {
    const { calls, overlay } = await openOverlay(info);
    if (tab) press("Tab");
    expect(screen.queryAllByRole("toolbar", { name: "Capture & record" })).toHaveLength(tab || info.allInOne ? 1 : 0);

    click(overlay, [900, 700]);

    await waitFor(() =>
      expect(finishes(calls)[0]?.payload).toMatchObject({
        selection: { kind: "region", rect: { x: 0, y: 0, width: 1000, height: 800 }, viewportWidth: 1000 },
      }),
    );
  });

  describe("Region's hint, on screen", () => {
    beforeEach(() => {
      window.location.hash = "#/overlay?instant";
    });

    afterEach(() => {
      window.location.hash = "";
    });

    const hintPill = () => screen.getByRole("status").closest(".overlay-hint") as HTMLElement;

    it("promises no windows to click where they cannot be listed", async () => {
      await openOverlay({ listsWindows: false });
      expect(screen.getByRole("status")).toHaveTextContent("Drag a region, or click for the whole display. Esc cancels.");
    });

    it("says what a drag and each click do, then fades for good after 2 s", async () => {
      const { overlay } = await openOverlay();
      expect(overlay).toHaveAttribute("data-shown", "true");
      expect(screen.getByRole("status")).toHaveTextContent(
        "Drag a region, click a window, or click the desktop for the whole display. Esc cancels.",
      );
      expect(hintPill()).toHaveAttribute("data-hidden", "false");

      await pass(HINT_FADE_MS - 500);
      expect(hintPill()).toHaveAttribute("data-hidden", "false");
      await pass(500);
      expect(hintPill()).toHaveAttribute("data-hidden", "true");

      point(overlay, [900, 700]);
      expect(hintPill()).toHaveAttribute("data-hidden", "true");
    });

    it("fades for good once the pointer comes within 120 px of it", async () => {
      vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
        return (this.classList.contains("overlay-hint")
          ? { left: 300, top: 12, width: 400, height: 50 }
          : { left: 0, top: 0, width: 0, height: 0 }) as DOMRect;
      });
      const { overlay } = await openOverlay();

      point(overlay, [500, 62 + HINT_NEAR + 1]);
      expect(hintPill()).toHaveAttribute("data-hidden", "false");
      point(overlay, [500, 62 + HINT_NEAR]);
      expect(hintPill()).toHaveAttribute("data-hidden", "true");

      point(overlay, [500, 700]);
      expect(hintPill()).toHaveAttribute("data-hidden", "true");
    });

    it("comes back for an error, after which another selection can be made", async () => {
      const { calls, overlay } = await openOverlay({}, {}, KNOWN_CAMERAS, {
        overlay_finish: () => {
          throw new Error("Could not save the capture");
        },
      });
      await pass(HINT_FADE_MS);
      expect(hintPill()).toHaveAttribute("data-hidden", "true");

      click(overlay, [900, 700]);
      await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Could not save the capture"));
      expect(hintPill()).toHaveAttribute("data-hidden", "false");

      click(overlay, [900, 700]);
      expect(finishes(calls)).toHaveLength(2);
    });

    it("says how to adjust an area placed with the keyboard, and how big it is", async () => {
      await openOverlay();
      await pass(HINT_FADE_MS);
      expect(hintPill()).toHaveAttribute("data-hidden", "true");
      press("ArrowDown");
      expect(hintPill()).toHaveAttribute("data-hidden", "false");
      expect(hintPill()).toHaveTextContent("Arrow keys move the area, and with Alt they resize it.");
      expect(screen.getByTestId("overlay-size")).toHaveTextContent(
        `${window.innerWidth / 2} × ${window.innerHeight / 2}`,
      );
    });

    it("stays in the Window capture's hint", async () => {
      await openOverlay({ mode: "window" });
      await pass(HINT_FADE_MS * 2);
      expect(screen.getByRole("status")).toHaveTextContent("Click a window");
      expect(hintPill()).toHaveAttribute("data-hidden", "false");
    });
  });

  it("only picks windows in window mode, without guide lines or a loupe", async () => {
    const { calls, overlay } = await openOverlay({ mode: "window" });

    point(overlay, [640, 480]);
    expect(screen.queryByTestId("overlay-guide-x")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();
    drag(overlay, [20, 20], [400, 400]);
    expect(finishes(calls)).toHaveLength(0);

    click(overlay, [200, 200]);
    await waitFor(() =>
      expect(last(calls)).toEqual({
        cmd: "overlay_finish",
        payload: { selection: { kind: "window", id: 7 }, choice: null },
      }),
    );
  });

  it.each([
    ["Escape", () => press("Escape")],
    ["right-click", (overlay: HTMLElement) => fireEvent.contextMenu(overlay)],
  ])("cancels once on %s", async (_name, cancel) => {
    const { calls, overlay } = await openOverlay();

    cancel(overlay);
    cancel(overlay);
    click(overlay, [150, 150]);

    expect(calls.map((c) => c.cmd).filter((cmd) => cmd === "overlay_cancel" || cmd === "overlay_finish")).toEqual([
      "overlay_cancel",
    ]);
  });

  it("draws guide lines through the cursor until a drag starts, and keeps the loupe beside it", async () => {
    const { overlay } = await openOverlay();

    point(overlay, [100, 90]);
    expect(screen.getByTestId("overlay-guide-x")).toHaveStyle({ transform: "translate3d(0, 90px, 0)" });
    expect(screen.getByTestId("overlay-guide-y")).toHaveStyle({ transform: "translate3d(100px, 0, 0)" });
    expect(screen.getByTestId("overlay-loupe")).toHaveStyle({ transform: "translate3d(120px, 110px, 0)" });

    pull(overlay, [100, 90], [990, 790]);
    expect(screen.getByTestId("overlay-loupe")).toHaveStyle({ transform: "translate3d(850px, 604px, 0)" });
    expect(screen.queryByTestId("overlay-guide-x")).not.toBeInTheDocument();
  });

  it("puts the loupe and the guide lines away over a held area, and back for a drag or outside it", async () => {
    const { overlay } = await openOverlay({ allInOne: true });
    const shown = () => [screen.queryByTestId("overlay-loupe") !== null, screen.queryByTestId("overlay-guide-x") !== null];
    drag(overlay, [200, 200], [500, 400]);
    point(overlay, [300, 300]);
    expect(shown()).toEqual([false, false]);
    point(overlay, [505, 300]);
    expect(shown()).toEqual([false, false]);
    point(overlay, [600, 600]);
    expect(shown()).toEqual([true, true]);
    pull(overlay, [300, 300], [320, 300]);
    expect(shown()).toEqual([false, false]);
    expect(screen.getByTestId("overlay-size")).toHaveTextContent("300 × 200");
    expect(screen.queryByTestId("overlay-size-panel")).not.toBeInTheDocument();
    release(overlay, [320, 300]);
    const handle = overlay.querySelector<HTMLElement>('[data-handle="se"]') as HTMLElement;
    fireEvent.mouseDown(handle, { button: 0, clientX: 520, clientY: 400 });
    point(overlay, [560, 450]);
    expect(shown()).toEqual([true, false]);
  });

  it("follows a drag past the edge, where WebKitGTK sends the moves and the release to the page", async () => {
    const { calls, overlay } = await openOverlay();
    const page = document.documentElement;
    fireEvent.mouseDown(overlay, { button: 0, clientX: 600, clientY: 200 });
    point(overlay, [700, 300]);
    point(page, [window.innerWidth + 400, 400]);
    expect(screen.getByTestId("overlay-size")).toHaveTextContent(`${window.innerWidth - 600} × 200`);
    release(page, [window.innerWidth + 400, 400]);
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
  });

  it("moves a held area with the arrow keys, and resizes it with Alt", async () => {
    const { calls, overlay } = await openOverlay({ allInOne: true });
    drag(overlay, [200, 200], [500, 400]);
    fireEvent.keyDown(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "ArrowDown", shiftKey: true });
    fireEvent.keyDown(window, { key: "ArrowDown", shiftKey: true, repeat: true });
    fireEvent.keyDown(window, { key: "ArrowLeft", altKey: true });
    fireEvent.keyDown(window, { key: "ArrowLeft", ctrlKey: true });
    fireEvent.keyDown(screen.getByTestId("overlay-timer"), { key: "ArrowUp" });
    expect(screen.getByTestId("overlay-size")).toHaveTextContent("299 × 200");
    press("Enter");
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
    const { rect } = (finishes(calls)[0].payload as { selection: { rect: { x: number; y: number } } }).selection;
    expect([Math.round(rect.x), Math.round(rect.y)]).toEqual([201, 220]);
  });

  it.each([
    ["a region capture", {}],
    ["Capture text", { intent: "text" as const }],
    ["the toolbar", { allInOne: true }],
    ["the toolbar's Record", IN_RECORD],
    ["the toolbar's Scroll", IN_SCROLL],
  ])("places a first area with the arrow keys in %s", async (_, info) => {
    const { calls, overlay } = await openOverlay(info);
    press("Enter");
    expect(finishes(calls)).toHaveLength(0);
    press("ArrowRight");
    expect(overlay).toHaveAttribute("data-selected", "true");
    press("ArrowRight");
    fireEvent.keyDown(window, { key: "ArrowDown", altKey: true, shiftKey: true });
    press("Enter");
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
    const { kind, rect } = (finishes(calls)[0].payload as { selection: { kind: string; rect: Box } }).selection;
    expect(kind).toBe("region");
    expect([rect.x, rect.y, rect.width, rect.height].map(Math.round)).toEqual([
      window.innerWidth / 4 + 1,
      window.innerHeight / 4,
      window.innerWidth / 2,
      window.innerHeight / 2 + 10,
    ]);
  });

  const STACKED = [
    { id: 1, title: "Front", appName: "a", x: 0, y: 0, width: 800, height: 800 },
    { id: 2, title: "Hidden", appName: "b", x: 100, y: 100, width: 200, height: 200 },
    { id: 3, title: "Peeking", appName: "c", x: 400, y: 400, width: 600, height: 600 },
  ];

  it("picks any window that shows with the arrow keys in a window capture", async () => {
    const { calls } = await openOverlay({ mode: "window", windows: STACKED });
    const picked = () => screen.getByTestId("overlay-selection").textContent;
    press("Enter");
    expect(finishes(calls)).toHaveLength(0);
    press("ArrowRight");
    expect(picked()).toBe("Front");
    press("ArrowDown");
    expect(picked()).toBe("Peeking");
    press("ArrowRight");
    expect(picked()).toBe("Front");
    press("ArrowLeft");
    expect(picked()).toBe("Peeking");
    press("Enter");
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
    expect(finishes(calls)[0].payload).toMatchObject({ selection: { kind: "window", id: 3 } });
  });

  it("picks a window with the arrow keys in the toolbar, for a capture and a recording", async () => {
    const { calls } = await openOverlay({ allInOne: true, windows: STACKED });
    press("2");
    press("ArrowLeft");
    expect(screen.getByTestId("overlay-selection")).toHaveTextContent("Peeking");
    press("6");
    await waitFor(() => expect(screen.getByTestId("overlay")).toHaveAttribute("data-intent", "record"));
    press("2");
    await waitFor(() => expect(screen.getByTestId("overlay")).toHaveAttribute("data-source", "window"));
    press("ArrowRight");
    expect(screen.getByTestId("overlay-name-tag")).toHaveTextContent("Front");
    press("ArrowRight");
    press("Enter");
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
    expect(finishes(calls)[0].payload).toMatchObject({ selection: { kind: "region", windowId: 3 } });
  });

  it("leaves the arrow keys alone while a colour is picked", async () => {
    const { overlay } = await openOverlay({ intent: "color" });
    press("ArrowRight");
    expect(overlay).toHaveAttribute("data-selected", "false");
  });

  it("clears the guide lines and loupe when the pointer leaves for another display", async () => {
    const { overlay } = await openOverlay();

    point(overlay, [640, 480]);
    expect(screen.getByTestId("overlay-loupe")).toBeInTheDocument();

    fireEvent.mouseLeave(overlay);
    expect(screen.queryByTestId("overlay-guide-x")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();

    point(overlay, [600, 400]);
    expect(screen.getByTestId("overlay-loupe")).toBeInTheDocument();
  });

  it("clears the guide lines, loupe and window highlight when another overlay takes the focus", async () => {
    const { overlay } = await openOverlay();

    point(overlay, [150, 150]);
    await waitFor(() =>
      expect(screen.getByTestId("overlay-selection")).toHaveTextContent("Editor"),
    );

    fireEvent.blur(window);
    expect(screen.queryByTestId("overlay-guide-x")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-selection")).not.toBeInTheDocument();
  });

  it("keeps a drag going when the pointer leaves the display", async () => {
    const { calls, overlay } = await openOverlay();

    pull(overlay, [100, 100], [300, 200]);
    fireEvent.mouseLeave(overlay);
    point(overlay, [400, 300]);
    release(overlay, [400, 300]);

    await waitFor(() =>
      expect(last(calls)).toEqual({
        cmd: "overlay_finish",
        payload: {
          selection: {
            kind: "region",
            rect: { x: 100, y: 100, width: 300, height: 200 },
            viewportWidth: 1000,
          },
          choice: null,
        },
      }),
    );
  });

  it("squares the selection as soon as Shift goes down, and captures the square", async () => {
    const { calls, overlay } = await openOverlay();
    const size = () => screen.getByTestId("overlay-selection");

    pull(overlay, [500, 400], [620, 430]);
    expect(size()).toHaveTextContent("120 × 30");
    fireEvent.keyDown(window, { key: "Shift" });
    expect(size()).toHaveTextContent("120 × 120");
    fireEvent.keyUp(window, { key: "Shift" });
    expect(size()).toHaveTextContent("120 × 30");

    fireEvent.mouseMove(overlay, { clientX: 620, clientY: 430, shiftKey: true });
    expect(size()).toHaveTextContent("120 × 120");
    fireEvent.mouseUp(overlay, { button: 0, clientX: 620, clientY: 430, shiftKey: true });

    await waitFor(() =>
      expect(last(calls).payload).toEqual({
        selection: {
          kind: "region",
          rect: { x: 500, y: 400, width: 120, height: 120 },
          viewportWidth: 1000,
        },
        choice: null,
      }),
    );
  });

  it("moves the selection instead of resizing it while Space is held", async () => {
    const { calls, overlay } = await openOverlay();

    pull(overlay, [100, 100], [300, 200]);
    press(" ");
    point(overlay, [350, 260]);
    expect(overlay).toHaveAttribute("data-moving", "true");
    expect(screen.getByTestId("overlay-selection")).toHaveTextContent("200 × 100");
    fireEvent.keyUp(window, { key: " ", code: "Space" });
    point(overlay, [360, 260]);
    release(overlay, [360, 260]);

    await waitFor(() =>
      expect(last(calls).payload).toEqual({
        selection: {
          kind: "region",
          rect: { x: 150, y: 160, width: 210, height: 100 },
          viewportWidth: 1000,
        },
        choice: null,
      }),
    );
  });

  it("puts the size label below a selection that touches the top", async () => {
    const { overlay } = await openOverlay();

    pull(overlay, [900, 0], [1000, 100]);

    const label = screen.getByText("100 × 100");
    expect(label.style.transform).toBe("translate(1000px, 108px) translate(-100%, 0)");
  });

  it("puts the hint, with its key tips, below the menu bar or notch", async () => {
    await openOverlay({ topInset: 0.05 });

    const tips = screen.getByRole("list", { name: "Keyboard shortcuts" });
    expect(tips).toHaveTextContent("Esc Cancel");
    expect(tips).toHaveTextContent("Shift Square");
    expect(tips).toHaveTextContent("Space Move");
    expect((tips.closest(".overlay-hint") as HTMLElement).style.top).toBe("52px");
  });

  it("eases the hint to its new width when an error replaces its line", async () => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      const width = this.matches("[data-testid='overlay-hint-fold'] > .overlay-fold-contents")
        ? this.textContent?.includes("Could not save")
          ? 420
          : 300
        : 0;
      return { left: 0, width } as DOMRect;
    });
    const { overlay } = await openOverlay({}, {}, KNOWN_CAMERAS, {
      overlay_finish: () => {
        throw new Error("Could not save the capture");
      },
    });
    const fold = screen.getByTestId("overlay-hint-fold");
    expect(fold.style.width).toBe("");

    drag(overlay, [100, 100], [300, 300]);
    await act(async () => {});
    expect(screen.getByRole("status")).toHaveAttribute("data-error", "true");
    expect(fold).toHaveAttribute("data-folding", "true");
    expect(fold.style.width).toBe("420px");
    await pass(FOLD_MS + 50);
    expect(fold.style.width).toBe("");
    expect(fold).toHaveAttribute("data-folding", "false");
  });

  it("shows the window when the image cannot be loaded, so the error is seen", async () => {
    const calls = mockOverlay({}, {}, KNOWN_CAMERAS, {
      overlay_image: () => {
        throw new Error("frozen image lost");
      },
    });
    render(<RegionOverlay />);

    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("frozen image lost"));
    await waitFor(() => expect(calls.map((c) => c.cmd)).toContain("overlay_ready"));
    expect(screen.getByTestId("overlay")).toHaveAttribute("data-shown", "true");
  });

  it("takes only a dragged region for text, ignoring windows", async () => {
    const { calls, overlay } = await openOverlay({ intent: "text" });
    expect(screen.getByRole("status")).toHaveTextContent("Drag over the text to copy it. Esc cancels.");

    point(overlay, [150, 150]);
    expect(screen.queryByTestId("overlay-selection")).not.toBeInTheDocument();
    click(overlay, [150, 150]);
    expect(finishes(calls)).toHaveLength(0);

    drag(overlay, [100, 50], [300, 90]);
    await waitFor(() =>
      expect(last(calls)).toEqual({
        cmd: "overlay_finish",
        payload: {
          selection: {
            kind: "region",
            rect: { x: 100, y: 50, width: 200, height: 40 },
            viewportWidth: 1000,
          },
          choice: null,
        },
      }),
    );
  });

  it("picks the pixel the click is released on for a colour, showing only the loupe", async () => {
    const { calls, overlay } = await openOverlay({ intent: "color" });
    expect(screen.getByRole("status")).toHaveTextContent("Click to copy the colour under the cursor. Esc cancels.");
    expect(screen.getByRole("list")).not.toHaveTextContent("Shift");

    pull(overlay, [150, 150], [400, 400]);
    expect(screen.getByTestId("overlay-loupe")).toBeInTheDocument();
    expect(screen.getByTestId("overlay-position")).toHaveTextContent("400, 400");
    expect(screen.queryByTestId("overlay-selection")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-guide-x")).not.toBeInTheDocument();

    release(overlay, [400, 400]);
    await waitFor(() =>
      expect(last(calls)).toEqual({
        cmd: "overlay_finish",
        payload: { selection: { kind: "point", x: 400, y: 400, viewportWidth: 1000 }, choice: null },
      }),
    );
  });

  describe("all-in-one", () => {
    it("leaves an overlay opened for one mode without its toolbar, keys, choices or held region", async () => {
      const { calls, overlay } = await openOverlay({
        choice: { intent: "text", mode: "region", delaySeconds: 0 },
        lastRegion: { x: 600, y: 500, width: 200, height: 150 },
      });
      press("2");
      expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();
      expect(overlay).toHaveAttribute("data-intent", "capture");
      expect(overlay).toHaveAttribute("data-mode", "region");
      expect(overlay).toHaveAttribute("data-selected", "false");

      drag(overlay, [300, 250], [100, 50]);
      expect(screen.queryAllByTestId(/^overlay-handle-|^overlay-size-panel/)).toHaveLength(0);
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: {
            kind: "region",
            rect: { x: 100, y: 50, width: 200, height: 200 },
            viewportWidth: 1000,
          },
          choice: null,
        }),
      );
    });

    it("shows one toolbar: five modes, Capture's targets 1–3, Timer 8, a dimmed main button and Cancel", async () => {
      await openOverlay({ allInOne: true, topInset: 0.05 });

      const toolbar = screen.getByRole("toolbar", { name: "Capture & record" });
      const names = (group: string) =>
        within(within(toolbar).getByRole("group", { name: group }))
          .getAllByRole("button")
          .map((button) => button.getAttribute("aria-label") ?? button.textContent);
      expect(names("Modes")).toEqual(["Capture", "Record", "Text", "Colour", "Scroll"]);
      expect(names("What to capture")).toEqual(["Region", "Window", "Screen"]);
      expect(names("Actions")).toEqual(["Timer off", "Capture↵", "Cancel"]);
      expect(
        within(toolbar)
          .getAllByRole("button")
          .slice(0, 9)
          .map((button) => button.getAttribute("aria-keyshortcuts")),
      ).toEqual(["1", "6", "4", "5", "7", "1", "2", "3", "8"]);
      expect(within(toolbar).getByRole("button", { name: "Region" })).toHaveAttribute("aria-pressed", "true");
      expect(within(toolbar).getByRole("button", { name: "Window" })).toHaveAttribute("aria-pressed", "false");
      expect(within(toolbar).getByRole("button", { name: "Timer off" })).toHaveAttribute("aria-pressed", "false");
      const main = within(toolbar).getByTestId("overlay-confirm");
      expect(main).toBeEnabled();
      expect(main).toHaveAttribute("aria-disabled", "true");
      expect(main).toHaveAccessibleDescription(/Drag an area or click a window first\./);
      expect(toolbar.style.top).toBe("52px");
      expect(toolbar).toHaveAttribute("data-edge", "top");
      expect(screen.queryByRole("status")).not.toBeInTheDocument();
      expect(screen.queryByRole("list", { name: "Keyboard shortcuts" })).not.toBeInTheDocument();
    });

    it("explains every item in a tooltip, with its key and global shortcut", async () => {
      await openOverlay({ allInOne: true });
      const toolbar = screen.getByRole("toolbar", { name: "Capture & record" });
      const buttons = within(toolbar).getAllByRole("button");
      const tip = (name: string) => {
        const button = buttons.find((each) => each.getAttribute("aria-label") === name) as HTMLElement;
        return document.getElementById(button.getAttribute("aria-describedby") ?? "");
      };

      await waitFor(() => expect(tip("Region")).toHaveTextContent(/Ctrl\+Shift\+2 from anywhere/));
      expect(tip("Region")).toHaveTextContent(/^Region\s*1.*Drag an area, or click a window\.$/);
      expect(tip("Window")).not.toHaveTextContent(/from anywhere/);
      expect(tip("Capture")).toHaveTextContent(/^Capture\s*1–3/);
      expect(tip("Capture")).toHaveTextContent(/Ctrl\+Shift\+2 from anywhere/);
      expect(tip("Record")).toHaveTextContent(/^Record\s*6/);
      expect(tip("Scroll")).toHaveTextContent(/^Scrolling capture\s*7/);
      expect(tip("Timer off")).toHaveTextContent(/^Timer\s*8/);
      expect(tip("Cancel")).toHaveTextContent(/^Cancel\s*Esc/);
      for (const button of buttons) {
        expect(document.getElementById(button.getAttribute("aria-describedby") ?? "")).toHaveAttribute("role", "tooltip");
      }
    });

    it("switches to Window in place, without freezing the screen again", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });

      fireEvent.click(screen.getByRole("button", { name: "Window" }));
      expect(overlay).toHaveAttribute("data-mode", "window");
      expect(screen.getByRole("button", { name: "Window" })).toHaveAttribute("aria-pressed", "true");

      drag(overlay, [20, 20], [400, 400]);
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_finish");

      click(overlay, [150, 150]);
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: { kind: "window", id: 7 },
          choice: { intent: "capture", mode: "window", delaySeconds: 0 },
        }),
      );
      expect(calls.filter((c) => c.cmd === "overlay_info")).toHaveLength(1);
      expect(calls.filter((c) => c.cmd === "overlay_image")).toHaveLength(1);
    });

    it("picks modes with the number keys", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });

      press("4");
      expect(overlay).toHaveAttribute("data-intent", "text");
      press("6");
      expect(overlay).toHaveAttribute("data-intent", "record");
      fireEvent.keyDown(window, { key: "1", code: "Digit1", ctrlKey: true });
      expect(overlay).toHaveAttribute("data-intent", "record");

      press("5");
      expect(overlay).toHaveAttribute("data-intent", "color");
      expect(screen.queryByTestId("overlay-dim")).not.toBeInTheDocument();
      click(overlay, [150, 160]);
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: { kind: "point", x: 150, y: 160, viewportWidth: 1000 },
          choice: { intent: "color", mode: "region", delaySeconds: 0 },
        }),
      );
    });

    it("sends a text drag as text", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });

      fireEvent.click(screen.getByRole("button", { name: "Text" }));
      drag(overlay, [100, 50], [300, 90]);
      fireEvent.click(screen.getByRole("button", { name: "Copy text" }));
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: {
            kind: "region",
            rect: { x: 100, y: 50, width: 200, height: 40 },
            viewportWidth: 1000,
          },
          choice: { intent: "text", mode: "region", delaySeconds: 0 },
        }),
      );
    });

    it("captures every monitor as soon as Screen is picked", async () => {
      const { calls } = await openOverlay({ allInOne: true });

      const button = screen.getByRole("button", { name: "Screen" });
      fireEvent.mouseDown(button, { button: 0 });
      fireEvent.mouseUp(button, { button: 0 });
      fireEvent.click(button);
      await waitFor(() =>
        expect(last(calls)).toEqual({
          cmd: "overlay_finish",
          payload: {
            selection: { kind: "screen" },
            choice: { intent: "capture", mode: "screen", delaySeconds: 0 },
          },
        }),
      );
      expect(finishes(calls)).toHaveLength(1);
    });

    it("steps the Timer through off, 3, 5 and 10 s and sends it with the capture", async () => {
      const { calls } = await openOverlay({ allInOne: true });

      const timer = screen.getByTestId("overlay-timer");
      expect(timer).toHaveAccessibleName("Timer off");
      fireEvent.click(timer);
      expect(timer).toHaveAccessibleName("Timer 3 s");
      expect(timer).toHaveTextContent("3 s");
      expect(timer).toHaveAttribute("aria-pressed", "true");
      expect(screen.getByTestId("overlay-confirm")).toHaveAccessibleName("Capture in 3 s");
      press("8");
      expect(timer).toHaveAccessibleName("Timer 5 s");
      fireEvent.click(timer);
      expect(timer).toHaveAccessibleName("Timer 10 s");
      fireEvent.click(timer);
      expect(timer).toHaveAccessibleName("Timer off");
      expect(screen.getByTestId("overlay-confirm")).toHaveAccessibleName("Capture");
      fireEvent.click(timer);
      fireEvent.click(timer);

      press("3");
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: { kind: "screen" },
          choice: { intent: "capture", mode: "screen", delaySeconds: 5 },
        }),
      );
    });

    it("names the main button for each mode, and hides the Timer where it does nothing", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });

      fireEvent.click(screen.getByTestId("overlay-timer"));
      const main = () => screen.queryByTestId("overlay-confirm");
      for (const [key, label] of [
        ["4", "Copy text"],
        ["5", "Copy colour"],
        ["7", "Start scrolling"],
      ]) {
        press(key);
        expect(main()).toHaveAccessibleName(label);
        expect(screen.queryByTestId("overlay-timer")).not.toBeInTheDocument();
      }
      press("6");
      expect(main()).toHaveAccessibleName("Record");
      expect(main()).toHaveAttribute("data-tone", "record");
      expect(screen.queryByTestId("overlay-timer")).not.toBeInTheDocument();
      const options = await screen.findByTestId("overlay-record-options");
      expect(options).not.toHaveTextContent("s");
      press("8");
      await waitFor(() =>
        expect(last(calls.filter((c) => c.cmd === "set_recording"))?.payload).toMatchObject({
          recording: { countdown: 3 },
        }),
      );
      await waitFor(() => expect(screen.getByTestId("overlay-record-options")).toHaveTextContent("3 s"));

      drag(overlay, [100, 50], [300, 90]);
      press("Enter");
      await waitFor(() =>
        expect(last(calls).payload).toMatchObject({
          choice: { intent: "record", mode: "region", delaySeconds: 0 },
        }),
      );

      press("6");
      expect(overlay).toHaveAttribute("data-intent", "capture");
      expect(screen.getByTestId("overlay-timer")).toHaveAccessibleName("Timer 3 s");
      expect(main()).toHaveAccessibleName("Capture in 3 s");
    });

    it("shares a new mode or Timer with the other monitors' overlays", async () => {
      const { calls } = await openOverlay({ allInOne: true });

      press("4");
      expect(last(calls)).toEqual({
        cmd: "overlay_choose",
        payload: { choice: { intent: "text", mode: "region", delaySeconds: 0, scrollByHand: false } },
      });
      press("2");
      fireEvent.click(screen.getByTestId("overlay-timer"));
      expect(last(calls)).toEqual({
        cmd: "overlay_choose",
        payload: { choice: { intent: "capture", mode: "window", delaySeconds: 3, scrollByHand: false } },
      });
    });

    it("follows a choice made on another monitor and finishes with it", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });

      await waitFor(async () => {
        await emit(CHOICE_EVENT, { intent: "text", mode: "region", delaySeconds: 5 });
        expect(overlay).toHaveAttribute("data-intent", "text");
      });
      expect(screen.getByRole("button", { name: "Text" })).toHaveAttribute("aria-pressed", "true");
      expect(screen.queryByRole("button", { name: "Region" })).not.toBeInTheDocument();
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_choose");

      drag(overlay, [100, 50], [300, 90]);
      press("Enter");
      await waitFor(() =>
        expect(last(calls).payload).toMatchObject({
          choice: { intent: "text", mode: "region", delaySeconds: 0 },
        }),
      );

      await emit(CHOICE_EVENT, { intent: "capture", mode: "window", delaySeconds: 5 });
      await waitFor(() => expect(overlay).toHaveAttribute("data-mode", "window"));
      expect(screen.getByTestId("overlay-timer")).toHaveAccessibleName("Timer 5 s");
    });

    it("starts on the choice another monitor made before this page loaded", async () => {
      const { calls, overlay } = await openOverlay({
        allInOne: true,
        choice: { intent: "capture", mode: "window", delaySeconds: 5 },
      });

      expect(overlay).toHaveAttribute("data-mode", "window");
      expect(screen.getByRole("button", { name: "Window" })).toHaveAttribute("aria-pressed", "true");
      expect(screen.getByTestId("overlay-timer")).toHaveAccessibleName("Timer 5 s");
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_choose");

      click(overlay, [150, 150]);
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: { kind: "window", id: 7 },
          choice: { intent: "capture", mode: "window", delaySeconds: 5 },
        }),
      );
    });

    it("captures the window under the pointer on Enter in Window", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });

      press("2");
      const main = screen.getByTestId("overlay-confirm");
      expect(main).toHaveAttribute("aria-disabled", "true");
      expect(main).toHaveAccessibleDescription(/Point at a window first\./);
      point(overlay, [900, 700]);
      press("Enter");
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_finish");

      point(overlay, [150, 150]);
      expect(main).not.toHaveAttribute("aria-disabled");
      press("Enter");
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: { kind: "window", id: 7 },
          choice: { intent: "capture", mode: "window", delaySeconds: 0 },
        }),
      );
    });

    it("copies the pixel under the pointer on Enter in Colour, showing its value in the toolbar", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });

      press("5");
      expect(screen.getByTestId("overlay-toolbar-middle")).toContainElement(screen.getByTestId("overlay-toolbar-colour"));
      point(overlay, [240, 120]);
      expect(screen.getByTestId("overlay-toolbar-colour")).toHaveTextContent("—");
      expect(screen.getByTestId("overlay-colour-format")).toHaveTextContent("HEX");
      press("Enter");
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: { kind: "point", x: 240, y: 120, viewportWidth: 1000 },
          choice: { intent: "color", mode: "region", delaySeconds: 0 },
        }),
      );
    });

    describe("from the main button after a path across the screen", () => {
      beforeEach(() => {
        vi.useFakeTimers({ toFake: ["Date"] });
        vi.setSystemTime(0);
      });
      afterEach(() => {
        vi.useRealTimers();
      });

      function travel(overlay: HTMLElement, main: HTMLElement, from: At) {
        point(overlay, from);
        vi.advanceTimersByTime(300);
        for (const at of [[700, 500], [750, 300], [800, 120], [820, 60]] satisfies At[]) {
          point(overlay, at);
          vi.advanceTimersByTime(16);
        }
        point(main, [840, 30]);
        vi.advanceTimersByTime(16);
        point(main, [842, 31]);
      }

      it("copies the pixel the pointer rested on in Colour", async () => {
        const { calls, overlay } = await openOverlay({ allInOne: true });

        press("5");
        const main = screen.getByTestId("overlay-confirm");
        travel(overlay, main, [240, 520]);
        expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();
        expect(screen.queryByTestId("overlay-guide-x")).not.toBeInTheDocument();
        expect(main).not.toHaveAttribute("aria-disabled");
        fireEvent.click(main);
        await waitFor(() =>
          expect(last(calls).payload).toEqual({
            selection: { kind: "point", x: 240, y: 520, viewportWidth: 1000 },
            choice: { intent: "color", mode: "region", delaySeconds: 0 },
          }),
        );
      });

      it("captures the window the pointer rested on in Window", async () => {
        const { calls, overlay } = await openOverlay({ allInOne: true });

        press("2");
        const main = screen.getByTestId("overlay-confirm");
        travel(overlay, main, [150, 150]);
        expect(screen.getByTestId("overlay-selection")).toHaveTextContent("Editor");
        expect(main).not.toHaveAttribute("aria-disabled");
        fireEvent.click(main);
        await waitFor(() =>
          expect(last(calls).payload).toEqual({
            selection: { kind: "window", id: 7 },
            choice: { intent: "capture", mode: "window", delaySeconds: 0 },
          }),
        );
      });
    });

    it("is reached with Tab, moved through with the arrow keys and left with the first Esc", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });
      const toolbar = screen.getByRole("toolbar", { name: "Capture & record" });
      const button = (name: string) => within(toolbar).getByRole("button", { name });

      await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).tab();
      expect(toolbar.querySelector('[data-tool="capture"]')).toHaveFocus();

      drag(overlay, [300, 300], [500, 400]);
      const region = button("Region");
      region.focus();
      fireEvent.keyDown(region, { key: "ArrowRight" });
      expect(button("Window")).toHaveFocus();
      fireEvent.keyDown(button("Window"), { key: "ArrowRight" });
      fireEvent.keyDown(button("Screen"), { key: "ArrowRight" });
      expect(region).toHaveFocus();
      fireEvent.keyDown(region, { key: "ArrowLeft" });
      expect(button("Screen")).toHaveFocus();

      fireEvent.keyDown(button("Screen"), { key: "Enter" });
      expect(finishes(calls)).toHaveLength(0);

      fireEvent.keyDown(button("Screen"), { key: "Escape" });
      expect(toolbar).not.toContainElement(document.activeElement as HTMLElement);
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_cancel");
      press("Escape");
      await waitFor(() => expect(last(calls).cmd).toBe("overlay_cancel"));
    });

    describe("on narrower displays", () => {
      it("follows the display's width, and labels only the picked mode at any", async () => {
        await openOverlay({ allInOne: true });
        const toolbar = screen.getByTestId("overlay-toolbar");
        for (const [width, layout] of [
          [1000, "stacked"],
          [1100, "folded"],
          [1200, "compact"],
          [1920, "wide"],
        ] as const) {
          resizeTo(width, 800);
          fireEvent(window, new Event("resize"));
          expect(toolbar).toHaveAttribute("data-layout", layout);
          const open = [...toolbar.querySelectorAll('.overlay-mode-label[data-open="true"]')];
          expect(open.map((label) => label.textContent)).toEqual(["Capture"]);
        }
      });

      it("is as wide as its content up to 16 px from each edge, with every mode's icon", async () => {
        await openOverlay({ allInOne: true });
        render(<style>{overlayStyles}</style>);
        const toolbar = screen.getByTestId("overlay-toolbar");
        expect(getComputedStyle(toolbar)).toMatchObject({
          left: "0px",
          right: "0px",
          width: "max-content",
          maxWidth: "calc(100% - 32px)",
          marginLeft: "auto",
          marginRight: "auto",
          transform: "none",
        });
        const icons = [...toolbar.querySelectorAll(".overlay-mode")].map((mode) => mode.querySelector(":scope > svg"));
        expect(icons).toHaveLength(8);
        for (const icon of icons) expect(icon).toHaveStyle({ width: "16px", height: "16px" });
      });

      it("moves to the bottom edge when a held selection is under it", async () => {
        const { overlay } = await openOverlay({ allInOne: true });
        const toolbar = screen.getByRole("toolbar", { name: "Capture & record" });

        drag(overlay, [300, 300], [500, 400]);
        expect(toolbar).toHaveAttribute("data-edge", "top");
        drag(overlay, [300, 20], [500, 200]);
        expect(toolbar).toHaveAttribute("data-edge", "bottom");
        expect(toolbar.style.bottom).toBe("12px");
        expect(toolbar.style.top).toBe("");
      });
    });
  });

  describe("all-in-one's adjustable selection", () => {
    const sizeOf = () => {
      const match = /(\d+) × (\d+) px/.exec(screen.getByTestId("overlay-size").textContent ?? "");
      return match ? [match[1], match[2]] : [];
    };

    it("keeps a released drag with eight handles and its size, and captures it on Enter", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });
      const toolbar = screen.getByRole("toolbar");
      press("Enter");
      expect(finishes(calls)).toHaveLength(0);

      expect(toolbar).toHaveAttribute("data-hidden", "false");
      pull(overlay, [300, 250], [100, 50]);
      expect(toolbar).toHaveAttribute("data-hidden", "true");
      release(overlay, [100, 50]);
      expect(finishes(calls)).toHaveLength(0);
      expect(overlay).toHaveAttribute("data-selected", "true");
      expect(overlay).toHaveAttribute("data-dragging", "false");
      const frame = screen.getByTestId("overlay-selection");
      expect(frame.querySelectorAll(".overlay-handle")).toHaveLength(8);
      expect(screen.getByTestId("overlay-handle-se").style.transform).toBe(
        "translate(300px, 250px) translate(-50%, -50%)",
      );
      expect(sizeOf()).toEqual(["200", "200"]);
      const chip = screen.getByTestId("overlay-size-panel");
      expect(toolbar).not.toContainElement(chip);
      expect(within(chip).getByRole("button", { name: "Aspect ratio" })).toHaveTextContent("Free");
      expect(within(toolbar).getByTestId("overlay-confirm")).not.toHaveAttribute("aria-disabled");
      expect(toolbar).toHaveAttribute("data-hidden", "false");

      press("Enter");
      await waitFor(() =>
        expect(last(calls).payload).toEqual({
          selection: {
            kind: "region",
            rect: { x: 100, y: 50, width: 200, height: 200 },
            viewportWidth: 1000,
          },
          choice: { intent: "capture", mode: "region", delaySeconds: 0 },
        }),
      );
    });

    it("resizes by a handle, moves from inside, and captures with the button", async () => {
      const { calls, overlay } = await openOverlay({ allInOne: true });
      drag(overlay, [100, 100], [300, 200]);

      fireEvent.mouseDown(screen.getByTestId("overlay-handle-se"), {
        button: 0,
        clientX: 300,
        clientY: 200,
      });
      point(overlay, [400, 260]);
      expect(overlay).toHaveAttribute("data-dragging", "true");
      release(overlay, [400, 260]);
      expect(sizeOf()).toEqual(["300", "160"]);

      fireEvent.mouseDown(screen.getByTestId("overlay-handle-w"), {
        button: 0,
        clientX: 100,
        clientY: 180,
      });
      point(overlay, [120, 500]);
      release(overlay, [120, 500]);
      expect(sizeOf()).toEqual(["280", "160"]);

      point(overlay, [200, 150]);
      expect(overlay).toHaveAttribute("data-over", "selection");
      drag(overlay, [200, 150], [230, 170]);
      expect(sizeOf()).toEqual(["280", "160"]);
      expect(finishes(calls)).toHaveLength(0);

      fireEvent.click(screen.getByTestId("overlay-confirm"));
      await waitFor(() =>
        expect(last(calls).payload).toMatchObject({
          selection: { kind: "region", rect: { x: 150, y: 120, width: 280, height: 160 } },
        }),
      );
    });

    it("locks a ratio for the selection and for the next drag", async () => {
      const { overlay } = await openOverlay({ allInOne: true });
      drag(overlay, [100, 100], [420, 200]);

      const ratio = () => screen.getByRole("button", { name: "Aspect ratio" });
      const pick = (name: string) => {
        fireEvent.click(ratio());
        fireEvent.click(screen.getByRole("menuitemradio", { name }));
      };
      fireEvent.click(ratio());
      expect(screen.getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["Free", "16:9", "4:3", "1:1"]);
      expect(screen.getByRole("menuitemradio", { name: "Free" })).toHaveAttribute("aria-checked", "true");
      fireEvent.click(screen.getByRole("menuitemradio", { name: "16:9" }));
      expect(ratio()).toHaveTextContent("16:9");
      expect(sizeOf()).toEqual(["320", "180"]);

      fireEvent.mouseDown(screen.getByTestId("overlay-handle-se"), {
        button: 0,
        clientX: 420,
        clientY: 240,
      });
      point(overlay, [580, 250]);
      release(overlay, [580, 250]);
      expect(sizeOf()).toEqual(["480", "270"]);

      drag(overlay, [700, 500], [860, 510]);
      expect(sizeOf()).toEqual(["160", "90"]);

      pick("1:1");
      expect(sizeOf()).toEqual(["160", "160"]);    });

    it("starts from the last region, in image pixels, and captures it on Enter", async () => {
      const { calls, overlay } = await openOverlay({
        allInOne: true,
        imageWidth: 2000,
        lastRegion: { x: 200, y: 100, width: 1280, height: 720 },
      });

      expect(overlay).toHaveAttribute("data-selected", "true");
      expect(sizeOf()).toEqual(["1280", "720"]);
      expect(screen.getAllByTestId(/^overlay-handle-/)).toHaveLength(8);

      press("Enter");
      await waitFor(() => expect(finishes(calls)).toHaveLength(1));
      const sent = last(calls).payload as unknown as { selection: { rect: Box }; choice: unknown };
      expect(sent.selection.rect.x).toBeCloseTo(100, 2);
      expect(sent.selection.rect.y).toBeCloseTo(50, 2);
      expect(sent.selection.rect.width).toBeCloseTo(640, 2);
      expect(sent.selection.rect.height).toBeCloseTo(360, 2);
      expect(sent.choice).toEqual({ intent: "capture", mode: "region", delaySeconds: 0 });
    });

    it("lets the selection go on a click away, so a window can be picked", async () => {
      const { calls, overlay } = await openOverlay({
        allInOne: true,
        lastRegion: { x: 600, y: 500, width: 200, height: 150 },
      });

      point(overlay, [150, 150]);
      expect(screen.getAllByTestId("overlay-selection")).toHaveLength(1);
      expect(screen.getByTestId("overlay-selection")).toHaveClass("overlay-frame");

      click(overlay, [150, 150]);
      expect(finishes(calls)).toHaveLength(0);
      expect(overlay).toHaveAttribute("data-selected", "false");
      expect(screen.queryByTestId("overlay-size-panel")).not.toBeInTheDocument();
      press("Enter");
      expect(finishes(calls)).toHaveLength(0);

      click(overlay, [151, 150]);
      await waitFor(() =>
        expect(last(calls).payload).toMatchObject({ selection: { kind: "window", id: 7 } }),
      );
    });

    it("hides the last region in Window mode, keeps it for the next mode and replaces it with a drag elsewhere", async () => {
      const { overlay } = await openOverlay({ allInOne: true, lastRegion: { x: 600, y: 500, width: 200, height: 150 } });

      press("2");
      expect(overlay).toHaveAttribute("data-selected", "false");
      expect(screen.queryByTestId("overlay-size-panel")).not.toBeInTheDocument();
      press("4");
      expect(overlay).toHaveAttribute("data-selected", "true");
      expect(sizeOf()).toEqual(["200", "150"]);
      expect(screen.getByRole("button", { name: "Copy text" })).toBeInTheDocument();

      drag(overlay, [100, 600], [200, 650]);
      expect(sizeOf()).toEqual(["100", "50"]);
      expect(screen.getAllByTestId("overlay-selection")).toHaveLength(1);
    });
  });

  describe("in a see-through window, on screen ahead of its image", () => {
    beforeEach(() => {
      window.location.hash = "#/overlay?instant";
    });

    afterEach(() => {
      window.location.hash = "";
    });

    it("draws nothing as a spare until a selection starts on it, then loads it once", async () => {
      let selecting = false;
      const calls = mockCommands(
        {
          overlay_info: () => (selecting ? overlayInfo() : null),
          overlay_image: () => new ArrayBuffer(8),
        },
        { shouldMockEvents: true, otherwise: () => null },
      );
      render(<RegionOverlay />);
      const overlay = screen.getByTestId("overlay");

      await waitFor(() => expect(calls.map((c) => c.cmd)).toContain("overlay_info"));
      expect(overlay).toHaveAttribute("data-ready", "false");
      expect(overlay).toHaveAttribute("data-shown", "false");
      expect(screen.getByRole("status")).toHaveAttribute("data-error", "false");
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_image");
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_ready");

      selecting = true;
      await emit(START_EVENT);

      await waitFor(() => expect(overlay).toHaveAttribute("data-ready", "true"));
      await waitFor(() => expect(calls.map((c) => c.cmd)).toContain("overlay_image"));
      expect(calls.filter((c) => c.cmd === "overlay_image")).toHaveLength(1);
    });

    it("dims and labels the selection in image pixels before the image arrives", async () => {
      const { overlay } = await openOverlay({ imageWidth: 2000 });
      expect(overlay).toHaveAttribute("data-shown", "true");

      pull(overlay, [300, 250], [100, 50]);
      expect(screen.getByTestId("overlay-selection")).toHaveTextContent("400 × 400");
    });

    describe("turning opaque", () => {
      let frames: FrameRequestCallback[];
      const drawFrame = () => act(() => frames.shift()?.(16));
      const opaque = (calls: Call[]) => calls.filter((call) => call.cmd === "overlay_opaque");

      beforeEach(() => {
        frames = [];
        Object.assign(URL, { createObjectURL: () => "blob:frozen", revokeObjectURL: () => {} });
        vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => frames.push(cb));
        vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});
      });
      afterEach(() => {
        Reflect.deleteProperty(URL, "createObjectURL");
        Reflect.deleteProperty(URL, "revokeObjectURL");
      });

      async function openWithImage(size: { width: number; height: number }, decode: () => Promise<void> = async () => {}) {
        const opened = await openOverlay();
        const image = await frozenImage(opened.container, size);
        Object.defineProperty(image, "decode", { configurable: true, value: decode });
        return { ...opened, image };
      }

      it("waits for the frozen image to decode and paint two frames", async () => {
        let decoded!: () => void;
        const { calls, image } = await openWithImage(
          { width: 2000, height: 1600 },
          () => new Promise<void>((resolve) => { decoded = resolve; }),
        );

        expect(opaque(calls)).toHaveLength(0);
        fireEvent.load(image);
        await act(async () => {});
        expect(frames).toHaveLength(0);

        await act(async () => decoded());
        expect(frames).toHaveLength(1);
        drawFrame();
        expect(frames).toHaveLength(1);
        expect(opaque(calls)).toHaveLength(0);
        drawFrame();
        expect(opaque(calls)).toHaveLength(1);
      });

      it.each([
        ["fails to decode", { width: 2000, height: 1600 }, () => Promise.reject(new Error("corrupt bmp"))],
        ["has no size", { width: 0, height: 0 }, undefined],
      ] as const)("never happens for an image that %s", async (_name, size, decode) => {
        const { calls, image } = await openWithImage(size, decode);
        fireEvent.load(image);
        await act(async () => {});
        expect(frames).toHaveLength(0);
        expect(opaque(calls)).toHaveLength(0);
      });

      it.each([
        ["before the first frame", 0],
        ["between the two frames", 1],
      ])("is dropped by a cancel %s", async (_name, drawn) => {
        const { calls, image } = await openWithImage({ width: 2000, height: 1600 });
        fireEvent.load(image);
        await waitFor(() => expect(frames).toHaveLength(1));
        for (let i = 0; i < drawn; i++) drawFrame();
        expect(frames).toHaveLength(1);

        press("Escape");
        drawFrame();
        expect(frames).toHaveLength(0);
        expect(opaque(calls)).toHaveLength(0);
      });

      it("gives up both frames when the page goes between them", async () => {
        const { image, unmount } = await openWithImage({ width: 2000, height: 1600 });
        fireEvent.load(image);
        await waitFor(() => expect(frames).toHaveLength(1));
        drawFrame();
        vi.mocked(window.cancelAnimationFrame).mockClear();
        unmount();
        expect(window.cancelAnimationFrame).toHaveBeenCalledTimes(2);
      });
    });
  });

  describe("with the frozen image loaded", () => {
    function mockCanvas() {
      const context = {
        imageSmoothingEnabled: true,
        fillStyle: "",
        fillRect: vi.fn(),
        drawImage: vi.fn(),
        getImageData: vi.fn(() => ({ data: new Uint8ClampedArray([26, 43, 60, 255]) })),
      };
      vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
        context as unknown as CanvasRenderingContext2D,
      );
      return context;
    }

    afterEach(() => {
      Reflect.deleteProperty(URL, "createObjectURL");
      Reflect.deleteProperty(URL, "revokeObjectURL");
    });

    async function renderLoaded(info: Partial<OverlayInfo> = {}) {
      Object.assign(URL, { createObjectURL: () => "blob:frozen", revokeObjectURL: () => {} });
      const { container, overlay } = await openOverlay(info);
      fireEvent.load(await frozenImage(container));
      await waitFor(() => expect(overlay).toHaveAttribute("data-shown", "true"));
      return overlay;
    }

    it("stays hidden until the frozen image has loaded, then fades in", async () => {
      Object.assign(URL, { createObjectURL: () => "blob:frozen", revokeObjectURL: () => {} });
      const { calls, container, overlay } = await openOverlay();
      const image = await frozenImage(container);

      expect(calls.some((call) => call.cmd === "overlay_ready")).toBe(false);
      expect(overlay).toHaveAttribute("data-shown", "false");

      fireEvent.load(image);

      await waitFor(() => expect(overlay).toHaveAttribute("data-shown", "true"));
      expect(calls.filter((call) => call.cmd === "overlay_ready")).toHaveLength(1);
      expect(calls.some((call) => call.cmd === "overlay_opaque")).toBe(false);
    });

    it.each([
      { name: "Region", allInOne: false },
      { name: "Capture & record", allInOne: true },
    ])("dims the whole 125% Windows display in $name before its image loads", async ({ allInOne }) => {
      window.location.hash = "#/overlay?windows";
      try {
        resizeTo(1920, 1080);
        const calls = mockOverlay({
          allInOne, pointerHere: false, monitorWidth: 1920, monitorHeight: 1080, imageWidth: 1920,
        });
        render(
          <>
            <style>{overlayStyles}</style>
            <RegionOverlay />
          </>,
        );
        const overlay = await ready();
        await waitFor(() => expect(calls.some((call) => call.cmd === "overlay_ready")).toBe(true));
        expect(overlay).toHaveAttribute("data-shown", "false");

        resizeTo(1536, 864);
        await emit("overlay-revealed");
        await waitFor(() => expect(overlay).toHaveAttribute("data-shown", "true"));
        const idleDim = screen.getByTestId("overlay-dim");
        const tint = getComputedStyle(idleDim);
        expect(tint.position).toBe("absolute");
        expect(tint.inset).toBe("0px");
        expect(tint.background).toBe("var(--overlay-dim)");
        expect(tint.clipPath).toBe("none");
        expect(idleDim).toBeEmptyDOMElement();

        pull(overlay, [1432, 792], [1528, 856]);
        const dragDim = screen.getByTestId("overlay-dim");
        expect(getComputedStyle(dragDim).background).toBe("var(--overlay-dim)");
        expect(dragDim).toBeEmptyDOMElement();
        expect(dragDim.style.clipPath).toMatch(/M0 0H1536V864H0Z M1432 792H1528.*V856/);
        expect(screen.getByTestId("overlay-size")).toHaveTextContent("120 × 80");

        release(overlay, [1528, 856]);
        if (allInOne) press("Enter");
        await waitFor(() =>
          expect(finishes(calls)[0]?.payload).toMatchObject({
            selection: {
              kind: "region",
              rect: { x: 1432, y: 792, width: 96, height: 64 },
              viewportWidth: 1536,
            },
          }),
        );
      } finally {
        window.location.hash = "";
      }
    });

    it("shows no loupe on Windows until its image has arrived", async () => {
      window.location.hash = "#/overlay?windows";
      try {
        Object.assign(URL, { createObjectURL: () => "blob:frozen", revokeObjectURL: () => {} });
        const { calls, container, overlay } = await openOverlay();
        await emit("overlay-revealed");
        await waitFor(() => expect(overlay).toHaveAttribute("data-shown", "true"));

        point(overlay, [100, 50]);
        expect(screen.queryByTestId("overlay-loupe")).toBeNull();

        fireEvent.load(await frozenImage(container));
        await waitFor(() => expect(screen.getByTestId("overlay-loupe")).toBeInTheDocument());
        expect(calls.some((call) => call.cmd === "overlay_opaque")).toBe(false);
      } finally {
        window.location.hash = "";
      }
    });

    it("magnifies the pixels around the cursor and names the centre colour", async () => {
      const context = mockCanvas();
      const overlay = await renderLoaded({ intent: "color" });

      point(overlay, [100, 50]);

      expect(screen.getByTestId("overlay-colour")).toHaveTextContent("#1A2B3C");
      expect(screen.getByTestId("overlay-position")).toHaveTextContent("200, 100");
      expect(context.imageSmoothingEnabled).toBe(false);
      expect(context.drawImage).toHaveBeenLastCalledWith(
        expect.anything(),
        193,
        93,
        15,
        15,
        0,
        0,
        15,
        15,
      );
    });

    it("labels the selection in image pixels", async () => {
      mockCanvas();
      const overlay = await renderLoaded();

      pull(overlay, [300, 250], [100, 50]);

      expect(screen.getByTestId("overlay-selection")).toHaveTextContent("400 × 400");
    });
  });

  describe("a recording's area", () => {
    beforeEach(() => {
      Object.assign(URL, { createObjectURL: () => "blob:frozen", revokeObjectURL: () => {} });
    });
    afterEach(() => {
      Reflect.deleteProperty(URL, "createObjectURL");
      Reflect.deleteProperty(URL, "revokeObjectURL");
    });

    const saved = (calls: Call[]) => {
      const sets = calls.filter((c) => c.cmd === "set_recording");
      return (sets[sets.length - 1]?.payload as { recording: Record<string, unknown> } | undefined)?.recording;
    };
    const setupBar = () => screen.findByRole("toolbar", { name: "Record" });
    const sourceButton = (name: string) =>
      within(screen.getByRole("group", { name: "What to record" })).getByRole("button", { name });

    it("shows the setup toolbar at once, with Record dimmed until something is picked", async () => {
      const { calls, overlay } = await openOverlay({ intent: "record", barCentre: { x: 500, y: 60 } });

      const bar = await setupBar();
      expect(bar.style.transform).toBe("translate3d(500px, 60px, 0) translate(-50%, -50%)");
      await screen.findByRole("group", { name: "Recording options" });
      expect(sourceButton("Region")).toHaveAttribute("aria-pressed", "true");
      const record = within(bar).getByTestId("overlay-record");
      expect(record).toHaveAttribute("aria-disabled", "true");
      expect(record).toHaveAccessibleDescription(/Drag an area or click a window first\./);
      expect(screen.queryByRole("status")).not.toBeInTheDocument();
      expect(screen.queryByRole("list", { name: "Keyboard shortcuts" })).not.toBeInTheDocument();

      press("Enter");
      fireEvent.click(record);
      expect(finishes(calls)).toHaveLength(0);

      drag(overlay, [100, 50], [300, 250]);
      expect(record).not.toHaveAttribute("aria-disabled");
      expect(record).toHaveAccessibleDescription(/Starts recording\./);
      expect(overlay).toHaveAttribute("data-selected", "true");
    });

    it("explains every item of the setup toolbar in a tooltip", async () => {
      await openOverlay({ intent: "record" });
      const bar = await setupBar();
      const setup = await screen.findByRole("group", { name: "Recording options" });

      expect(sourceButton("Region")).toHaveAccessibleDescription(/^Region\s*1\s*Drag an area to record, or click a window\./);
      expect(sourceButton("Window")).toHaveAccessibleDescription(/^Window\s*2/);
      expect(sourceButton("Screen")).toHaveAccessibleDescription(/^Screen\s*3\s*Records the whole display\./);
      expect(optionButton(setup, "Format")).toHaveAccessibleDescription(/silent GIF/);
      expect(optionButton(setup, "Show clicks")).toHaveAccessibleDescription(/^Show clicks · off/);
      expect(within(bar).getByRole("button", { name: "Cancel" })).toHaveAccessibleDescription(/^Cancel\s*Esc/);
      for (const button of within(bar).getAllByRole("button")) {
        expect(button).not.toHaveAttribute("title");
        expect(document.getElementById(button.getAttribute("aria-describedby") ?? "")).toHaveAttribute("role", "tooltip");
      }
    });

    it("holds a dragged region with its size chip until Enter starts it", async () => {
      const { calls, overlay } = await openOverlay({ intent: "record" });
      await screen.findByRole("group", { name: "Recording options" });

      drag(overlay, [100, 50], [300, 250]);
      expect(finishes(calls)).toHaveLength(0);
      expect(overlay).toHaveAttribute("data-selected", "true");
      const chip = screen.getByTestId("overlay-size-panel");
      expect(within(chip).getByTestId("overlay-size-width")).toHaveValue("200");
      expect(within(chip).getByRole("group", { name: "Aspect ratio" })).toBeInTheDocument();
      expect(within(chip).queryByTestId("overlay-confirm")).not.toBeInTheDocument();
      expect(screen.getAllByTestId("overlay-handle-nw")).toHaveLength(1);

      press("Enter");
      await waitFor(() => expect(finishes(calls)).toHaveLength(1));
      expect(finishes(calls)[0].payload).toEqual({
        selection: { kind: "region", rect: { x: 100, y: 50, width: 200, height: 200 }, viewportWidth: 1000 },
        choice: null,
      });
    });

    it("resizes the held region to a size typed in image pixels, ignoring what is not one", async () => {
      const { calls, overlay } = await openOverlay({ intent: "record", imageWidth: 2000 });
      await screen.findByRole("group", { name: "Recording options" });
      drag(overlay, [100, 50], [300, 250]);
      const field = (side: "width" | "height") => screen.getByTestId(`overlay-size-${side}`);
      expect(field("width")).toHaveValue("400");

      fireEvent.change(field("width"), { target: { value: "640" } });
      fireEvent.keyDown(field("width"), { key: "2", code: "Digit2" });
      fireEvent.change(field("height"), { target: { value: "360" } });
      fireEvent.keyDown(field("height"), { key: "Enter", code: "Enter" });
      expect(overlay).toHaveAttribute("data-source", "region");
      expect(finishes(calls)).toHaveLength(0);

      for (const wrong of ["", "0", "12.5", "wide"]) {
        fireEvent.change(field("width"), { target: { value: wrong } });
        fireEvent.blur(field("width"));
        expect(field("width")).toHaveValue("640");
      }

      press("Enter");
      await waitFor(() => expect(finishes(calls)).toHaveLength(1));
      const { rect } = (finishes(calls)[0].payload as { selection: { rect: Box } }).selection;
      expect(rect.x).toBeCloseTo(100, 2);
      expect(rect.y).toBeCloseTo(50, 2);
      expect(rect.width).toBeCloseTo(320, 2);
      expect(rect.height).toBeCloseTo(180, 2);
    });

    it("records at a size just typed when Record is clicked without Enter", async () => {
      const user = userEvent.setup({ delay: null });
      const { calls, overlay } = await openOverlay({ intent: "record" });
      await screen.findByRole("group", { name: "Recording options" });
      drag(overlay, [100, 50], [300, 250]);

      const height = screen.getByTestId("overlay-size-height");
      act(() => height.focus());
      fireEvent.change(height, { target: { value: "360" } });
      await user.click(screen.getByTestId("overlay-record"));

      await waitFor(() => expect(finishes(calls)).toHaveLength(1));
      const { rect } = (finishes(calls)[0].payload as { selection: { rect: Box } }).selection;
      expect(rect.height).toBeCloseTo(360, 2);
    });

    it("keeps a setup toolbar wider than the recording toolbar on the screen", async () => {
      const width = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(400);
      try {
        await openOverlay({ intent: "record", barCentre: { x: 40, y: 60 } });
        const bar = await screen.findByRole("toolbar", { name: "Record" });
        expect(bar.style.transform).toBe("translate3d(208px, 60px, 0) translate(-50%, -50%)");
      } finally {
        width.mockRestore();
      }
    });

    it("shows no colour loupe or guide lines while a recording is set up", async () => {
      const { overlay } = await openOverlay({ intent: "record" });
      await screen.findByRole("toolbar", { name: "Record" });
      point(overlay, [200, 200]);
      expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();
      expect(screen.queryByTestId("overlay-guide-x")).not.toBeInTheDocument();
    });

    it("puts the size chip away while a handle is held, and back after", async () => {
      const { overlay } = await openOverlay({ intent: "record" });
      await screen.findByRole("group", { name: "Recording options" });

      drag(overlay, [100, 50], [300, 250]);
      fireEvent.mouseDown(screen.getByTestId("overlay-handle-se"), { button: 0, clientX: 300, clientY: 250 });
      point(overlay, [400, 300]);
      expect(screen.queryByTestId("overlay-size-panel")).not.toBeInTheDocument();
      expect(screen.getByTestId("overlay-size")).toHaveTextContent("300 × 250");
      release(overlay, [400, 300]);
      expect(overlay).toHaveAttribute("data-dragging", "false");
      point(overlay, [600, 600]);
      expect(screen.getByTestId("overlay-size-width")).toHaveValue("300");
      expect(screen.getByTestId("overlay-size-height")).toHaveValue("250");
    });

    it("still holds a clicked window's area in Region", async () => {
      const { calls, overlay } = await openOverlay({ intent: "record" });
      await screen.findByRole("group", { name: "Recording options" });

      click(overlay, [150, 150]);
      expect(finishes(calls)).toHaveLength(0);
      expect(overlay).toHaveAttribute("data-selected", "true");
      fireEvent.click(screen.getByTestId("overlay-record"));
      await waitFor(() => expect(finishes(calls)).toHaveLength(1));
      const { rect } = (finishes(calls)[0].payload as { selection: { rect: Box } }).selection;
      expect(rect.x).toBeCloseTo(100, 2);
      expect(rect.y).toBeCloseTo(100, 2);
      expect(rect.width).toBeCloseTo(200, 2);
      expect(rect.height).toBeCloseTo(150, 2);
    });

    it("records a picked window's area in Window, named beside its outline", async () => {
      const { calls, overlay } = await openOverlay({ intent: "record" });
      await screen.findByRole("group", { name: "Recording options" });

      press("2");
      await waitFor(() => expect(overlay).toHaveAttribute("data-source", "window"));
      await waitFor(() => expect(saved(calls)).toMatchObject({ source: "window" }));
      expect(screen.getByTestId("overlay-record")).toHaveAccessibleDescription(/Click a window first\./);
      drag(overlay, [700, 600], [900, 700]);
      expect(overlay).toHaveAttribute("data-selected", "false");
      expect(screen.getByTestId("overlay-record")).toHaveAttribute("aria-disabled", "true");

      click(overlay, [150, 150]);
      expect(overlay).toHaveAttribute("data-selected", "true");
      expect(screen.getByTestId("overlay-name-tag")).toHaveTextContent("Editor · 200 × 150");
      expect(screen.queryByTestId("overlay-handle-nw")).not.toBeInTheDocument();
      expect(screen.queryByTestId("overlay-size-panel")).not.toBeInTheDocument();

      fireEvent.click(screen.getByTestId("overlay-record"));
      await waitFor(() => expect(finishes(calls)).toHaveLength(1));
      const { selection } = finishes(calls)[0].payload as { selection: { kind: string; rect: Box; windowId?: number } };
      expect(selection.kind).toBe("region");
      expect(selection.windowId).toBe(7);
      expect(selection.rect.x).toBeCloseTo(100, 2);
      expect(selection.rect.width).toBeCloseTo(200, 2);
    });

    it("records the whole display in Screen, picked where the pointer is", async () => {
      const { calls, overlay } = await openOverlay({ intent: "record", pointerHere: true, monitorName: "DELL U2720Q" });
      await screen.findByRole("group", { name: "Recording options" });

      press("3");
      await waitFor(() => expect(overlay).toHaveAttribute("data-source", "screen"));
      expect(screen.getByTestId("overlay-screen")).toBeInTheDocument();
      expect(screen.getByTestId("overlay-name-tag")).toHaveTextContent("DELL U2720Q · 1000 × 800");
      expect(screen.getByTestId("overlay-record")).not.toHaveAttribute("aria-disabled");

      press("Enter");
      await waitFor(() => expect(finishes(calls)).toHaveLength(1));
      expect(finishes(calls)[0].payload).toEqual({
        selection: { kind: "region", rect: { x: 0, y: 0, width: 1000, height: 800 }, viewportWidth: 1000 },
        choice: null,
      });
    });

    it("opens on the source used last, and a display away from the pointer waits for a click", async () => {
      const { overlay } = await openOverlay({ intent: "record", pointerHere: false }, { source: "screen" });

      await waitFor(() => expect(overlay).toHaveAttribute("data-source", "screen"));
      expect(screen.queryByRole("toolbar", { name: "Record" })).not.toBeInTheDocument();
      expect(screen.queryByTestId("overlay-screen")).not.toBeInTheDocument();
      expect(screen.getByRole("status")).toHaveTextContent("Click this display to record it");
      click(overlay, [500, 400]);
      expect(screen.getByTestId("overlay-screen")).toBeInTheDocument();
      expect(await setupBar()).toBeInTheDocument();
      expect(screen.queryByRole("status")).not.toBeInTheDocument();
      expect(sourceButton("Screen")).toHaveAttribute("aria-pressed", "true");
    });

    it("remembers where its grip left it", async () => {
      const { calls, overlay } = await openOverlay({ intent: "record", barCentre: { x: 500, y: 60 } });
      const bar = await setupBar();

      fireEvent.mouseDown(screen.getByTestId("overlay-setup-grip"), { button: 0, clientX: 300, clientY: 60 });
      point(overlay, [320, 560]);
      expect(bar.style.transform).toBe("translate3d(520px, 560px, 0) translate(-50%, -50%)");
      expect(overlay).toHaveAttribute("data-selected", "false");
      release(overlay, [320, 560]);
      await waitFor(() =>
        expect(calls.find((c) => c.cmd === "record_bar_remember")?.payload).toEqual({ centre: { x: 520, y: 560 } }),
      );
      expect(bar).toHaveAttribute("data-up", "true");
    });

    it("cancels from its close button", async () => {
      const { calls } = await openOverlay({ intent: "record" });
      fireEvent.click(within(await setupBar()).getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(last(calls).cmd).toBe("overlay_cancel"));
    });

    describe("in Capture & record", () => {
      const chooser = () => screen.getByRole("toolbar", { name: "Capture & record" });
      const tools = () => within(within(chooser()).getByRole("group", { name: "Modes" }));
      const target = (name: string) =>
        within(within(chooser()).getByRole("group", { name: "What to record" })).getByRole("button", { name });

      it("shows Record in the same toolbar, with no second toolbar or hint line", async () => {
        const { overlay } = await openOverlay({ allInOne: true, topInset: 0.05 });

        await act(async () => {});
        press("6");
        expect(overlay).toHaveAttribute("data-intent", "record");
        const options = within(chooser()).getByRole("group", { name: "Recording options" });
        expect(within(chooser()).getByTestId("overlay-toolbar-middle")).toContainElement(options);
        expect(screen.queryByRole("toolbar", { name: "Record" })).not.toBeInTheDocument();
        expect(screen.queryByRole("status")).not.toBeInTheDocument();
        expect(screen.queryByRole("list", { name: "Keyboard shortcuts" })).not.toBeInTheDocument();

        expect(target("Region")).toHaveAttribute("aria-pressed", "true");
        expect(target("Screen")).toHaveAttribute("aria-pressed", "false");
        expect(target("Region")).toHaveAccessibleDescription(/^Region\s*1\s*Drag an area to record/);
        expect(target("Region")).not.toHaveAccessibleDescription(/from anywhere/);
        const record = tools().getByRole("button", { name: "Record" });
        expect(record).toHaveAttribute("aria-pressed", "true");
        expect(record).toHaveAccessibleDescription(/Press 6 again for screenshots\./);

        const main = within(chooser()).getByTestId("overlay-confirm");
        expect(main).toHaveAccessibleName("Record");
        expect(main).toHaveAttribute("data-tone", "record");
        expect(main).toHaveAttribute("aria-disabled", "true");
        expect(main).toHaveAccessibleDescription(/Drag an area or click a window first\./);
        expect(within(chooser()).queryByTestId("overlay-countdown")).not.toBeInTheDocument();
      });

      it("picks what to record with keys 1 to 3 and the target buttons", async () => {
        const { calls, overlay } = await openOverlay({ allInOne: true });
        press("6");
        await within(chooser()).findByRole("group", { name: "Recording options" });

        press("2");
        await waitFor(() => expect(overlay).toHaveAttribute("data-source", "window"));
        await waitFor(() => expect(saved(calls)).toMatchObject({ source: "window" }));
        expect(overlay).toHaveAttribute("data-intent", "record");
        expect(target("Window")).toHaveAttribute("aria-pressed", "true");
        expect(screen.getByTestId("overlay-confirm")).toHaveAccessibleDescription(/Click a window first\./);

        fireEvent.click(target("Screen"));
        await waitFor(() => expect(overlay).toHaveAttribute("data-source", "screen"));
        expect(overlay).toHaveAttribute("data-intent", "record");
        expect(finishes(calls)).toHaveLength(0);
        expect(screen.getByTestId("overlay-screen")).toBeInTheDocument();

        fireEvent.click(target("Region"));
        await waitFor(() => expect(overlay).toHaveAttribute("data-source", "region"));
        expect(overlay).toHaveAttribute("data-intent", "record");
        drag(overlay, [300, 300], [500, 400]);
        expect(screen.getByTestId("overlay-size")).toHaveTextContent("200 × 100 px");
        expect(screen.queryByTestId("overlay-size-width")).not.toBeInTheDocument();
      });

      it("records a clicked window from the toolbar's Record", async () => {
        const { calls, overlay } = await openOverlay({ allInOne: true });
        press("6");
        await within(chooser()).findByRole("group", { name: "Recording options" });
        press("2");
        await waitFor(() => expect(overlay).toHaveAttribute("data-source", "window"));

        click(overlay, [150, 150]);
        expect(screen.getByTestId("overlay-name-tag")).toHaveTextContent("Editor · 200 × 150");
        const main = within(chooser()).getByTestId("overlay-confirm");
        expect(main).not.toHaveAttribute("aria-disabled");
        fireEvent.click(main);
        await waitFor(() => expect(finishes(calls)).toHaveLength(1));
        const payload = finishes(calls)[0].payload as { selection: { kind: string; rect: Box; windowId?: number }; choice: unknown };
        expect(payload.selection.kind).toBe("region");
        expect(payload.selection.windowId).toBe(7);
        expect(payload.selection.rect.width).toBeCloseTo(200, 2);
        expect(payload.choice).toEqual({ intent: "record", mode: "region", delaySeconds: 0 });
      });

      it.each([
        [1000, "stacked"],
        [1920, "wide"],
      ])("shows the microphone and camera as icons their tooltips name on a %i px display", async (width, layout) => {
        resizeTo(width, 800);
        await openOverlay({ allInOne: true });
        press("6");
        expect(chooser()).toHaveAttribute("data-layout", layout);
        const mic = screen.getByRole("button", { name: "Microphone" });
        expect(mic).toHaveAttribute("data-icon-only", "true");
        expect(mic).toHaveAccessibleDescription(/Default microphone\./);
        const webcam = screen.getByRole("button", { name: "Camera" });
        expect(webcam).toHaveAttribute("data-icon-only", "true");
        expect(webcam).toHaveAccessibleDescription(/No webcam\./);
      });

      it("goes back to screenshots with Record again or another tool", async () => {
        const { overlay } = await openOverlay({ allInOne: true });

        press("6");
        await within(chooser()).findByRole("group", { name: "Recording options" });
        fireEvent.click(tools().getByRole("button", { name: "Record" }));
        expect(overlay).toHaveAttribute("data-intent", "capture");
        expect(within(chooser()).getByRole("group", { name: "What to capture" })).toBeInTheDocument();
        expect(within(chooser()).queryByRole("group", { name: "Recording options" })).not.toBeInTheDocument();

        press("6");
        press("4");
        expect(overlay).toHaveAttribute("data-intent", "text");
      });
    });

    it("saves each option as it is chosen", async () => {
      const { calls } = await openOverlay({ intent: "record" });
      const setup = await screen.findByRole("group", { name: "Recording options" });

      fireEvent.click(within(setup).getByRole("button", { name: "Microphone" }));
      expect(screen.getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["Default", "USB Microphone", "Off"]);
      fireEvent.click(screen.getByRole("menuitemradio", { name: "USB Microphone" }));
      await waitFor(() => expect(saved(calls)).toMatchObject({ audio: "microphone", microphone: "usb" }));
      fireEvent.click(within(setup).getByRole("button", { name: "Microphone" }));
      const selectedMic = screen.getByRole("menuitemradio", { name: "USB Microphone", checked: true });
      expect(selectedMic.querySelector(".overlay-chip-mark svg")).toBeInTheDocument();
      expect(screen.getByRole("menu", { name: "Microphone" }).querySelectorAll(".overlay-chip-mark svg")).toHaveLength(1);
      fireEvent.click(within(setup).getByRole("button", { name: "Microphone" }));

      const system = optionButton(setup, "System sound");
      expect(system).toHaveAccessibleDescription(/^System sound · off/);
      fireEvent.click(system);
      await waitFor(() => expect(saved(calls)).toMatchObject({ audio: "both" }));

      fireEvent.click(within(await setupBar()).getByRole("button", { name: "No countdown" }));
      await waitFor(() => expect(saved(calls)).toMatchObject({ countdown: 3 }));

      fireEvent.click(optionButton(setup, "Format"));
      fireEvent.click(screen.getByRole("menuitemradio", { name: /GIF/ }));
      await waitFor(() => expect(saved(calls)).toMatchObject({ format: "gif" }));
      expect(within(setup).getByRole("button", { name: "Microphone" })).toBeDisabled();
      expect(finishes(calls)).toHaveLength(0);
    });

    it("follows an option changed on another display, and keeps it when saving its own", async () => {
      let stored: RecordingSettings = { ...DEFAULT_RECORDING, audio: "microphone" };
      const { calls } = await openOverlay({ intent: "record" }, {}, KNOWN_CAMERAS, {
        get_settings: () => settings(stored),
        set_recording: ({ recording: sent }) => {
          stored = sent as RecordingSettings;
          return settings(stored);
        },
      });
      const setup = await screen.findByRole("group", { name: "Recording options" });
      const microphone = within(setup).getByRole("button", { name: "Microphone" });
      await waitFor(() => expect(microphone).toHaveAccessibleDescription(/Default microphone/));

      stored = { ...stored, audio: "none" };
      await act(() => emit(SETTINGS_CHANGED_EVENT));
      await waitFor(() => expect(microphone).toHaveAccessibleDescription(/No microphone/));

      fireEvent.click(within(await setupBar()).getByRole("button", { name: "No countdown" }));
      await waitFor(() => expect(saved(calls)).toMatchObject({ audio: "none", countdown: 3 }));
    });

    it("puts an option back and says why when it cannot be saved", async () => {
      await openOverlay({ intent: "record" }, {}, KNOWN_CAMERAS, {
        set_recording: () => {
          throw new Error("Settings are read-only");
        },
      });
      const setup = await screen.findByRole("group", { name: "Recording options" });
      const clicks = optionButton(setup, "Show clicks");
      const was = clicks.getAttribute("aria-pressed");

      fireEvent.click(clicks);
      expect(clicks).not.toHaveAttribute("aria-pressed", was);
      expect(await screen.findByRole("alert")).toHaveTextContent("Settings are read-only");
      expect(clicks).toHaveAttribute("aria-pressed", was);
    });

    it("says why in place of the options when the settings cannot be read", async () => {
      await openOverlay({ intent: "record" }, {}, KNOWN_CAMERAS, {
        get_settings: () => {
          throw new Error("Settings could not be read");
        },
      });
      expect(await within(await setupBar()).findByText(/Settings could not be read/)).toBeInTheDocument();
    });

    it("saves Remove background noise, beside System sound", async () => {
      const { calls } = await openOverlay({ intent: "record" });
      const setup = await screen.findByRole("group", { name: "Recording options" });
      openOptions(setup);
      const toggles = within(setup)
        .getAllByRole("button")
        .map((button) => button.getAttribute("aria-label"));
      expect(toggles.indexOf("Remove background noise")).toBe(toggles.indexOf("System sound") + 1);

      const noise = optionButton(setup, "Remove background noise");
      expect(noise).toBeEnabled();
      expect(noise).toHaveAttribute("aria-pressed", "false");
      expect(noise).toHaveAccessibleDescription(/^Remove background noise · off\s*Cleans fan hum/);
      fireEvent.click(noise);
      await waitFor(() => expect(saved(calls)).toMatchObject({ audio: "microphone", removeNoise: true }));
      await waitFor(() => expect(noise).toHaveAttribute("aria-pressed", "true"));
      fireEvent.click(noise);
      await waitFor(() => expect(saved(calls)).toMatchObject({ removeNoise: false }));
    });

    it.each([
      { name: "a GIF", recording: { format: "gif", removeNoise: true }, why: /A GIF is silent\./ },
      { name: "no microphone", recording: { audio: "none", removeNoise: true }, why: /Turn on a microphone first\./ },
    ] as const)("disables Remove background noise for $name", async ({ recording, why }) => {
      await openOverlay({ intent: "record" }, recording);
      const setup = await screen.findByRole("group", { name: "Recording options" });
      const noise = optionButton(setup, "Remove background noise");
      expect(noise).toBeDisabled();
      expect(noise).toHaveAttribute("aria-pressed", "false");
      expect(noise).toHaveAccessibleDescription(why);
    });

    describe("the Camera chip", () => {
      let media: FakeMedia | null = null;

      afterEach(() => {
        media?.restore();
        media = null;
      });

      const cameraChip = (setup: HTMLElement) => within(setup).getByRole("button", { name: "Camera" });
      const choices = () => screen.getAllByRole("menuitemradio").map((item) => item.textContent);

      it("lists the remembered cameras without turning a camera on", async () => {
        media = fakeMedia({ devices: [camera("", "")] });
        await openOverlay({ intent: "record" });
        const setup = await screen.findByRole("group", { name: "Recording options" });
        expect(within(setup).queryByRole("button", { name: "Webcam" })).not.toBeInTheDocument();
        const chip = cameraChip(setup);
        expect(chip).toHaveAccessibleDescription(/No webcam\./);

        fireEvent.click(chip);
        const list = screen.getByRole("menu", { name: "Camera" });
        await waitFor(() => expect(choices()).toEqual(["Default", "FaceTime HD Camera", "Logitech C920", "Off"]));
        expect(screen.getByRole("menuitemradio", { name: "Off" })).toHaveAttribute("aria-checked", "true");
        expect(within(list).getByText("Camera")).toHaveClass("overlay-chip-heading");
        expect(within(list).getAllByRole("separator")).toHaveLength(2);
        expect(within(list).getByRole("menuitem", { name: "Refresh camera list" })).toBeInTheDocument();
        expect(media.requests).toEqual([]);
      });

      it("turns the webcam on with the camera picked, and off with No webcam", async () => {
        const { calls } = await openOverlay({ intent: "record" });
        const setup = await screen.findByRole("group", { name: "Recording options" });

        fireEvent.click(cameraChip(setup));
        fireEvent.click(await screen.findByRole("menuitemradio", { name: "Logitech C920" }));
        await waitFor(() => expect(saved(calls)).toMatchObject({ showWebcam: true, camera: "cam-usb" }));
        expect(screen.queryByRole("menu", { name: "Camera" })).not.toBeInTheDocument();
        await waitFor(() => expect(cameraChip(setup)).toHaveAccessibleDescription(/Logitech C920\./));

        fireEvent.click(cameraChip(setup));
        expect(screen.getByRole("menuitemradio", { name: "Logitech C920" })).toHaveAttribute("aria-checked", "true");
        fireEvent.click(screen.getByRole("menuitemradio", { name: "Default" }));
        await waitFor(() => expect(saved(calls)).toMatchObject({ showWebcam: true, camera: null }));
        await waitFor(() => expect(cameraChip(setup)).toHaveAccessibleDescription(/Default camera\./));

        fireEvent.click(cameraChip(setup));
        fireEvent.click(screen.getByRole("menuitemradio", { name: "Off" }));
        await waitFor(() => expect(saved(calls)).toMatchObject({ showWebcam: false }));
        await waitFor(() => expect(cameraChip(setup)).toHaveAccessibleDescription(/No webcam\./));
        expect(finishes(calls)).toHaveLength(0);
      });

      it("refreshes the list in place, remembering the cameras named", async () => {
        media = fakeMedia({
          devices: [camera("", ""), camera("", "")],
          devicesAfterOpen: [camera("cam-usb", "Logitech C920"), camera("cam-new", "Elgato Facecam")],
        });
        const { calls } = await openOverlay({ intent: "record" }, {}, []);
        const setup = await screen.findByRole("group", { name: "Recording options" });

        fireEvent.click(cameraChip(setup));
        const list = screen.getByRole("menu", { name: "Camera" });
        await waitFor(() => expect(calls.some((c) => c.cmd === "known_cameras")).toBe(true));
        expect(choices()).toEqual(["Default", "Off"]);
        expect(within(list).queryByText("Cameras")).not.toBeInTheDocument();

        fireEvent.click(within(list).getByRole("menuitem", { name: "Refresh camera list" }));
        expect(await screen.findByRole("menuitemradio", { name: "Elgato Facecam" })).toBeInTheDocument();
        expect(screen.getByRole("menu", { name: "Camera" })).toBeInTheDocument();
        expect(choices()).toEqual(["Default", "Logitech C920", "Elgato Facecam", "Off"]);
        await waitFor(() =>
          expect(calls.find((c) => c.cmd === "remember_cameras")?.payload).toEqual({
            cameras: [
              { id: "cam-usb", name: "Logitech C920" },
              { id: "cam-new", name: "Elgato Facecam" },
            ],
          }),
        );
        expect(media.requests).toHaveLength(1);
        expect(media.stopped).toBe(1);
        await waitFor(() => expect(within(list).getByRole("menuitem", { name: "Refresh camera list" })).toBeEnabled());
      });

      it("keeps the remembered cameras when Refresh cannot read their names", async () => {
        media = fakeMedia({ devices: [camera("cam-front", "")], fail: { name: "NotAllowedError" } });
        const { calls } = await openOverlay({ intent: "record" });
        const setup = await screen.findByRole("group", { name: "Recording options" });

        fireEvent.click(cameraChip(setup));
        const refresh = screen.getByRole("menuitem", { name: "Refresh camera list" });
        fireEvent.click(refresh);
        await waitFor(() => expect(media?.requests).toHaveLength(1));
        await waitFor(() => expect(refresh).toBeEnabled());
        expect(calls.some((c) => c.cmd === "remember_cameras")).toBe(false);
        expect(choices()).toEqual(["Default", "FaceTime HD Camera", "Logitech C920", "Off"]);
      });
    });
  });
});

describe("scrolling capture", () => {
  beforeEach(() => resizeTo(1000, 800));

  const guide = () => screen.queryByRole("complementary", { name: "Scrolling capture" });

  const scrolling = (scrollByHand: boolean) => ({ intent: "scroll", mode: "region", delaySeconds: 0, scrollByHand });
  it("shares who scrolls with the other monitors and follows theirs", async () => {
    const { calls, overlay } = await openOverlay({ allInOne: true });
    press("7");
    fireEvent.click(screen.getByRole("radio", { name: "Me" }));
    expect(calls).toContainEqual({ cmd: "overlay_choose", payload: { choice: scrolling(true) } });
    await waitFor(async () => {
      await emit(CHOICE_EVENT, scrolling(false));
      expect(screen.getByRole("radio", { name: "Grab-it" })).toBeChecked();
    });
    drag(overlay, [100, 100], [400, 400]);
    press("Enter");
    await waitFor(() => expect(finishes(calls)[0]?.payload).toMatchObject({ choice: scrolling(false) }));
  });

  it("falls back to scrolling by hand while Accessibility is off, without remembering it, until it is granted", async () => {
    let allowed = false;
    const { calls, overlay } = await openOverlay({ allInOne: true }, {}, KNOWN_CAMERAS, {
      accessibility_status: () => allowed,
    });
    press("7");
    expect(await screen.findByRole("button", { name: "Open Settings" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Me" })).toBeChecked();
    expect(calls.map(({ cmd }) => cmd)).not.toContain("remember_scroll_by_hand");
    drag(overlay, [100, 100], [400, 400]);
    allowed = true;
    fireEvent.focus(window);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Open Settings" })).not.toBeInTheDocument());
    expect(screen.getByRole("radio", { name: "Grab-it" })).toBeChecked();
    press("Enter");
    await waitFor(() => expect(finishes(calls)[0]?.payload).toMatchObject({ choice: scrolling(false) }));
  });

  it("guides the setup and sends who scrolls", async () => {
    const { calls } = await openOverlay({ allInOne: true });
    press("7");
    expect(guide()).toHaveTextContent("Click a window or drag over the part that scrolls");
    fireEvent.click(screen.getByRole("button", { name: "How it works" }));
    expect(guide()).toHaveTextContent(/Hands off the mouse and trackpad/);
    fireEvent.click(screen.getByRole("radio", { name: "Me" }));
    const overlay = screen.getByTestId("overlay");
    drag(overlay, [100, 100], [400, 400]);
    expect(guide()).toHaveTextContent("Trim the edges if you like, then press Enter");
    press("Enter");
    await waitFor(() => expect(finishes(calls)[0]?.payload).toMatchObject({ choice: scrolling(true) }));
  });

  it("remembers the card picked, and starts with the one picked last time", async () => {
    const { calls } = await openOverlay({ allInOne: true, scrollByHand: true });
    press("7");
    expect(screen.getByRole("radio", { name: "Me" })).toBeChecked();
    fireEvent.click(screen.getByRole("radio", { name: "Grab-it" }));
    expect(calls).toContainEqual({ cmd: "remember_scroll_by_hand", payload: { byHand: false } });
    expect(screen.getByRole("radio", { name: "Grab-it" })).toBeChecked();
  });

  it("marks where the image starts, and which way Grab-it scrolls", async () => {
    const { overlay } = await openOverlay({ allInOne: true });
    press("7");
    expect(screen.queryByTestId("scroll-start-label")).not.toBeInTheDocument();
    drag(overlay, [100, 100], [400, 400]);
    const start = screen.getByTestId("scroll-start-label");
    expect(start).toHaveTextContent("Image starts here");
    expect(start.style.transform).toContain("100px, 0)");
    expect(screen.getByTestId("scroll-direction")).toHaveTextContent("Grab-it scrolls down to the end");
    fireEvent.click(screen.getByRole("radio", { name: "Me" }));
    expect(screen.queryByTestId("scroll-direction")).not.toBeInTheDocument();
    expect(screen.getByTestId("scroll-start-label")).toBeInTheDocument();
  });

  it("moves Image starts here below the toolbar when the area's top is under it", async () => {
    const { overlay } = await openOverlay({ allInOne: true });
    press("7");
    drag(overlay, [100, 10], [400, 790]);
    expect(screen.getByTestId("overlay-toolbar")).toHaveAttribute("data-edge", "top");
    const start = screen.getByTestId("scroll-start-label");
    expect(start).toHaveAttribute("data-inside", "true");
    const y = Number(/translate3d\([^,]+, ([\d.]+)px/.exec(start.style.transform)?.[1]);
    expect(y).toBeGreaterThanOrEqual(58 + 12);
  });

  it("starts with Enter straight after choosing who scrolls", async () => {
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    const { calls, overlay } = await openOverlay(IN_SCROLL);
    drag(overlay, [300, 200], [700, 500]);
    await user.click(within(guide() as HTMLElement).getByRole("radio", { name: "Me" }));
    await user.keyboard("{Enter}");
    await waitFor(() => expect(finishes(calls)[0]?.payload).toMatchObject({ choice: scrolling(true) }));
  });

  it("shows the guide only on the display the pointer is on", async () => {
    const { overlay } = await openOverlay({ ...IN_SCROLL, pointerHere: false });
    expect(overlay).toHaveAttribute("data-intent", "scroll");
    expect(guide()).not.toBeInTheDocument();
    point(overlay, [500, 300]);
    expect(guide()).toBeInTheDocument();
    fireEvent.mouseLeave(overlay);
    expect(guide()).not.toBeInTheDocument();
    fireEvent.mouseMove(screen.getByTestId("overlay-toolbar"), { clientX: 500, clientY: 20 });
    expect(guide()).toBeInTheDocument();
    fireEvent.blur(window);
    expect(guide()).toBeInTheDocument();
    fireEvent.mouseLeave(overlay);
    fireEvent.focus(window);
    expect(guide()).not.toBeInTheDocument();
  });

  it("shows the guide where the focus arrives on macOS, which moves it with the pointer", async () => {
    window.location.hash = "#/overlay?instant";
    try {
      await openOverlay({ ...IN_SCROLL, pointerHere: false });
      expect(guide()).not.toBeInTheDocument();
      fireEvent.focus(window);
      expect(guide()).toBeInTheDocument();
      fireEvent.blur(window);
      expect(guide()).not.toBeInTheDocument();
    } finally {
      window.location.hash = "";
    }
  });

  it("keeps the guide with the area held last, on whichever display it is", async () => {
    let elsewhere = false;
    const calls = mockOverlay(
      IN_SCROLL,
      {},
      KNOWN_CAMERAS,
      { overlay_held_elsewhere: () => elsewhere },
    );
    const held = async (value: boolean) => {
      elsewhere = value;
      await emit(HOLD_EVENT);
    };
    render(<RegionOverlay />);
    const overlay = await ready();
    expect(guide()).toBeInTheDocument();
    await waitFor(async () => {
      await held(true);
      expect(guide()).not.toBeInTheDocument();
    });
    drag(overlay, [100, 100], [250, 250]);
    await waitFor(() => expect(calls).toContainEqual({ cmd: "overlay_hold", payload: { held: true } }));
    await held(false);
    await waitFor(() => expect(guide()).toBeInTheDocument());
    await held(true);
    await waitFor(() => expect(guide()).not.toBeInTheDocument());
    drag(overlay, [600, 100], [700, 250]);
    const holds = () => calls.filter(({ cmd }) => cmd === "overlay_hold").map(({ payload }) => payload);
    await waitFor(() => expect(holds()).toEqual([{ held: true }, { held: true }]));
    fireEvent.click(screen.getByRole("button", { name: "Aspect ratio" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "16:9" }));
    await waitFor(() => expect(holds()).toHaveLength(3));
    click(overlay, [650, 200]);
    const handle = overlay.querySelector<HTMLElement>('[data-handle="se"]');
    expect(handle).not.toBeNull();
    fireEvent.mouseDown(handle as HTMLElement, { button: 0, clientX: 700, clientY: 250 });
    release(overlay, [700, 250]);
    await pass(20);
    expect(holds()).toHaveLength(3);
    click(overlay, [900, 100]);
    await waitFor(() => expect(calls).toContainEqual({ cmd: "overlay_hold", payload: { held: false } }));
  });

  it("asks the other displays to confirm with Enter when it has nothing itself", async () => {
    const { calls, overlay } = await openOverlay({ allInOne: true, pointerHere: false });
    const asked = () => calls.filter(({ cmd }) => cmd === "overlay_confirm_elsewhere");
    press("Enter");
    await waitFor(() => expect(asked()).toHaveLength(1));
    expect(finishes(calls)).toHaveLength(0);
    drag(overlay, [100, 100], [250, 250]);
    press("Enter");
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
    expect(asked()).toHaveLength(1);
  });

  it.each([
    ["the area it holds", {}, "region"],
    ["the window under the pointer", { choice: { intent: "capture", mode: "window", delaySeconds: 0 } }, "window"],
    ["the colour under the pointer", { choice: { intent: "color", mode: "region", delaySeconds: 0 } }, "point"],
  ] as [string, Partial<OverlayInfo>, string][])("confirms %s when Enter was pressed on another display", async (_, info, kind) => {
    const { calls, overlay } = await openOverlay({ allInOne: true, ...info });
    if (kind === "region") drag(overlay, [100, 100], [250, 250]);
    else point(overlay, [150, 150]);
    await waitFor(async () => {
      await emit(CONFIRM_EVENT);
      expect(finishes(calls)).toHaveLength(1);
    });
    expect(finishes(calls)[0].payload).toMatchObject({ selection: { kind } });
  });

  it("leaves the confirming to the display that held an area last", async () => {
    const { calls, overlay } = await openOverlay({ allInOne: true }, {}, KNOWN_CAMERAS, { overlay_held_elsewhere: () => true });
    drag(overlay, [100, 100], [250, 250]);
    await act(() => pass(20));
    await emit(CONFIRM_EVENT);
    await act(() => pass(20));
    expect(calls.map(({ cmd }) => cmd)).toContain("overlay_held_elsewhere");
    expect(finishes(calls)).toHaveLength(0);
  });

  it("does nothing when asked to confirm without a selection", async () => {
    const { calls } = await openOverlay({ allInOne: true, pointerHere: false });
    await act(() => pass(20));
    await emit(CONFIRM_EVENT);
    await act(() => pass(20));
    expect(finishes(calls)).toHaveLength(0);
  });

  it("stays open after a perfectly flat drag", async () => {
    const { calls, overlay } = await openOverlay();
    drag(overlay, [300, 300], [600, 300]);
    expect(finishes(calls)).toHaveLength(0);
    drag(overlay, [300, 300], [600, 500]);
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
  });

  it("starts with the area held elsewhere when the page opens late", async () => {
    const { overlay } = await openOverlay({ ...IN_SCROLL, heldElsewhere: true });
    point(overlay, [500, 300]);
    expect(guide()).not.toBeInTheDocument();
  });

  it("picks a window outside the held area in one click, and outlines it first", async () => {
    const { calls, overlay } = await openOverlay({
      ...IN_SCROLL,
      lastRegion: { x: 600, y: 500, width: 200, height: 150 },
    });
    expect(overlay).toHaveAttribute("data-selected", "true");
    point(overlay, [700, 600]);
    expect(screen.queryByTestId("overlay-offered")).not.toBeInTheDocument();
    point(overlay, [150, 150]);
    expect(parseFloat(screen.getByTestId("overlay-offered").style.width)).toBeCloseTo(200, 1);
    click(overlay, [150, 150]);
    expect(screen.queryByTestId("overlay-offered")).not.toBeInTheDocument();
    expect(finishes(calls)).toHaveLength(0);
    press("Enter");
    await waitFor(() => expect(finishes(calls)).toHaveLength(1));
    const { rect } = (finishes(calls)[0].payload as { selection: { rect: Box } }).selection;
    expect(Object.values(rect).map(Math.round)).toEqual([100, 100, 200, 150]);
  });

  it("folds the guide inside a full area until the pointer is on it", async () => {
    const { overlay } = await openOverlay(IN_SCROLL);
    expect(guide()).toHaveAttribute("data-folded", "false");
    drag(overlay, [20, 60], [980, 760]);
    expect(guide()).toHaveAttribute("data-folded", "true");
    fireEvent.mouseEnter(guide() as HTMLElement);
    expect(guide()).toHaveAttribute("data-folded", "false");
    fireEvent.click(screen.getByRole("button", { name: "How it works" }));
    fireEvent.mouseLeave(guide() as HTMLElement);
    expect(guide()).toHaveAttribute("data-folded", "false");
    fireEvent.click(screen.getByRole("button", { name: "How it works" }));
    expect(guide()).toHaveAttribute("data-folded", "true");
  });

  it("keeps the guide clear of the area, in place while the area is adjusted", async () => {
    const { overlay } = await openOverlay(IN_SCROLL);
    expect(guide()).toHaveAttribute("data-spot", "bottom");
    drag(overlay, [20, 120], [200, 740]);
    expect(guide()).toHaveAttribute("data-spot", "bottom");
    click(overlay, [600, 30]);
    drag(overlay, [100, 520], [900, 740]);
    expect(guide()).toHaveAttribute("data-spot", "top");
    pull(overlay, [500, 600], [500, 200]);
    expect(guide()).toHaveAttribute("data-spot", "top");
    release(overlay, [500, 200]);
    expect(guide()).toHaveAttribute("data-spot", "bottom");
  });

  it("puts the guide inside an area that fills the screen, above its bottom handles", async () => {
    const { overlay } = await openOverlay(IN_SCROLL);
    drag(overlay, [20, 60], [980, 760]);
    expect(guide()).toHaveAttribute("data-spot", "inside");
    expect(guide()).toHaveStyle({ bottom: "96px" });
  });

  it("opens the docs page from the guide, which closes the overlay", async () => {
    const { calls } = await openOverlay({ allInOne: true }, {}, KNOWN_CAMERAS, {
      overlay_scroll_docs: () => {
        throw new Error("no browser");
      },
    });
    press("7");
    fireEvent.click(screen.getByRole("button", { name: "How it works" }));
    fireEvent.click(screen.getByRole("link", { name: "Read the guide" }));
    await waitFor(() => expect(calls.map(({ cmd }) => cmd).slice(-2)).toEqual(["overlay_scroll_docs", "overlay_cancel"]));
    expect(finishes(calls)).toHaveLength(0);
  });

  describe("the adaptive toolbar", () => {
    const toolbar = () => screen.getByRole("toolbar", { name: "Capture & record" });
    const group = (name: string) => within(within(toolbar()).getByRole("group", { name }));
    const openLabel = (button: HTMLElement) =>
      button.querySelector('.overlay-mode-label[data-open="true"]')?.textContent ?? "";

    it("labels only the active mode, and shows targets for Capture and Record alone", async () => {
      await openOverlay({ allInOne: true });
      const modes = group("Modes");
      expect(modes.getByRole("button", { name: "Capture" })).toHaveAttribute("aria-pressed", "true");
      expect(openLabel(modes.getByRole("button", { name: "Capture" }))).toBe("Capture");
      expect(openLabel(modes.getByRole("button", { name: "Text" }))).toBe("");
      expect(group("What to capture").getByRole("button", { name: "Region" })).toHaveAttribute("aria-pressed", "true");
      expect(toolbar()).toHaveAttribute("data-mode", "capture");

      fireEvent.click(modes.getByRole("button", { name: "Text" }));
      expect(toolbar()).toHaveAttribute("data-mode", "text");
      expect(openLabel(modes.getByRole("button", { name: "Text" }))).toBe("Text");
      expect(openLabel(modes.getByRole("button", { name: "Capture" }))).toBe("");
      expect(within(toolbar()).queryByRole("group", { name: "What to capture" })).not.toBeInTheDocument();
      expect(screen.getByTestId("overlay-confirm")).toHaveTextContent("Copy text");
      expect(screen.getByTestId("overlay-text-hint")).toHaveTextContent("Drag over text");

      press("2");
      expect(toolbar()).toHaveAttribute("data-mode", "capture");
      expect(group("What to capture").getByRole("button", { name: "Window" })).toHaveAttribute("aria-pressed", "true");

      press("6");
      expect(toolbar()).toHaveAttribute("data-mode", "record");
      expect(within(toolbar()).getByRole("group", { name: "What to record" })).toBeInTheDocument();
    });

    function mockLayout() {
      const rect = (left: number, width: number) => ({ left, width }) as DOMRect;
      return vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
        if (this.matches(".overlay-mode-label > span")) return rect(0, 60);
        if (this.matches(".overlay-mode-label")) {
          return rect(0, this.closest("button")?.getAttribute("data-tool") === "capture" ? 60 : 0);
        }
        if (this.matches("button")) return rect(0, 40);
        const parent = this.parentElement;
        if (parent && this.matches(".overlay-tip-anchor")) {
          return rect([...parent.children].filter((child) => child.matches(".overlay-tip-anchor")).indexOf(this) * 50, 0);
        }
        return rect(0, 0);
      });
    }

    it("slides one highlight to the picked target, and to where the picked mode's label ends up", async () => {
      mockLayout();
      await openOverlay({ allInOne: true });
      const pills = () => within(toolbar()).getAllByTestId("overlay-slide");
      expect(pills()[0].style).toMatchObject({ opacity: "1", width: "40px", transform: "translateX(0px)" });
      expect(pills()[1].style).toMatchObject({ opacity: "1", width: "40px", transform: "translateX(0px)" });
      press("2");
      expect(pills()[1].style.transform).toBe("translateX(50px)");

      press("5");
      expect(pills()).toHaveLength(1);
      const labels = [...toolbar().querySelectorAll<HTMLElement>(".overlay-mode-label")];
      expect(labels.map((each) => each.style.width)).toEqual(["0px", "0px", "0px", "60px", "0px"]);
      expect(pills()[0].style).toMatchObject({ opacity: "1", width: "100px", transform: "translateX(90px)" });
    });

    function mockFoldWidths(record: () => number) {
      return vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
        const mode = this.matches(".overlay-fold-contents") ? this.closest<HTMLElement>(".overlay-fold")?.dataset.mode : null;
        return { left: 0, width: mode === "record" ? record() : mode === "capture" ? 200 : 0 } as DOMRect;
      });
    }

    it("ends a fold after FOLD_MS even when the toolbar re-renders during it", async () => {
      mockFoldWidths(() => 300);
      const { overlay } = await openOverlay({ allInOne: true });
      press("6");
      const fold = within(toolbar()).getByTestId("overlay-fold");
      expect(fold).toHaveAttribute("data-folding", "true");
      expect(fold.style.width).toBe("300px");
      point(overlay, [400, 400]);
      point(overlay, [410, 410]);
      await pass(FOLD_MS + 50);
      expect(fold.style.width).toBe("");
      expect(fold).toHaveAttribute("data-folding", "false");
    });

    it("carries a fold on to the new width when the contents change during it", async () => {
      let record = 300;
      mockFoldWidths(() => record);
      const { overlay } = await openOverlay({ allInOne: true });
      press("6");
      const fold = within(toolbar()).getByTestId("overlay-fold");
      expect(fold.style.width).toBe("300px");
      record = 250;
      point(overlay, [400, 400]);
      expect(fold.style.width).toBe("250px");
      await pass(FOLD_MS + 50);
      expect(fold.style.width).toBe("");
    });

    it("shows the setup microphone's level while Record setup is open", async () => {
      const calls = mockOverlay(
        IN_RECORD,
        {},
        KNOWN_CAMERAS,
        { setup_level_start: () => null },
      );
      const { unmount } = render(<RegionOverlay />);
      await ready();
      await waitFor(() => expect(calls.map((c) => c.cmd)).toContain("setup_level_start"));
      expect(await screen.findByTestId("overlay-mic-level")).toBeInTheDocument();
      unmount();
      expect(calls.map((c) => c.cmd)).toContain("setup_level_stop");
    });

    it("keeps the level of a newer microphone when an older start lands late", async () => {
      let landA: () => void = () => {};
      const { calls } = await openOverlay(
        IN_RECORD,
        {},
        KNOWN_CAMERAS,
        {
          setup_level_start: ({ microphone }) =>
            microphone === null
              ? new Promise<null>((resolve) => {
                  landA = () => resolve(null);
                })
              : null,
        },
      );
      await waitFor(() => expect(calls.filter((c) => c.cmd === "setup_level_start")).toHaveLength(1));
      const options = await screen.findByTestId("overlay-record-setup");
      fireEvent.click(within(options).getByRole("button", { name: "Microphone" }));
      fireEvent.click(await screen.findByRole("menuitemradio", { name: "USB Microphone" }));
      await waitFor(() => expect(calls.filter((c) => c.cmd === "setup_level_start")).toHaveLength(2));
      const startB = calls.findIndex((c) => c.cmd === "setup_level_start" && (c.payload as { microphone?: string } | undefined)?.microphone === "usb");
      const ownerB = (calls[startB].payload as { owner: string }).owner;
      landA();
      expect(await screen.findByTestId("overlay-mic-level")).toBeInTheDocument();
      const stops = calls.filter((c) => c.cmd === "setup_level_stop").map((c) => (c.payload as { owner: string }).owner);
      expect(stops).not.toContain(ownerB);
      expect(calls.slice(startB).filter((c) => c.cmd === "setup_level_stop")).toHaveLength(0);
    });

    it("closes an open popover with a first click outside it, keeping the held selection", async () => {
      const { overlay } = await openOverlay(IN_RECORD);
      drag(overlay, [100, 100], [300, 200]);
      expect(overlay).toHaveAttribute("data-selected", "true");
      const options = await screen.findByTestId("overlay-record-setup");
      fireEvent.click(within(options).getByRole("button", { name: "Recording options" }));
      expect(screen.getByRole("dialog", { name: "Recording options" })).toBeInTheDocument();

      click(overlay, [600, 500]);
      fireEvent.click(overlay, { clientX: 600, clientY: 500 });
      expect(screen.queryByRole("dialog", { name: "Recording options" })).not.toBeInTheDocument();
      expect(overlay).toHaveAttribute("data-selected", "true");
    });

    it("closes the innermost open list with Esc, then the panel, and only then the overlay", async () => {
      const { calls } = await openOverlay(IN_RECORD);
      const options = await screen.findByTestId("overlay-record-setup");
      fireEvent.click(within(options).getByRole("button", { name: "Recording options" }));
      const panel = screen.getByRole("dialog", { name: "Recording options" });
      fireEvent.click(within(panel).getByRole("button", { name: "Format" }));
      expect(screen.getByRole("menu", { name: "Format" })).toBeInTheDocument();
      press("Escape");
      expect(screen.queryByRole("menu", { name: "Format" })).not.toBeInTheDocument();
      expect(panel).toBeInTheDocument();
      press("Escape");
      expect(screen.queryByRole("dialog", { name: "Recording options" })).not.toBeInTheDocument();
      expect(calls.map((c) => c.cmd)).not.toContain("overlay_cancel");
      press("Escape");
      await waitFor(() => expect(calls.map((c) => c.cmd)).toContain("overlay_cancel"));
    });

    it("says why there are no microphones instead of listing the error as one", async () => {
      const note = "No microphones found. Your sound server is not running.";
      await openOverlay(IN_RECORD, {}, KNOWN_CAMERAS, { recording_microphones: () => ({ microphones: [], note }) });
      const options = await screen.findByTestId("overlay-record-setup");
      fireEvent.click(within(options).getByRole("button", { name: "Microphone" }));
      const menu = screen.getByRole("menu", { name: "Microphone" });
      expect(await within(menu).findByText(note)).toBeInTheDocument();
      expect(within(menu).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["Default", "Off"]);
    });

    it("closes a popover from a toolbar button without moving the focus, so Enter still records", async () => {
      const { calls, overlay } = await openOverlay(IN_RECORD);
      drag(overlay, [100, 100], [300, 200]);
      const options = await screen.findByTestId("overlay-record-setup");
      fireEvent.click(within(options).getByRole("button", { name: "Recording options" }));
      const record = group("Modes").getByRole("button", { name: "Record" });

      expect(fireEvent.mouseDown(record, { button: 0 })).toBe(false);
      fireEvent.mouseUp(record, { button: 0 });
      fireEvent.click(record);
      expect(screen.queryByRole("dialog", { name: "Recording options" })).not.toBeInTheDocument();
      expect(record).not.toHaveFocus();
      expect(overlay).toHaveAttribute("data-intent", "record");
      press("Enter");
      await waitFor(() => expect(calls.map((c) => c.cmd)).toContain("overlay_finish"));
    });

    it("lists the microphone as the prototype: heading, Default's device, Off, then the input level", async () => {
      await openOverlay(
        IN_RECORD,
        {},
        KNOWN_CAMERAS,
        {
          setup_level_start: () => null,
          setup_level: () => 10 ** (-24 / 20),
          recording_microphones: () => ({
            microphones: [
              { id: "built-in", name: "MacBook Pro Microphone", isDefault: true },
              { id: "usb", name: "USB Microphone", isDefault: false },
            ],
            note: null,
          }),
        },
      );
      const options = await screen.findByTestId("overlay-record-setup");
      await screen.findByTestId("overlay-mic-level");
      fireEvent.click(within(options).getByRole("button", { name: "Microphone" }));
      const menu = screen.getByRole("menu", { name: "Microphone" });
      expect(within(menu).getByText("Microphone")).toHaveClass("overlay-chip-heading");
      await waitFor(() =>
        expect(within(menu).getByRole("menuitemradio", { name: /Default/ })).toHaveTextContent("DefaultMacBook Pro Microphone"),
      );
      expect(within(menu).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual([
        "DefaultMacBook Pro Microphone",
        "MacBook Pro Microphone",
        "USB Microphone",
        "Off",
      ]);
      const bar = within(menu).getByTestId("overlay-input-level").querySelector<HTMLElement>(".overlay-chip-meter-track > span");
      await waitFor(() => expect(bar?.style.transform).toBe("scaleX(0.6)"));
    });

    function fakeLayout(at: () => { top: number; bottom: number }) {
      const rows = (element: HTMLElement) => element.querySelectorAll('[role^="menuitem"], .overlay-options-row').length;
      const popup = '[role="menu"], [role="dialog"]';
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        const { top, bottom } = this.matches(".overlay-chip-menu, .overlay-toolbar, .overlay-setup") ? at() : { top: 0, bottom: 0 };
        return { top, bottom, left: 400, right: 440, width: 40, height: bottom - top, x: 400, y: top, toJSON: () => ({}) };
      });
      vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (this: HTMLElement) {
        return this.matches(popup) ? 10 + 29 * rows(this) : 0;
      });
      vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (this: HTMLElement) {
        return this.matches(popup) ? 240 : 0;
      });
    }

    function onScreen(popup: HTMLElement, controlTop: number) {
      const top = controlTop + Number.parseFloat(popup.style.top);
      return { top, bottom: top + popup.scrollHeight };
    }

    it("shows a 12-microphone list in full on a 600 px screen, from a chip halfway down", async () => {
      const microphones = Array.from({ length: 12 }, (_, at) => ({ id: `mic-${at}`, name: `Microphone ${at + 1}`, isDefault: at === 0 }));
      const at = { top: 300, bottom: 330 };
      fakeLayout(() => at);
      resizeTo(1000, 600);
      await openOverlay(IN_RECORD, {}, KNOWN_CAMERAS, { recording_microphones: () => ({ microphones, note: null }) });
      const options = await screen.findByTestId("overlay-record-setup");
      fireEvent.click(within(options).getByRole("button", { name: "Microphone" }));
      const menu = screen.getByRole("menu", { name: "Microphone" });
      await waitFor(() => expect(within(menu).getAllByRole("menuitemradio")).toHaveLength(14));
      const placed = onScreen(menu, at.top);
      expect(menu.scrollHeight).toBeGreaterThan(300);
      expect(placed.top).toBeGreaterThanOrEqual(8);
      expect(placed.bottom).toBeLessThanOrEqual(592);
      expect(menu.style.maxHeight).toBe("");
    });

    it("never makes Recording options a scroll container, and opens its menus the way they fit", async () => {
      let at = { top: 12, bottom: 46 };
      fakeLayout(() => at);
      await openOverlay(IN_RECORD);
      const options = await screen.findByTestId("overlay-record-setup");
      fireEvent.click(within(options).getByRole("button", { name: "Recording options" }));
      const panel = screen.getByRole("dialog", { name: "Recording options" });
      expect(panel).toHaveAttribute("data-up", "false");
      expect(onScreen(panel, at.top).top - at.bottom).toBe(6);
      const styles = render(<style>{overlayStyles}</style>);
      const placed = getComputedStyle(panel);
      expect(placed.overflowY).toBe("visible");
      expect(placed.maxHeight).not.toMatch(/px|vh|calc/);
      styles.unmount();

      at = { top: 700, bottom: 730 };
      fireEvent.click(within(panel).getByRole("button", { name: "Format" }));
      const format = screen.getByRole("menu", { name: "Format" });
      expect(format).toHaveAttribute("data-up", "true");
      expect(onScreen(format, at.top).bottom).toBeLessThanOrEqual(at.top);
      fireEvent.click(within(panel).getByRole("button", { name: "Format" }));

      at = { top: 120, bottom: 150 };
      fireEvent.click(within(panel).getByRole("button", { name: "Countdown" }));
      expect(screen.getByRole("menu", { name: "Countdown" })).toHaveAttribute("data-up", "false");
    });

    it("lays Recording options out as the prototype: heading, rows and switches", async () => {
      await openOverlay(IN_RECORD);
      const options = await screen.findByTestId("overlay-record-setup");
      expect(within(options).queryByRole("button", { name: "Format" })).not.toBeInTheDocument();
      fireEvent.click(within(options).getByRole("button", { name: "Recording options" }));
      const popover = screen.getByRole("dialog", { name: "Recording options" });
      expect(popover).not.toHaveClass("overlay-chip-list");
      expect(popover).toHaveTextContent(/^Recording options/);
      expect([...popover.querySelectorAll(".overlay-options-row > span:first-child")].map((row) => row.textContent)).toEqual([
        "Format",
        "Countdown",
        "Microphone",
        "Camera",
        "System sound",
        "Remove background noise",
        "Show clicks",
        "Show keystrokes",
      ]);
    });

    describe("Tab in a bare Region capture", () => {
      it("switches to the toolbar on Capture → Region, keeping the held selection", async () => {
        const { calls, overlay } = await openOverlay();
        pull(overlay, [100, 100], [300, 200]);
        expect(screen.queryByRole("toolbar", { name: "Capture & record" })).not.toBeInTheDocument();

        press("Tab");
        release(overlay, [300, 200]);
        expect(calls.map((c) => c.cmd)).not.toContain("overlay_finish");
        expect(toolbar()).toHaveAttribute("data-mode", "capture");
        expect(group("What to capture").getByRole("button", { name: "Region" })).toHaveAttribute("aria-pressed", "true");
        expect(screen.getByTestId("overlay-size-panel")).toBeInTheDocument();
        await waitFor(() => expect(calls.map((c) => c.cmd)).toContain("overlay_show_toolbar"));
        await waitFor(() =>
          expect(group("Modes").getByRole("button", { name: "Capture" })).toHaveAccessibleDescription(
            /Ctrl\+Shift\+2 from anywhere/,
          ),
        );
      });

      it("stays without the toolbar where windows cannot be listed", async () => {
        await openOverlay({ listsWindows: false });
        press("Tab");
        expect(screen.queryByRole("toolbar", { name: "Capture & record" })).not.toBeInTheDocument();
      });

      it("leaves a Window capture as it is", async () => {
        await openOverlay({ mode: "window" });
        press("Tab");
        expect(screen.queryByRole("toolbar", { name: "Capture & record" })).not.toBeInTheDocument();
      });
    });

    describe("the tick", () => {
      const holdAndConfirm = (overlay: HTMLElement) => {
        drag(overlay, [100, 100], [300, 200]);
        press("Enter");
      };
      const tick = () => screen.queryByTestId("overlay-toolbar-done")?.textContent ?? null;

      it.each<[string, (overlay: HTMLElement) => void, boolean, string]>([
        ["a region", holdAndConfirm, true, "Copied · Saved to Library"],
        ["a region that was not copied", holdAndConfirm, false, "Saved to Library"],
        [
          "a window",
          (overlay) => {
            press("2");
            click(overlay, [150, 150]);
          },
          true,
          "Copied the window · Saved",
        ],
        ["every screen", () => press("3"), true, "Copied every screen · Saved"],
      ])("waits until %s has been saved", async (_name, capture, copied, said) => {
        const { calls, overlay } = await openOverlay({ allInOne: true, toolbarTick: true });
        await act(() => emit(KEPT_EVENT, true));
        expect(tick()).toBeNull();
        capture(overlay);
        expect(finishes(calls)).toHaveLength(1);
        await act(async () => {});
        expect(tick()).toBeNull();
        await act(() => emit(KEPT_EVENT, copied));
        expect(tick()).toBe(said);
      });

      it.each<[string, Partial<OverlayInfo>, (overlay: HTMLElement) => void, string | null]>([
        [
          "text",
          {},
          (overlay) => {
            press("4");
            holdAndConfirm(overlay);
          },
          "Reading the text to copy",
        ],
        [
          "a timed capture, which has done nothing yet",
          {},
          (overlay) => {
            press("8");
            holdAndConfirm(overlay);
          },
          null,
        ],
        ["a region with the setting off", { toolbarTick: false }, holdAndConfirm, null],
      ])("finishes at once and says what was done with %s", async (_name, info, capture, said) => {
        const { calls, overlay } = await openOverlay({ allInOne: true, toolbarTick: true, ...info });
        capture(overlay);
        expect(finishes(calls)).toHaveLength(1);
        expect(tick()).toBe(said);
        await act(async () => {});
        expect(tick()).toBe(said);
      });

      it("goes when the capture fails after all", async () => {
        const { overlay } = await openOverlay({ allInOne: true, toolbarTick: true }, {}, KNOWN_CAMERAS, {
          overlay_finish: () => {
            throw new Error("The disk is full");
          },
        });
        press("4");
        holdAndConfirm(overlay);
        expect(tick()).not.toBeNull();
        await waitFor(() => expect(tick()).toBeNull());
        expect(screen.getByRole("status")).toHaveTextContent("The disk is full");
      });
    });

    it("does not force layout reads on pointer moves while hovering or dragging", async () => {
      const { overlay } = await openOverlay({ allInOne: true });
      const measure = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
      for (let i = 0; i < 10; i++) point(overlay, [100 + i * 20, 120 + i * 10]);
      expect(measure).not.toHaveBeenCalled();

      fireEvent.mouseDown(overlay, { button: 0, clientX: 120, clientY: 140 });
      measure.mockClear();
      for (let i = 1; i <= 10; i++) point(overlay, [120 + i * 25, 140 + i * 15]);
      expect(measure).not.toHaveBeenCalled();
    });
  });
});
